//! A subtractive synth as a VST3, Audio Unit and CLAP plugin: saw ->
//! low-pass filter -> amp envelope, eight voices, played over MIDI, the mod
//! wheel opening the filter and the pitch bend wheel bending two semitones.
//! To make the bundles:
//!
//! cargo superb bundle examples/plugins/subtractive

use superb::dsp::*;

#[derive(Default)]
struct Sub { osc: Saw, filter: Lowpass, amp: Adsr }

impl Voice for Sub {
    const PARAMS: &[Param] = &[
        Param::hz("Cutoff", 1_200.0).id("cutoff"),
        Param::ms("Release", 250.0).id("release"),
    ];

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let [cutoff, release] = p.values();
        let cutoff = cutoff * (1.0 + 4.0 * p.midi.mod_wheel(note.channel));
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
    }
}

export_plugin!(Poly<Sub, 8>);
