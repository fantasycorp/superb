//! An arpeggiator as a VST3, Audio Unit and CLAP plugin: hold a chord and it
//! plays the keys one at a time, in step with the host. It makes no sound of
//! its own; its notes go to the instrument the host puts after it. To make
//! the bundles:
//!
//! superb bundle examples/plugins/arpeggiator

use superb::plugin::*;

/// The lengths `Rate` offers, in quarter notes.
const RATES: [f64; 6] = [1.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0, 0.125];

const UP: usize = 0;
const DOWN: usize = 1;
const UP_DOWN: usize = 2;
const AS_PLAYED: usize = 3;

#[derive(Default)]
pub struct Arpeggiator {
    held: HeldNotes,
    clock: StepClock,
    gate: NoteGate,
    /// Steps played since the first key went down.
    position: usize,
}

impl Arpeggiator {
    /// The note of the step at hand, from the keys that are down.
    fn pick(&self, order: usize, octaves: usize) -> Option<Note> {
        let keys = match order {
            AS_PLAYED => self.held.played(),
            _ => self.held.sorted(),
        };
        let count = keys.len() * octaves;
        if count == 0 {
            return None;
        }
        let at = match order {
            DOWN => count - 1 - self.position % count,
            UP_DOWN => {
                // The ends play once: 0 1 2 1, 0 1 2 1.
                let around = (2 * count - 2).max(1);
                let at = self.position % around;
                at.min(around - at)
            }
            _ => self.position % count,
        };
        let key = keys[at % keys.len()];
        let mut pitch = usize::from(key.pitch) + 12 * (at / keys.len());
        while pitch > 127 {
            pitch -= 12;
        }
        Some(Note::new(pitch as u8, key.velocity, key.channel))
    }
}

impl NoteEffect for Arpeggiator {
    const PARAMS: &'static [Param] = &[
        Param::choice("Rate", &["1/4", "1/8", "1/8T", "1/16", "1/16T", "1/32"], 3).id("rate"),
        Param::choice("Order", &["Up", "Down", "Up-Down", "As Played"], UP).id("order"),
        Param::int("Octaves", 1, 4, 1).id("octaves"),
        Param::new("Gate", 0.05, 1.0, 0.5).id("gate"),
    ];
    const PRESETS: &'static [Preset] = &[
        Preset::new("Two Octaves Up", &[("octaves", 2.0)]),
        Preset::new(
            "Slow and Long",
            &[("rate", 1.0), ("order", 2.0), ("gate", 1.0)],
        ),
        Preset::new("Clipped", &[("rate", 5.0), ("gate", 0.2)]),
    ];

    fn info() -> Info {
        Info::note_effect("Arpeggiator", "dev.superb.examples.arpeggiator")
    }

    fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {
        let first = self.held.is_empty();
        if !self.held.hear(&event) {
            // Not a key: the mod wheel, pitch bend, pressure.
            out.send(event);
        } else if first {
            self.position = 0;
            self.clock.restart();
        }
    }

    fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {
        let [rate, order, octaves, gate] = p.values();
        let beats = RATES[(rate as usize).min(RATES.len() - 1)];
        for step in self.clock.steps(beats, frames, p) {
            if let Some(note) = self.pick(order as usize, octaves as usize) {
                self.gate.play(step.frame, note, step.frames * gate, out);
                self.position += 1;
            }
        }
        self.gate.run(frames, out);
    }
}

