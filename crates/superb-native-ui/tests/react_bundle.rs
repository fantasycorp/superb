//! The real React bundle (packages/react, `bun run bundle:hermes`) in
//! Hermes against a session: a click on Play through the hit test, and a
//! drag of the Bass fader that sends begin, performs and end and undoes in
//! one step. Skipped, with a note, when the bundle has not been built.

#![cfg(feature = "hermes")]

#[path = "../examples/live/mod.rs"]
mod live;

use live::{apply, centre, click, find_text, Live};
use superb::bridge::{Command, Gesture};
use superb_native_ui::Screen;

fn bundle() -> Option<String> {
    let path = std::env::var("SUPERB_REACT_BUNDLE")
        .unwrap_or_else(|_| "/tmp/superb-native-ui/app.js".into());
    if std::path::Path::new(&path).exists() {
        Some(path)
    } else {
        eprintln!("skipped: no bundle at {path} (cd packages/react && bun run bundle:hermes)");
        None
    }
}

#[test]
fn react_controls_drive_the_session() {
    let Some(bundle) = bundle() else { return };
    let (mut live, first) = Live::new(&bundle, false).unwrap();
    let mut screen = Screen::default();
    screen.resize(640.0, 320.0, 1.0);
    apply(&mut screen, &first).unwrap();
    assert!(!screen.needs_redraw() || screen.paints() == 0);
    screen.paint();

    // Hovering a button re-renders it (React's hovered state), so the
    // commit asks for a frame; a move that changes nothing does not.
    let stop = find_text(&screen, "Stop").unwrap();
    let (x, y) = centre(&mut screen, stop).unwrap();
    let o = live.events(&screen.pointer_move(x, y));
    apply(&mut screen, &o).unwrap();
    assert!(screen.needs_redraw(), "hover restyled the button");
    screen.paint();
    assert!(screen.pointer_move(x + 1.0, y).is_empty());
    assert!(!screen.needs_redraw());

    let play = find_text(&screen, "Play").unwrap();
    let (x, y) = centre(&mut screen, play).unwrap();
    let o = live.events(&click(&mut screen, x, y));
    apply(&mut screen, &o).unwrap();
    assert_eq!(live.sent, [Command::Play]);

    let name = find_text(&screen, "Bass").unwrap();
    let row = screen.tree.node(name).unwrap().parent;
    let fader = screen.tree.node(row).unwrap().children[4];
    let b = screen.laid().get(fader).unwrap().rect();
    let mut events = screen.pointer_move(b.x + b.w * 0.5, b.y + b.h / 2.0);
    events.extend(screen.pointer_down(0));
    for t in [0.4, -1.0, 0.25] {
        events.extend(screen.pointer_move(b.x + b.w * t, b.y + 100.0));
    }
    events.extend(screen.pointer_up(0));
    live.sent.clear();
    let o = live.events(&events);
    apply(&mut screen, &o).unwrap();
    let phases: Vec<&str> = live
        .sent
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
    assert_eq!(
        phases,
        ["begin", "perform", "perform", "perform", "perform", "end"]
    );
    let dragged = live.volume("Bass").unwrap();
    assert!((dragged - (-60.0 + 0.25 * 66.0)).abs() < 0.01, "{dragged}");
    assert!(
        find_text(&screen, &format!("{dragged:.1} dB")).is_some(),
        "React shows it"
    );
    live.link.apply(&mut live.set, Command::Undo).unwrap();
    assert_eq!(live.volume("Bass"), Some(0.0), "one undo step");

    // Press the text input to focus it, then type.
    let hint = find_text(&screen, "Tab here and type").unwrap();
    let input = screen.tree.node(hint).unwrap().parent;
    let (x, y) = centre(&mut screen, input).unwrap();
    let mut out = click(&mut screen, x, y);
    assert_eq!(screen.focus(), Some(input));
    for k in ["h", "i"] {
        out.extend(screen.key(true, k, "KeyH", false));
    }
    let o = live.events(&out);
    apply(&mut screen, &o).unwrap();
    assert!(
        find_text(&screen, "hi|").is_some(),
        "typed into the focused input"
    );
}
