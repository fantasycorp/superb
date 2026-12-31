//! A fader drag through the screen's input rules, turned into bridge
//! commands the way @fantasycorp/superb's Fader and Volume do (begin on press,
//! perform on every captured move, end on release), applied to a real
//! session: one undo step per drag, however far the pointer wanders.

#![cfg(all(feature = "ui-render", feature = "bridge"))]

use superb::daw::bridge::{self, Command, Gesture};
use superb::daw::*;
use superb::ui::{Screen, UiEvent};

/// What packages/react/src/components.ts's Fader does with the events its
/// node gets: the value from the pointer's x inside the track.
fn fader(events: &[UiEvent], node: u32, track: u64, (min, max): (f64, f64)) -> Vec<Command> {
    let value = |e: &UiEvent, b: &superb::ui::Target| {
        let t = ((e.x - b.x) / b.w).clamp(0.0, 1.0) as f64;
        min + t * (max - min)
    };
    let mut out = Vec::new();
    for e in events {
        let Some(b) = e.path.iter().find(|b| b.id == node) else {
            continue;
        };
        let gesture = match e.kind {
            "pointerdown" => {
                out.push(Command::Volume {
                    track,
                    gesture: Gesture::Begin,
                });
                Gesture::Perform { value: value(e, b) }
            }
            "pointermove" => Gesture::Perform { value: value(e, b) },
            "pointerup" => Gesture::End,
            _ => continue,
        };
        out.push(Command::Volume { track, gesture });
    }
    out
}

#[test]
fn a_fader_drag_is_one_gesture_and_one_undo_step() {
    let e = |e: SuperbError| e.to_string();
    let mut set = session::new().map_err(e).unwrap();
    let bass = track::add(&mut set, "Bass", TrackKind::Midi).unwrap();
    track::instrument(&mut set, bass, Instrument::Subtractive).unwrap();
    let mut link = bridge::attach(&mut set);
    let id = link.snapshot(&mut set).unwrap().tracks[0].id;

    // A row with a label and a 200 px fader track (with a fill inside that
    // lets the pointer through), at 10, 10.
    let mut screen = Screen::default();
    screen.resize(400.0, 100.0, 1.0);
    screen
        .commit(
            r#"[
        {"op":"create","id":1,"kind":"view","style":{"flexDirection":"row","padding":10,"gap":10}},
        {"op":"create","id":2,"kind":"text","text":"Bass","style":{"width":60}},
        {"op":"create","id":3,"kind":"view","style":{"width":200,"height":20},"props":{"focusable":true}},
        {"op":"create","id":4,"kind":"view","style":{"position":"absolute","left":0,"top":0,"bottom":0,"width":"50%"},"props":{"pointerEventsNone":true}},
        {"op":"append","parent":0,"child":1},
        {"op":"append","parent":1,"child":2},
        {"op":"append","parent":1,"child":3},
        {"op":"append","parent":3,"child":4}
    ]"#,
        )
        .unwrap();
    let track_box = screen.laid().get(3).unwrap().rect();
    assert_eq!((track_box.x, track_box.w), (80.0, 200.0));

    // Press on the fill (it passes the pointer to the track), drag past
    // both ends and outside the window, release outside.
    let mut events = screen.pointer_move(100.0, 20.0);
    events.extend(screen.pointer_down(0));
    for (x, y) in [(130.0, 25.0), (500.0, 90.0), (-50.0, 300.0), (230.0, 400.0)] {
        events.extend(screen.pointer_move(x, y));
    }
    events.extend(screen.pointer_up(0));
    let commands = fader(&events, 3, id, (-60.0, 6.0));
    let phases: Vec<String> = commands
        .iter()
        .map(|c| match c {
            Command::Volume {
                gesture: Gesture::Perform { value },
                ..
            } => format!("{value:.1}"),
            Command::Volume { gesture, .. } => format!("{gesture:?}"),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        phases,
        ["Begin", "-53.4", "-43.5", "6.0", "-60.0", "-10.5", "End"],
        "begin, the press, four captured moves (clamped), end"
    );
    for c in commands {
        link.apply(&mut set, c).unwrap();
    }
    assert_eq!(set.memory.track(bass).unwrap().state.volume_db, -10.5);
    link.apply(&mut set, Command::Undo).unwrap();
    assert_eq!(
        set.memory.track(bass).unwrap().state.volume_db,
        0.0,
        "one undo takes back the whole drag"
    );
    let _ = std::fs::remove_dir_all(&set.folder);
}