export_plugin!(NoteFx<Arpeggiator>);

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: u32 = 1;
    const OCTAVES: u32 = 2;

    /// A host at 120 BPM and 48 kHz: a sixteenth is 6000 frames.
    struct Host {
        fx: NoteFx<Arpeggiator>,
        notes: NoteOutput,
        now: Transport,
        at: usize,
    }

    impl Host {
        fn new(playing: bool) -> Self {
            let mut fx = NoteFx::new();
            fx.activate(48_000.0, 512).unwrap();
            Self {
                fx,
                notes: NoteOutput::with_capacity(256),
                now: Transport {
                    playing,
                    ..Transport::default()
                },
                at: 0,
            }
        }

        /// Runs `blocks` of 500 frames, `events` in the first, and gives
        /// what came out, frames counted from the start.
        fn run(&mut self, events: &[Event], blocks: usize) -> Vec<(usize, u8, bool)> {
            let mut heard = Vec::new();
            for block in 0..blocks {
                self.now.beat = self.at as f64 / 24_000.0;
                self.fx.transport(self.now);
                self.notes.start(500);
                let mut plane = [0.0; 500];
                let events = if block == 0 { events } else { &[] };
                self.fx
                    .process_notes(&mut [&mut plane], events, &mut self.notes);
                heard.extend(self.notes.events().iter().filter_map(|e| match *e {
                    Event::NoteOn { frame, pitch, .. } => {
                        Some((self.at + frame as usize, pitch, true))
                    }
                    Event::NoteOff { frame, pitch, .. } => {
                        Some((self.at + frame as usize, pitch, false))
                    }
                    _ => None,
                }));
                self.at += 500;
            }
            heard
        }

        fn played(&mut self, events: &[Event], blocks: usize) -> Vec<u8> {
            let heard = self.run(events, blocks);
            heard.iter().filter(|n| n.2).map(|n| n.1).collect()
        }
    }

    fn chord() -> [Event; 3] {
        [64, 60, 67].map(|pitch| Event::note_on(0, pitch, 0.8))
    }

    #[test]
    fn a_chord_plays_on_the_sixteenths_at_half_length() {
        assert_eq!(
            Host::new(true).run(&chord(), 48)[..6],
            [
                (0, 60, true),
                (3_000, 60, false),
                (6_000, 64, true),
                (9_000, 64, false),
                (12_000, 67, true),
                (15_000, 67, false)
            ]
        );
    }

    #[test]
    fn every_order_plays_its_own_way() {
        for (order, expected) in [
            (UP, [60, 64, 67, 60, 64, 67]),
            (DOWN, [67, 64, 60, 67, 64, 60]),
            (UP_DOWN, [60, 64, 67, 64, 60, 64]),
            (AS_PLAYED, [64, 60, 67, 64, 60, 67]),
        ] {
            let mut host = Host::new(true);
            host.fx.set_param(ORDER, order as f32);
            assert_eq!(host.played(&chord(), 72), expected, "order {order}");
        }
        let mut host = Host::new(true);
        host.fx.set_param(OCTAVES, 2.0);
        let one = [Event::note_on(0, 120, 0.8)];
        assert_eq!(host.played(&one, 24), [120, 120], "folded into range");
        let mut host = Host::new(true);
        host.fx.set_param(ORDER, UP_DOWN as f32);
        assert_eq!(host.played(&one, 24), [120, 120], "one key goes nowhere");
    }

    #[test]
    fn stopped_it_starts_with_the_key_and_stopping_ends_its_note() {
        let mut host = Host::new(false);
        let _ = host.run(&[], 5);
        let heard = host.run(&[Event::note_on(123, 60, 0.8)], 1);
        assert_eq!(heard, [(2_623, 60, true)]);

        let mut host = Host::new(true);
        assert_eq!(host.run(&chord(), 1).len(), 1);
        host.now.playing = false;
        let heard = host.run(&[Event::note_off(0, 60)], 1);
        assert_eq!(heard[0], (500, 60, false));
    }

    #[test]
    fn letting_go_ends_everything() {
        let mut host = Host::new(true);
        let mut heard = host.run(&chord(), 13);
        heard.extend(host.run(&[60, 64, 67].map(|p| Event::note_off(0, p)), 60));
        let (on, off): (Vec<_>, Vec<_>) = heard.into_iter().partition(|n| n.2);
        assert_eq!((on.len(), off.len()), (2, 2));
    }
}
