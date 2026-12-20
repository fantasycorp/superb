//! `cargo superb dev examples/plugins/drive-ui`: the editor in a window of
//! its own, a test tone running through the drive behind it, reloading
//! whenever `ui/dist/editor.js` is rebuilt.

fn main() {
    superb_ui::plugin::dev::<drive_ui::DriveUiPlugin>(drive_ui::editor);
}
