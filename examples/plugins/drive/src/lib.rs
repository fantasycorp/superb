//! A saturating drive as a VST3, Audio Unit and CLAP effect: one `Effect`,
//! exported with `Fx`. The same type runs inside Superb as
//! `Fx::<Drive>::new()`.
//!
//! cargo superb bundle examples/plugins/drive

use superb::dsp::*;

#[derive(Default)]
pub struct Drive {
    gain: Smooth,
}

impl Effect for Drive {
    // The id keeps saved sessions and automation working if the name or
    // the order ever changes.
    const PARAMS: &[Param] = &[Param::db("Drive", 12.0).range(0.0, 36.0).id("drive")];
    const PRESETS: &[Preset] = &[
        Preset::new("Warm", &[("drive", 6.0)]),
        Preset::new("Fuzz", &[("drive", 30.0)]),
    ];

    fn info() -> Info {
        Info::effect("Drive", "dev.superb.examples.drive")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [drive] = p.values();
        let target = 10f32.powf(drive / 20.0);
        let frames = planes.first().map_or(0, |plane| plane.len());
        for i in 0..frames {
            // Glides to a new setting over 20 ms instead of clicking.
            let gain = self.gain.next(target, 20.0, p.rate);
            for plane in planes.iter_mut() {
                plane[i] = (plane[i] * gain).tanh();
            }
        }
    }
}

export_plugin!(Fx<Drive>);
