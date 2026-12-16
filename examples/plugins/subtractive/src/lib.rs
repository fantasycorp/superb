//! A subtractive synth as a VST3 plugin: saw -> low-pass filter -> amp
//! envelope, eight voices, played over MIDI. To make Sub.vst3:
//!
//! cargo run --example bundle --features vst3 -- examples/plugins/subtractive

use superb::dsp::*;

#[derive(Default)]
struct Sub { osc: Saw, filter: Lowpass, amp: Adsr }

impl Voice for Sub {
    const PARAMS: &[Param] = &[Param::hz("Cutoff", 1_200.0), Param::ms("Release", 250.0)];

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let [cutoff, release] = p.values();
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
    }
}

export_vst3!(Poly<Sub, 8>);
