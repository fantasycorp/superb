//! Shadows, gradients, transforms and paths, rendered offscreen to a PNG:
//! `cargo run -p superb-native-ui --example effects -- /tmp/effects.png`.

use superb_native_ui::{offscreen, Screen};

const OPS: &str = r##"[
  {"op":"create","id":1,"kind":"view","style":{"flex":1,"flexDirection":"row","gap":24,"padding":24,"alignItems":"center",
    "backgroundGradient":{"angle":180,"stops":["#27272a","#09090b"]}}},
  {"op":"append","parent":0,"child":1},
  {"op":"create","id":2,"kind":"view","style":{"width":120,"height":120,"borderRadius":16,"backgroundColor":"#3f3f46",
    "boxShadow":{"x":0,"y":10,"blur":15,"color":"#000000aa"},"alignItems":"center","justifyContent":"center"}},
  {"op":"append","parent":1,"child":2},
  {"op":"create","id":3,"kind":"view","style":{"width":80,"height":80,"borderRadius":40,"borderWidth":2,"borderColor":"#f97316",
    "backgroundGradient":{"angle":135,"stops":["#52525b","#18181b"]},"alignItems":"center","transform":{"rotate":135}}},
  {"op":"append","parent":2,"child":3},
  {"op":"create","id":4,"kind":"view","style":{"width":4,"height":24,"marginTop":6,"borderRadius":2,"backgroundColor":"#f97316"}},
  {"op":"append","parent":3,"child":4},
  {"op":"create","id":5,"kind":"path","style":{"width":64,"height":64},
    "props":{"d":"M2 12 C5 4 8 4 12 12 S19 20 22 12","viewBox":[0,0,24,24],"stroke":"#38bdf8","strokeWidth":2}},
  {"op":"append","parent":1,"child":5},
  {"op":"create","id":6,"kind":"path","style":{"width":48,"height":48},
    "props":{"d":"M12 2 L22 22 L2 22 Z","fill":"#f43f5e"}},
  {"op":"append","parent":1,"child":6}
]"##;

fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/superb-effects.png".into());
    let mut screen = Screen::default();
    screen.commit(OPS)?;
    let (w, h, scale) = (420.0, 180.0, 2.0);
    let scene = screen.scene(w, h, scale);
    let (pw, ph) = ((w * scale as f32) as u32, (h * scale as f32) as u32);
    let rgba = offscreen::render(&scene, pw, ph)?;
    offscreen::save_png(path.as_ref(), &rgba, pw, ph)?;
    println!("{path} ({pw}x{ph})");
    Ok(())
}
