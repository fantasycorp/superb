//! The built-in subtractive synth: the website's plugin example, shipped.

use crate::plugin::{Adsr, Info, Lowpass, Note, Param, Params, Poly, Saw, Voice};

/// One note of [`Subtractive`]: a saw through a resonant low-pass, shaped
/// by an attack-release envelope. Parameters, in order: Cutoff (Hz),
/// Resonance (0..1), Attack and Release (ms).
#[derive(Clone, Debug, Default)]
pub struct SubtractiveVoice {
    osc: Saw,
    filter: Lowpass,
    amp: Adsr,
}

impl Voice for SubtractiveVoice {
    const PARAMS: &'static [Param] = &[
        Param::hz("Cutoff", 1_200.0),
        Param::new("Resonance", 0.0, 1.0, 0.3),
        Param::ms("Attack", 5.0).range(0.0, 2_000.0),
        Param::ms("Release", 250.0),
    ];

    fn info() -> Info {
        Info::instrument("Subtractive", "dev.superb.subtractive")
    }

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let [cutoff, resonance, attack, release] = p.values();
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self
            .amp
            .next(note.held, attack, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, resonance, p.rate) * amp * note.velocity)
    }
}

/// The built-in subtractive synth: eight [`SubtractiveVoice`]s.
///
/// ```
/// use superb::plugin::{Event, Processor, Subtractive};
///
/// let mut synth = Subtractive::new();
/// synth.activate(48_000.0, 128)?;
/// assert_eq!(synth.info().name, "Subtractive");
/// assert_eq!(synth.params()[0].name, "Cutoff");
/// let mut out = vec![0.0; 128];
/// synth.process(&mut [&mut out[..]], &[Event::note_on(0, 45, 1.0)]);
/// assert!(out.iter().any(|s| s.abs() > 0.05));
/// # Ok::<(), superb::audio::SuperbError>(())
/// ```
pub type Subtractive = Poly<SubtractiveVoice, 8>;
