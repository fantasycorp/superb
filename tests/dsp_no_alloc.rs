//! A plugin's processors run without heap activity: an instrument through
//! notes, pitch bend, pressure, the sustain pedal, controllers, parameter
//! glides and the host's transport, in stereo; an effect through its side
//! chain.

use superb::dsp::*;
use superb::primitives::realtime::{assert_no_alloc, CountingAllocator};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

/// A stereo voice that reads every input a host can send it.
#[derive(Default)]
struct Wide {
    osc: Saw,
    filter: Lowpass,
    amp: Adsr,
    cutoff: Smooth,
}

impl Voice for Wide {
    const PARAMS: &[Param] = &[
        Param::hz("Cutoff", 1_200.0).id("cutoff"),
        Param::toggle("Wide", true).id("wide"),
    ];

    fn next_stereo(&mut self, note: &Note, p: &Params) -> Option<[f32; 2]> {
        let [cutoff, wide] = p.values();
        let open = 1.0 + 4.0 * p.midi.mod_wheel(note.channel) + note.pressure;
        let cutoff = self.cutoff.next(cutoff * open, 10.0, p.rate);
        let swing = if p.transport.playing {
            (p.transport.beat.fract() as f32) * 0.1
        } else {
            0.0
        };
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, 80.0, p.rate)?;
        let out = self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity;
        let side = if wide >= 0.5 { 0.3 + swing } else { 0.0 };
        Some([out * (1.0 - side), out * (1.0 + side)])
    }
}

/// An effect that ducks under its side chain.
#[derive(Default)]
struct Duck {
    level: Smooth,
}

impl Effect for Duck {
    const PARAMS: &[Param] = &[Param::db("Depth", -12.0).range(-48.0, 0.0).id("depth")];
    const SIDECHAIN: bool = true;

    fn info() -> Info {
        Info::effect("Duck", "dev.superb.tests.duck")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        self.process_sidechain(planes, &[], p);
    }

    fn process_sidechain(&mut self, planes: &mut [&mut [f32]], side: &[&[f32]], p: &Params) {
        let [depth] = p.values();
        let duck = 10f32.powf(depth / 20.0);
        let frames = planes.first().map_or(0, |plane| plane.len());
        for i in 0..frames {
            let key = side
                .iter()
                .map(|s| s.get(i).map_or(0.0, |x| x.abs()))
                .fold(0.0, f32::max);
            let gain = self
                .level
                .next(if key > 0.1 { duck } else { 1.0 }, 5.0, p.rate);
            for plane in planes.iter_mut() {
                plane[i] *= gain;
            }
        }
    }
}

#[test]
fn an_instrument_plays_every_kind_of_event_without_allocating() {
    let mut synth = Poly::<Wide, 8>::default();
    synth.activate(48_000.0, 512).unwrap();
    let (mut left, mut right) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    let mut transport = Transport {
        playing: true,
        tempo: 120.0,
        ..Transport::default()
    };
    // Every event a block can carry, prepared outside the measured part.
    let blocks: Vec<Vec<Event>> = (0..64u32)
        .map(|i| {
            let pitch = 48 + (i % 12) as u8;
            let mut events = vec![
                Event::note_on(0, pitch, 0.8),
                Event::controller(16, 1, (i % 8) as f32 / 8.0),
                Event::pitch_bend(32, ((i % 5) as f32 - 2.0) / 2.0),
                Event::Pressure {
                    frame: 48,
                    channel: 0,
                    pitch: Some(pitch),
                    value: 0.5,
                },
                Event::Pressure {
                    frame: 64,
                    channel: 0,
                    pitch: None,
                    value: 0.25,
                },
                Event::Param {
                    frame: 80,
                    id: 0,
                    value: 400.0 + 100.0 * i as f32,
                },
                Event::controller(96, 64, if i % 4 < 2 { 1.0 } else { 0.0 }),
                Event::note_off(256, pitch),
            ];
            events.extend(Event::from_midi(300, 0xE0, 0, 64));
            if i % 16 == 15 {
                events.push(Event::AllNotesOff { frame: 400 });
            }
            sort_by_frame(&mut events);
            events
        })
        .collect();
    // Warm-up block.
    synth.process(&mut [&mut left, &mut right], &blocks[0]);

    assert_no_alloc(|| {
        for (i, events) in blocks.iter().enumerate() {
            transport.beat = i as f64 * 0.5;
            synth.transport(transport);
            let frames = if i % 2 == 0 { 512 } else { 300 };
            synth.process(&mut [&mut left[..frames], &mut right[..frames]], events);
        }
    });
    assert!(left.iter().chain(&right).any(|x| *x != 0.0), "it played");
}

#[test]
fn an_effect_ducks_under_its_side_chain_without_allocating() {
    let mut fx = Fx::<Duck>::default();
    assert!(fx.sidechain());
    fx.activate(48_000.0, 256).unwrap();
    let key: Vec<f32> = (0..256).map(|i| if i < 128 { 0.9 } else { 0.0 }).collect();
    let (mut left, mut right) = (vec![0.5f32; 256], vec![0.5f32; 256]);
    let depth = [Event::Param {
        frame: 0,
        id: 0,
        value: -24.0,
    }];
    fx.side_input(&[&key, &key]);
    fx.process(&mut [&mut left, &mut right], &depth);

    assert_no_alloc(|| {
        for i in 0..64 {
            left.fill(0.5);
            right.fill(0.5);
            if i % 2 == 0 {
                fx.side_input(&[&key, &key]);
            } else {
                fx.side_input(&[]);
            }
            fx.process(
                &mut [&mut left, &mut right],
                if i % 8 == 0 { &depth } else { &[] },
            );
        }
    });
}
