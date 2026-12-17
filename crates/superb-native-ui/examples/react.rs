//! The whole spike end to end, without a window: a Superb session behind
//! superb::bridge, the React app from packages/react bundled for Hermes, the
//! reconciler's ops applied to the tree, taffy and parley layout, real
//! pointer events from the screen's hit test (a click on Play, a drag of the
//! Bass fader: one gesture, one undo step), vello paint, a PNG.
//!
//! cd packages/react && bun run bundle:hermes
//! cargo run -p superb-native-ui --features hermes \
//!   --example react -- /tmp/superb-native-ui/app.js /tmp/superb-native-ui-react.png

#[path = "live/mod.rs"]
mod live;

use live::{apply, centre, click, find_text, Live};
use superb::bridge::{Command, Gesture};
use superb_native_ui::{offscreen, Screen};

fn main() -> std::result::Result<(), String> {
    let mut args = std::env::args().skip(1);
    let bundle = args
        .next()
        .unwrap_or_else(|| "/tmp/superb-native-ui/app.js".into());
    let out = args
        .next()
        .unwrap_or_else(|| "/tmp/superb-native-ui-react.png".into());
    let (w, h, scale) = (640.0, 320.0, 2.0);

    let t0 = std::time::Instant::now();
    // No audio device: the example stays silent (the transport still runs).
    let (mut live, first) = Live::new(&bundle, false)?;
    let started = t0.elapsed();
    let mut screen = Screen::default();
    screen.resize(w, h, scale);
    apply(&mut screen, &first)?;

    // Click Play where the hit test finds it.
    let play = find_text(&screen, "Play").ok_or("no Play button")?;
    let (x, y) = centre(&mut screen, play).ok_or("Play is not laid out")?;
    let events = click(&mut screen, x, y);
    let o = live.events(&events);
    apply(&mut screen, &o)?;
    // Playback starts on the audio thread a moment later (with no audio
    // device here, it does not: the button keeps reading Play).
    for _ in 0..50 {
        if find_text(&screen, "Pause").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        let o = live.tick(10);
        apply(&mut screen, &o)?;
    }
    println!(
        "click on Play ({} events) sent {:?}; the button now reads {}",
        events.len(),
        live.sent.first(),
        if find_text(&screen, "Pause").is_some() {
            "Pause"
        } else {
            "Play"
        }
    );

    // Drag the Bass fader from the middle to a quarter, outside the window
    // and back: one gesture.
    let name = find_text(&screen, "Bass").ok_or("no Bass track")?;
    let row = screen.tree.node(name).map(|n| n.parent).ok_or("no row")?;
    let fader = screen.tree.node(row).ok_or("no row")?.children[4];
    let b = screen.laid().get(fader).ok_or("no fader")?.rect();
    let before = live.volume("Bass").ok_or("no Bass volume")?;
    let sent = live.sent.len();
    let mut events = screen.pointer_move(b.x + b.w / 2.0, b.y + b.h / 2.0);
    events.extend(screen.pointer_down(0));
    for x in [0.45, 0.4, -0.2, 0.3, 0.25] {
        events.extend(screen.pointer_move(b.x + b.w * x, b.y + 200.0));
    }
    events.extend(screen.pointer_up(0));
    let o = live.events(&events);
    apply(&mut screen, &o)?;
    let gestures: Vec<&str> = live.sent[sent..]
        .iter()
        .map(|c| match c {
            Command::Volume {
                gesture: Gesture::Begin,
                ..
            } => "begin",
            Command::Volume {
                gesture: Gesture::Perform { .. },
                ..
            } => "perform",
            Command::Volume {
                gesture: Gesture::End,
                ..
            } => "end",
            _ => "other",
        })
        .collect();
    let dragged = live.volume("Bass").ok_or("no Bass volume")?;
    let shown = find_text(&screen, &format!("{dragged:.1} dB")).is_some();
    let o = {
        live.link
            .apply(&mut live.set, Command::Undo)
            .map_err(|e| e.to_string())?;
        live.tick(0)
    };
    apply(&mut screen, &o)?;
    let undone = live.volume("Bass").ok_or("no Bass volume")?;
    println!(
        "fader drag: {} ({} commands), Bass {before:.1} dB -> {dragged:.1} dB (shown: {shown}), one undo -> {undone:.1} dB",
        gestures.join(" "),
        gestures.len()
    );

    let scene = screen.scene(w, h, scale);
    let (pw, ph) = ((w * scale as f32) as u32, (h * scale as f32) as u32);
    let rgba = offscreen::render(&scene, pw, ph)?;
    offscreen::save_png(out.as_ref(), &rgba, pw, ph)?;
    println!(
        "{out}: {} nodes; bundle and first snapshot in {started:?}",
        screen.tree.len()
    );
    Ok(())
}
