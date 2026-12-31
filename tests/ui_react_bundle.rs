//! The real React bundle (packages/react, `bun run bundle:hermes`) in
//! Hermes against a session, through the screen's layout and hit test: the
//! transport, the arrangement (its clips where superb::daw::state::geometry puts
//! them, a ruler press that seeks, a clip drag that moves the clip in one
//! undo step), a mixer strip's fader, a device panel's knob and bypass, and
//! the native meters and playhead fed by a high-rate frame. Skipped, with a
//! note, when the bundle has not been built.

#![cfg(all(feature = "ui", feature = "bridge", feature = "geometry"))]

#[path = "../examples/ui/live/mod.rs"]
mod live;

use live::{apply, centre, click, find_text, Live};
use superb::daw::bridge::{Command, Gesture};
use superb::daw::state::geometry::Arrangement;
use superb::ui::{HighRate, Kind, Screen};

fn bundle() -> Option<String> {
    let path =
        std::env::var("SUPERB_REACT_BUNDLE").unwrap_or_else(|_| "/tmp/superb-react/app.js".into());
    if std::path::Path::new(&path).exists() {
        Some(path)
    } else {
        eprintln!("skipped: no bundle at {path} (cd packages/react && bun run bundle:hermes)");
        None
    }
}

fn phases(sent: &[Command]) -> Vec<&'static str> {
    sent.iter()
        .map(|c| match c {
            Command::Volume { gesture, .. }
            | Command::Pan { gesture, .. }
            | Command::Param { gesture, .. }
            | Command::Tempo { gesture } => match gesture {
                Gesture::Begin => "begin",
                Gesture::Perform { .. } => "perform",
                Gesture::End => "end",
            },
            _ => "other",
        })
        .collect()
}

/// Drags from `from` through `to` (each a point) with the left button.
fn drag(screen: &mut Screen, live: &mut Live, path: &[(f32, f32)]) {
    let (x, y) = path[0];
    let mut events = screen.pointer_move(x, y);
    events.extend(screen.pointer_down(0));
    for (x, y) in &path[1..] {
        events.extend(screen.pointer_move(*x, *y));
    }
    events.extend(screen.pointer_up(0));
    let o = live.events(&events);
    apply(screen, &o).unwrap();
}

/// What the bundle sent, less Resync: this test reads the bridge's
/// snapshot directly to check the session, and each read while the
/// transport plays moves the base the next events count from, so the
/// bundle sees a revision gap and (correctly) asks to resync.
fn sent(live: &Live) -> Vec<Command> {
    live.sent
        .iter()
        .filter(|c| !matches!(c, Command::Resync))
        .cloned()
        .collect()
}

