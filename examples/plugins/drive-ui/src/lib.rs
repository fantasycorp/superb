//! A saturating drive + tone VST3 effect with an embedded `@superb/react`
//! editor (`IPlugView`).
//!
//! 1. Bundle the React editor:
//!    `cd packages/react && bun build ../../examples/plugins/drive-ui/ui/editor.tsx --outfile ../../examples/plugins/drive-ui/ui/editor.js --target browser --format iife --production --keep-names`
//! 2. Build and verify the `.vst3` bundle:
//!    `cargo run --example bundle --features vst3 -- examples/plugins/drive-ui`

use superb::dsp::*;

#[derive(Default)]
pub struct DriveUi {
    tone: [Lowpass; 2],
}

impl Effect for DriveUi {
    const PARAMS: &[Param] = &[
        Param::db("Drive", 12.0).range(0.0, 36.0),
        Param::hz("Tone", 6_000.0).range(400.0, 18_000.0),
        Param::db("Output", -3.0).range(-24.0, 6.0),
    ];

    fn info() -> Info {
        Info::effect("Drive UI", "dev.superb.examples.drive_ui")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [drive, tone_hz, out_db] = p.values();
        let gain = 10f32.powf(drive / 20.0);
        let out = 10f32.powf(out_db / 20.0);
        for (ch, plane) in planes.iter_mut().enumerate() {
            let filter = &mut self.tone[ch.min(1)];
            for x in plane.iter_mut() {
                let sat = (*x * gain).tanh();
                *x = filter.next(sat, tone_hz, 0.25, p.rate) * out;
            }
        }
    }
}

fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb_native_ui::plugin::editor(host, include_str!("../ui/editor.js"), 420, 200)
}

export_vst3!(Fx<DriveUi>, editor = editor);
export_au!(Fx<DriveUi>, editor = editor);
