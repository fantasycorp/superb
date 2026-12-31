//! A processor written with `superb::plugin` used in a session as a plugin,
//! without a bundle: as an insert and as an instrument, its parameters set
//! through `daw::plugins`, its state saved and opened again, and its
//! audio path free of heap activity.

#![cfg(feature = "daw")]

use superb::audio::buffers::PlanarBuffer;
use superb::audio::graph::{BlockTime, ProcessContext};
use superb::audio::midi::{MidiChannel, MidiEvent, MidiEventBuffer, MidiMessage};
use superb::audio::realtime::{assert_no_alloc, CountingAllocator};
use superb::audio::{SampleRate, TimePosition};
use superb::daw::primitives::plugins::PluginParamId;
use superb::daw::primitives::session::{Instrument, TrackKind};
use superb::daw::{clip, insert, plugins, sequence, session, track, transport};
use superb::plugin::*;

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

/// Turns the level down by `Cut` dB.
#[derive(Default)]
struct Trim;

impl Effect for Trim {
    const PARAMS: &[Param] = &[Param::db("Cut", 6.0).range(0.0, 60.0).id("cut")];

    fn info() -> Info {
        Info::effect("Trim", "dev.superb.tests.trim")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [cut] = p.values();
        let gain = 10f32.powf(-cut / 20.0);
        for plane in planes.iter_mut() {
            for x in plane.iter_mut() {
                *x *= gain;
            }
        }
    }
}

/// A square wave per note.
#[derive(Default)]
struct Square {
    phase: f32,
}

impl Voice for Square {
    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        if !note.held {
            return None;
        }
        self.phase = (self.phase + note.hz / p.rate).fract();
        Some(if self.phase < 0.5 { 0.3 } else { -0.3 } * note.velocity)
    }
}

fn folder(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("superb-{name}-{}", std::process::id()))
}

fn tone(
    session: &mut session::Session,
    name: &str,
) -> superb::audio::Result<superb::daw::primitives::TrackId> {
    let vox = track::add(session, name, TrackKind::Audio)?;
    let mut buffer = PlanarBuffer::new(2, 48_000);
    buffer.fill(0.5);
    session.audio.insert("audio/tone.wav", buffer);
    clip::add(session, vox, "audio/tone.wav", TimePosition::ZERO)?;
    Ok(vox)
}

#[test]
fn an_effect_of_your_own_is_an_insert_saved_with_the_session() -> superb::audio::Result<()> {
    let at = folder("own-effect");
    let mut session = session::create(&at, SampleRate::HZ_48K, 64)?;
    let vox = tone(&mut session, "vox")?;
    transport::start(&mut session)?;
    let dry = session::steps::render_blocks(&mut session, 20)?.peak();

    let trim = insert::add(&mut session, vox, plugins::processor::<Fx<Trim>>().into())?;
    let cut = plugins::params(&mut session, trim)?[0].id;
    assert_eq!(
        cut,
        PluginParamId::new(Param::db("Cut", 6.0).id("cut").host_id())
    );
    transport::rewind(&mut session)?;
    let six = session::steps::render_blocks(&mut session, 20)?.peak();
    assert!((six / dry - 0.501).abs() < 0.01, "{six} against {dry}");

    plugins::param(&mut session, trim, cut, 20.0)?;
    transport::rewind(&mut session)?;
    let twenty = session::steps::render_blocks(&mut session, 20)?.peak();
    assert!((twenty / dry - 0.1).abs() < 0.01, "{twenty} against {dry}");

    session::save(&mut session)?;
    drop(session);
    let mut again = session::open(&at, 64)?;
    assert_eq!(plugins::value(&mut again, trim, cut)?, 20.0);
    let _ = std::fs::remove_dir_all(&at);
    Ok(())
}

#[test]
fn an_instrument_of_your_own_plays_a_tracks_notes() -> superb::audio::Result<()> {
    let at = folder("own-instrument");
    let mut session = session::create(&at, SampleRate::HZ_48K, 64)?;
    let synth = plugins::processor::<Poly<Square, 4>>();
    let lead = track::add(&mut session, "lead", TrackKind::Midi)?;
    track::instrument(&mut session, lead, Instrument::Plugin(synth))?;
    clip::add(
        &mut session,
        lead,
        sequence::notes("A3 C4", 0.5)?,
        TimePosition::ZERO,
    )?;
    transport::start(&mut session)?;
    let heard = session::steps::render_blocks(&mut session, 40)?;
    assert!(heard.peak() > 0.02, "silent: {}", heard.peak());
    let _ = std::fs::remove_dir_all(&at);
    Ok(())
}

#[test]
fn a_hosted_processor_processes_without_allocating() -> superb::audio::Result<()> {
    let at = folder("own-no-alloc");
    let mut session = session::create(&at, SampleRate::HZ_48K, 64)?;
    let reference = plugins::processor::<Poly<Square, 4>>();
    let mut synth = (session.plugin_loader)(&reference)?;
    synth.activate(SampleRate::HZ_48K, 256)?;
    let cut = synth.params().first().map(|p| p.id.raw());
    assert!(cut.is_none(), "Square has no parameters");

    let channel = MidiChannel::new(0)?;
    let mut midi = MidiEventBuffer::with_capacity(16);
    midi.push(MidiEvent {
        frame: 0,
        message: MidiMessage::note_on(channel, 57, 100)?,
    })?;
    midi.push(MidiEvent {
        frame: 32,
        message: MidiMessage::note_on(channel, 60, 100)?,
    })?;
    let quiet = MidiEventBuffer::with_capacity(16);
    let input = PlanarBuffer::new(2, 256);
    let mut output = PlanarBuffer::new(2, 256);
    let ctx = |midi| ProcessContext {
        sample_rate: SampleRate::HZ_48K,
        frames: 256,
        time: BlockTime::free_running(),
        midi,
        input_is_silent: true,
        input: None,
    };
    synth.process(&ctx(&quiet), &input, &mut output);
    assert_no_alloc(|| {
        for i in 0..64 {
            synth.process(
                &ctx(if i % 8 == 0 { &midi } else { &quiet }),
                &input,
                &mut output,
            );
        }
    });
    assert!(output.channel(0).iter().any(|x| *x != 0.0));
    let _ = std::fs::remove_dir_all(&at);
    Ok(())
}
