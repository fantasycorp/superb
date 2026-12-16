//! A saturating drive as a VST3 effect: one `Effect`, exported with
//! `Fx`. The same type runs inside Superb as `Fx::<Drive>::new()`.
//!
//! cargo run --example bundle --features vst3 -- examples/plugins/drive

use superb::dsp::*;

#[derive(Default)]
pub struct Drive;

impl Effect for Drive {
    const PARAMS: &[Param] = &[Param::db("Drive", 12.0).range(0.0, 36.0)];

    fn info() -> Info {
        Info::effect("Drive", "dev.superb.examples.drive")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [drive] = p.values();
        let gain = 10f32.powf(drive / 20.0);
        for plane in planes.iter_mut() {
            for x in plane.iter_mut() {
                *x = (*x * gain).tanh();
            }
        }
    }
}

export_vst3!(Fx<Drive>);
