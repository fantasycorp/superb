//! Renders the demo tree offscreen to a PNG: `cargo run -p superb-native-ui
//! --example offscreen -- /tmp/superb-native-ui.png`.

use superb_native_ui::{demo_ops, offscreen, Screen};

fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/superb-native-ui.png".into());
    let mut screen = Screen::default();
    screen.commit(&demo_ops())?;
    let (w, h, scale) = (480.0, 220.0, 2.0);
    let scene = screen.scene(w, h, scale);
    let (pw, ph) = ((w * scale as f32) as u32, (h * scale as f32) as u32);
    let rgba = offscreen::render(&scene, pw, ph)?;
    offscreen::save_png(path.as_ref(), &rgba, pw, ph)?;
    println!("{path} ({pw}x{ph}, {} nodes)", screen.tree.len());
    Ok(())
}