#[test]
fn daw_and_plugin_components_drive_the_session() {
    let Some(bundle) = bundle() else { return };
    let (mut live, first) = Live::new(&bundle, false).unwrap();
    let mut screen = Screen::default();
    screen.resize(1100.0, 720.0, 1.0);
    apply(&mut screen, &first).unwrap();
    screen.paint();
    let snap = live.link.snapshot(&mut live.set).unwrap();
    let id = |name: &str| snap.tracks.iter().find(|t| t.name == name).unwrap().id;
    let (bass, pad) = (id("Bass"), id("Pad"));

    // Hover restyles a button (a commit, so a frame); a still move does not.
    let stop = find_text(&screen, "Stop").unwrap();
    let (x, y) = centre(&mut screen, stop).unwrap();
    let o = live.events(&screen.pointer_move(x, y));
    apply(&mut screen, &o).unwrap();
    assert!(screen.needs_redraw(), "hover restyled the button");
    screen.paint();
    assert!(screen.pointer_move(x + 1.0, y).is_empty());

    // Play.
    let play = find_text(&screen, "Play").unwrap();
    let (x, y) = centre(&mut screen, play).unwrap();
    let o = live.events(&click(&mut screen, x, y));
    apply(&mut screen, &o).unwrap();
    assert_eq!(sent(&live), [Command::Play]);

    // The arrangement's clips are where the Rust geometry puts them.
    let playhead = screen
        .tree
        .iter()
        .find(|(_, n)| n.kind == Kind::Playhead)
        .map(|(id, _)| id)
        .expect("a playhead node");
    let content = screen.tree.node(playhead).unwrap().parent;
    let origin = screen.laid().get(content).unwrap().rect();
    let layer = screen.tree.node(content).unwrap().children[2];
    let lanes = Arrangement::default();
    let rust = lanes.clips(&live.set);
    let drawn: Vec<_> = screen.tree.node(layer).unwrap().children.clone();
    assert_eq!(drawn.len(), rust.len());
    for (node, c) in drawn.iter().zip(&rust) {
        let b = screen.laid().get(*node).unwrap().rect();
        let r = c.rect;
        assert_eq!(
            (b.x - origin.x, b.y - origin.y, b.w, b.h),
            (r.x, r.y, r.w, r.h),
            "clip {}",
            c.name
        );
    }

    // Press the ruler at beat 8.3: the playhead goes to beat 8.
    live.sent.clear();
    let (x, y) = (origin.x + lanes.x_of(8.3), origin.y + 10.0);
    let o = live.events(&click(&mut screen, x, y));
    apply(&mut screen, &o).unwrap();
    assert_eq!(sent(&live), [Command::Seek { beat: 8.0 }]);
    let t = live.link.snapshot(&mut live.set).unwrap().transport;
    assert_eq!((t.beats, t.position.as_str()), (8.0, "3.1.1"));

    // Drag the Bass clip 24 beats right and two rows down, onto Pad.
    let clip = rust
        .iter()
        .find(|c| c.name == "Bass" || c.track.raw() == bass)
        .unwrap();
    let (cx, cy) = (origin.x + clip.rect.x + 10.0, origin.y + clip.rect.y + 10.0);
    let start = snap
        .clips
        .iter()
        .find(|c| c.id == clip.clip.raw())
        .unwrap()
        .start;
    live.sent.clear();
    drag(
        &mut screen,
        &mut live,
        &[
            (cx, cy),
            (cx + 100.0, cy + 30.0),
            (cx + 24.0 * 28.0 + 4.0, cy + 2.0 * 58.0),
        ],
    );
    let moved = Command::MoveClip {
        clip: clip.clip.raw(),
        track: pad,
        beat: start + 24.0,
    };
    assert_eq!(sent(&live), [moved], "one MoveClip on release");
    let now = live.link.snapshot(&mut live.set).unwrap();
    let c = now.clips.iter().find(|c| c.id == clip.clip.raw()).unwrap();
    assert_eq!((c.track, c.start), (pad, start + 24.0));
    live.link.apply(&mut live.set, Command::Undo).unwrap();
    let o = live.tick(0);
    apply(&mut screen, &o).unwrap();
    let back = live.link.snapshot(&mut live.set).unwrap();
    let c = back.clips.iter().find(|c| c.id == clip.clip.raw()).unwrap();
    assert_eq!((c.track, c.start), (bass, start), "one undo step");

    // The Bass mixer strip's fader: press at the middle, drag to a quarter.
    // (Bass's strip is the "0.0 dB" text's parent with the fader row; the
    // gain knobs of other devices can read "0.0 dB" too.)
    let strip = screen
        .tree
        .iter()
        .filter(|(_, n)| n.kind == Kind::Text && n.text == "0.0 dB")
        .map(|(_, n)| n.parent)
        .find(|&p| screen.tree.node(p).is_some_and(|p| p.children.len() > 4))
        .unwrap();
    let row = screen.tree.node(strip).unwrap().children[4];
    let fader = screen.tree.node(row).unwrap().children[0];
    let f = screen.laid().get(fader).unwrap().rect();
    live.sent.clear();
    drag(
        &mut screen,
        &mut live,
        &[
            (f.x + 5.0, f.y + f.h / 2.0),
            (f.x + 40.0, f.y + f.h * 0.6),
            (f.x + 40.0, f.y + f.h * 0.75),
        ],
    );
    assert_eq!(
        phases(&sent(&live)),
        ["begin", "perform", "perform", "perform", "end"]
    );
    assert_eq!(live.volume("Bass"), Some(-43.5));
    assert!(
        find_text(&screen, "-43.5 dB").is_some(),
        "the strip shows it"
    );
    live.link.apply(&mut live.set, Command::Undo).unwrap();
    assert_eq!(live.volume("Bass"), Some(0.0), "one undo step");

    // The device panel (Bass is selected, by the clip drag): Cutoff's knob
    // up 30 px is a fifth of its log travel, 1.2 kHz to about 4.8 kHz; one
    // gesture, one undo step.
    let cutoff = find_text(&screen, "Cutoff").unwrap();
    let control = screen.tree.node(cutoff).unwrap().parent;
    let knob = screen.tree.node(control).unwrap().children[0];
    let (kx, ky) = centre(&mut screen, knob).unwrap();
    let value = |live: &mut Live| {
        let s = live.link.snapshot(&mut live.set).unwrap();
        s.devices.iter().find(|d| d.track == bass).unwrap().devices[0].controls[0].value
    };
    let before = value(&mut live);
    live.sent.clear();
    drag(
        &mut screen,
        &mut live,
        &[(kx, ky), (kx, ky - 15.0), (kx, ky - 30.0)],
    );
    assert_eq!(phases(&sent(&live)), ["begin", "perform", "perform", "end"]);
    let after = value(&mut live);
    assert!(after > before * 3.0, "{before} Hz -> {after} Hz");
    live.link.apply(&mut live.set, Command::Undo).unwrap();
    assert_eq!(value(&mut live), before, "one undo step");

    // Bypass the compressor.
    let on = find_text(&screen, "On").unwrap();
    let (x, y) = centre(&mut screen, on).unwrap();
    live.sent.clear();
    let o = live.events(&click(&mut screen, x, y));
    apply(&mut screen, &o).unwrap();
    assert!(matches!(
        sent(&live)[..],
        [Command::Device { on: false, .. }]
    ));
    assert!(
        find_text(&screen, "Off").is_some(),
        "the panel shows it bypassed"
    );

    // Meters: Bass has one in its header, its strip and its device chain,
    // drawn from the high-rate frame without React.
    let meters = screen
        .tree
        .iter()
        .filter(|(_, n)| n.kind == Kind::Meter && n.props.track == Some(bass))
        .count();
    assert_eq!(meters, 3);
    screen.paint();
    let commits_before = live.sent.len();
    assert!(screen.high_rate(
        &HighRate {
            playing: true,
            beats: 2.0,
            meters: vec![(bass, 0.5, 0.25)],
            ..HighRate::default()
        },
        0.016
    ));
    assert!(screen.needs_redraw());
    assert_eq!(screen.level(bass), (0.5, 0.25));
    assert_eq!(live.sent.len(), commits_before, "no React round trip");
}
