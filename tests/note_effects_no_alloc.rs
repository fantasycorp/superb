//! A note effect made of every note part runs without heap activity: keys,
//! controllers and parameters coming in, the host starting, looping,
//! stopping and resetting.

use superb::dsp::{
    Event, HeldNotes, NoteEffect, NoteFx, NoteGate, NoteOutput, Param, Params, Processor,
    StepClock, Transport,
};
use superb::primitives::realtime::{assert_no_alloc, CountingAllocator};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

#[derive(Default)]
struct Arp {
    held: HeldNotes,
    clock: StepClock,
    gate: NoteGate,
    position: usize,
}

impl NoteEffect for Arp {
    const PARAMS: &'static [Param] = &[Param::new("Beats", 0.01, 1.0, 0.25)];

    fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {
        if !self.held.hear(&event) {
            out.send(event);
        } else if self.held.len() == 1 {
            self.clock.restart();
        }
    }

    fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {
        let [beats] = p.values();
        for step in self.clock.steps(f64::from(beats), frames, p) {
            let keys = self.held.sorted();
            if !keys.is_empty() {
                // Longer than a step, so notes pile up in the gate.
                let note = keys[self.position % keys.len()];
                self.gate.play(step.frame, note, step.frames * 3.5, out);
                self.position += 1;
            }
        }
        self.gate.run(frames, out);
    }
}

#[test]
fn a_note_effect_runs_without_allocating_and_leaves_nothing_sounding() {
    const FRAMES: usize = 256;
    let mut fx = NoteFx::<Arp>::new();
    fx.activate(48_000.0, FRAMES).unwrap();
    let mut notes = NoteOutput::with_capacity(64);
    let (mut left, mut right) = (vec![0.0f32; FRAMES], vec![0.0f32; FRAMES]);
    let mut now = Transport {
        looping: true,
        loop_start: 1.0,
        loop_end: 2.0,
        ..Transport::default()
    };
    let (mut on, mut off) = (0, 0);

    assert_no_alloc(|| {
        for block in 0..2_000usize {
            let pitch = 40 + (block * 7 % 50) as u8;
            let events = [
                Event::note_on(3, pitch, 0.8),
                Event::controller(50, 1, 0.5),
                Event::param(90, 0, [0.01, 0.25, 0.5][block % 3]),
                Event::note_off(200, 40 + ((block + 45) * 7 % 50) as u8),
            ];
            now.playing = block % 400 < 300;
            fx.transport(now);
            notes.start(FRAMES);
            if block % 700 == 699 {
                fx.reset();
                notes.release_all(0);
            }
            fx.process_notes(&mut [&mut left, &mut right], &events, &mut notes);
            if block == 1_999 {
                notes.release_all(FRAMES as u32);
            }
            for event in notes.events() {
                match event {
                    Event::NoteOn { .. } => on += 1,
                    Event::NoteOff { .. } => off += 1,
                    _ => {}
                }
            }
            now.beat += FRAMES as f64 / 24_000.0;
            if now.beat >= now.loop_end {
                now.beat -= 1.0;
            }
        }
    });
    assert!(on > 500, "it plays: {on}");
    assert_eq!(on, off, "every note-on has its note-off");
}
