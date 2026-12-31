//! `midi` module allows you to interact with midi through play and release actions.
//!
//! ```text
//! midi::play_note / release_note / send
//! midi::connect_input / disconnect_input   (midi-io)
//! track::monitor
//! ```
//!
//! ```text
//! track::monitor(&mut session, keys, true)?;
//! let first = MidiChannel::new(0)?;
//! midi::play_note(&mut session, first, Pitch::MIDDLE_C, Velocity::new(100)?)?;
//! session::steps::render_blocks(&mut session, 8)?;
//! midi::release_note(&mut session, first, Pitch::MIDDLE_C)?;
//! ```
//!
//! ```text
//! cargo run --example midi_keys --features daw
//! cargo run --example midi_keys --features daw,midi-io   # also lists ports
//! ```

use superb::audio::midi::{MidiChannel, MidiMessage, Pitch, Velocity};
use superb::audio::{Result, SampleRate};
use superb::daw::primitives::session::TrackKind;
use superb::daw::{midi, session, track, transport};

fn main() -> Result<()> {
    let rate = SampleRate::HZ_48K;
    let folder = std::env::temp_dir().join("midi_keys.superb");
    let _ = std::fs::remove_dir_all(&folder); // a fresh run every time
    let mut session = session::create(&folder, rate, 128)?;
    let keys = track::add(&mut session, "keys", TrackKind::Midi)?;
    let first = MidiChannel::new(0)?;

    // Monitor: a synth on the keys strip.
    track::monitor(&mut session, keys, true)?;
    transport::start(&mut session)?;
    println!("monitoring: {}", session.memory.track(keys)?.state.monitor);
    session::steps::render_blocks(&mut session, 2)?;

    // Note 60. Then 64 and 67: one voice, each replaces the last.
    midi::play_note(&mut session, first, Pitch::MIDDLE_C, Velocity::new(100)?)?;
    let audio = session::steps::render_blocks(&mut session, 8)?;
    println!("note 60, peak {:.3}", audio.peak());
    for note in [64, 67] {
        midi::play_note(&mut session, first, Pitch::new(note)?, Velocity::new(90)?)?;
    }
    let audio = session::steps::render_blocks(&mut session, 8)?;
    println!("note 67 sounding, peak {:.3}", audio.peak());

    // Note-off names a note. 67 is the one still sounding.
    for note in [60, 64, 67] {
        midi::release_note(&mut session, first, Pitch::new(note)?)?;
    }
    session::steps::render_blocks(&mut session, 4)?;
    println!("released 60, 64, 67");

    // CC 1, value 64. The synth has no mapping for it.
    midi::send(&mut session, MidiMessage::control_change(first, 1, 64)?)?;

    // --features midi-io: print every MIDI input the OS sees, then attach
    // the first port so notes from that device go into this session, then
    // let it go again.
    #[cfg(feature = "midi-io")]
    {
        let ports = superb::daw::devices::midi_inputs()?;
        if ports.is_empty() {
            println!("no MIDI input ports");
        }
        for p in &ports {
            println!("MIDI in {}: {}", p.id, p.name);
        }
        if let Some(port) = ports.first() {
            midi::connect_input(&mut session, &port.id)?;
            println!(
                "connected {} ({} input(s) held by the session)",
                port.name,
                session.midi_inputs.len()
            );
            midi::disconnect_input(&mut session, &port.id)?;
            println!("disconnected {}", port.name);
        }
    }

    // Monitor off: notes no longer sound.
    track::monitor(&mut session, keys, false)?;
    midi::play_note(&mut session, first, Pitch::MIDDLE_C, Velocity::new(100)?)?;
    session::steps::render_blocks(&mut session, 4)?;
    println!("monitor off");
    Ok(())
}
