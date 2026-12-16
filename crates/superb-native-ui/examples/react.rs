//! The whole spike end to end: a Superb session behind superb::bridge, the
//! React app from packages/react bundled for Hermes, the reconciler's ops
//! applied to the tree, taffy and parley layout, vello paint, a PNG.
//!
//! cd packages/react && OUT=/tmp/superb-native-ui/app.js bun run bundle:hermes
//! HERMES_SRC=.. HERMES_BUILD=.. cargo run -p superb-native-ui --features hermes \
//!   --example react -- /tmp/superb-native-ui/app.js /tmp/superb-native-ui-react.png

use superb::bridge;
use superb::prelude::*;
use superb_native_ui::hermes::Engine;
use superb_native_ui::{offscreen, Kind, Screen};

fn main() -> std::result::Result<(), String> {
    let mut args = std::env::args().skip(1);
    let bundle = args
        .next()
        .unwrap_or_else(|| "/tmp/superb-native-ui/app.js".into());
    let out = args
        .next()
        .unwrap_or_else(|| "/tmp/superb-native-ui-react.png".into());

    let e = |e: SuperbError| e.to_string();
    let mut set = session::new().map_err(e)?;
    let bass = track::add_instrument(&mut set, "Bass", Instrument::Subtractive).map_err(e)?;
    clip::write(&mut set, bass, "C2 . C2 Eb2 . G2 . Bb1").map_err(e)?;
    let keys = track::add_instrument(&mut set, "Keys", Instrument::Subtractive).map_err(e)?;
    track::volume(&mut set, keys, -6.0).map_err(e)?;
    let mut link = bridge::attach(&mut set);
    let _ = devices::output(&mut set, None);

    let mut js = Engine::new();
    let mut screen = Screen::default();
    let t0 = std::time::Instant::now();
    js.eval(
        &std::fs::read_to_string(&bundle).map_err(|e| format!("{bundle}: {e}"))?,
        "app.js",
    )?;
    let first = t0.elapsed();
    let snapshot = link.snapshot(&mut set).map_err(e)?;
    js.call(
        "__superbSnapshot",
        &serde_json::to_string(&snapshot).map_err(|e| e.to_string())?,
    )?;
    js.call("__superbTick", "0")?;
    let drain = |js: &mut Engine, screen: &mut Screen| -> std::result::Result<usize, String> {
        let outbox = js.take();
        for line in &outbox.logs {
            eprintln!("js: {line}");
        }
        for c in &outbox.commits {
            screen.commit(c)?;
        }
        Ok(outbox.commits.len())
    };
    let commits = drain(&mut js, &mut screen)?;

    // Press "Play": the renderer's hit test would find this node; here we
    // find it by its text, and the press goes back through React state.
    let play = (1..10_000u32)
        .find(|id| {
            screen.tree.node(*id).is_some_and(|n| {
                n.kind == Kind::View
                    && n.children
                        .iter()
                        .any(|c| screen.tree.node(*c).is_some_and(|t| t.text == "Play"))
            })
        })
        .ok_or("no Play button")?;
    js.call("__superbPress", &play.to_string())?;
    // As the window does: apply what React sent, hand back what changed.
    for json in js.take().sent {
        let command = bridge::decode(json.as_bytes()).map_err(|e| e.to_string())?;
        println!("press sent {command:?}");
        link.apply(&mut set, command).map_err(e)?;
    }
    // Starting playback takes effect on the audio thread a moment later.
    let mut event = None;
    for _ in 0..50 {
        event = link.events(&mut set).map_err(e)?;
        if event.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if let Some(event) = event {
        js.queue_for_js(String::from_utf8(bridge::encode(&event)).map_err(|e| e.to_string())?);
    }
    js.call("__superbTick", "0")?;
    let after = drain(&mut js, &mut screen)?;

    let (w, h, scale) = (560.0, 220.0, 2.0);
    let scene = screen.scene(w, h, scale);
    let (pw, ph) = ((w * scale as f32) as u32, (h * scale as f32) as u32);
    let rgba = offscreen::render(&scene, pw, ph)?;
    offscreen::save_png(out.as_ref(), &rgba, pw, ph)?;
    println!("{out}: {} nodes, {commits} commits before the press and {after} after; bundle ran in {first:?}", screen.tree.len());
    let _ = std::fs::remove_dir_all(&set.folder);
    Ok(())
}
