//! A saturating drive + tone effect with an embedded `@fantasycorp/superb`
//! editor, exported as VST3, Audio Unit and CLAP.
//!
//! `cargo superb bundle examples/plugins/drive-ui` builds the editor in
//! `ui/` (its own package, `bun install` once) into `ui/dist/editor.js`,
//! then the plugin, then one bundle per format.
//! `cargo superb dev examples/plugins/drive-ui` opens the editor in a
//! window and reloads it whenever a file in `ui/` changes.

use superb::dsp::*;

#[derive(Default)]
pub struct DriveUi {
    tone: [Lowpass; 2],
}

impl Effect for DriveUi {
    const PARAMS: &[Param] = &[
        Param::db("Drive", 12.0).range(0.0, 36.0).id("drive"),
        Param::hz("Tone", 6_000.0).range(400.0, 18_000.0).id("tone"),
        Param::db("Output", -3.0).range(-24.0, 6.0).id("output"),
    ];
    const PRESETS: &[Preset] = &[
        Preset::new("Warm", &[("drive", 6.0), ("tone", 4_000.0)]),
        Preset::new("Bright", &[("drive", 14.0), ("tone", 14_000.0)]),
        Preset::new("Fuzz", &[("drive", 32.0), ("output", -9.0)]),
    ];

    fn info() -> Info {
        // Set your own vendor and Audio Unit codes before you ship.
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

/// The plugin: the drive as a stereo effect.
pub type DriveUiPlugin = Fx<DriveUi>;

/// The React editor in `ui/`, built into `ui/dist/editor.js` by
/// `cargo superb bundle`.
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb_native_ui::plugin::editor(host, superb_native_ui::editor_js!(), 420, 200)
}

export_plugin!(DriveUiPlugin, editor = editor);
