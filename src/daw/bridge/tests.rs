use super::*;
use crate::daw::state::tests::daw;
use std::path::Path;
use ts_rs::TS;

fn first(link: &mut Bridge, set: &mut Session) -> Snapshot {
    match link.events(set).unwrap() {
        Some(Event::Snapshot { snapshot }) => snapshot,
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

#[test]
fn a_snapshot_first_then_only_what_changed() {
    let (mut set, bass, keys) = daw();
    let mut link = attach(&mut set);
    let snap = first(&mut link, &mut set);
    assert_eq!(snap.revision, 1);
    assert_eq!(snap.tracks.len(), 2);
    assert_eq!(snap.clips.len(), 2);
    assert_eq!(snap.devices.len(), 2);
    assert!(
        !snap.devices[0].devices[0].controls.is_empty(),
        "the synth's knobs"
    );
    assert_eq!(link.events(&mut set).unwrap(), None, "nothing changed");

    link.apply(
        &mut set,
        Command::Mute {
            track: keys.raw(),
            on: true,
        },
    )
    .unwrap();
    match link.events(&mut set).unwrap() {
        Some(Event::Changed { revision, changes }) => {
            assert_eq!(revision, 2);
            assert!(matches!(&changes[..], [Change::Tracks { tracks }] if tracks[1].mute));
        }
        other => panic!("{other:?}"),
    }

    let clip = snap.clips[0].id;
    link.apply(
        &mut set,
        Command::MoveClip {
            clip,
            track: keys.raw(),
            beat: 2.0,
        },
    )
    .unwrap();
    let Some(Event::Changed { changes, .. }) = link.events(&mut set).unwrap() else {
        panic!()
    };
    assert!(changes.iter().any(|c| matches!(c, Change::Clips { clips } if clips.iter().any(|c| c.id == clip && c.start == 2.0))));

    link.apply(&mut set, Command::Seek { beat: 8.0 }).unwrap();
    let Some(Event::Changed { changes, .. }) = link.events(&mut set).unwrap() else {
        panic!()
    };
    assert!(
        matches!(&changes[..], [Change::Transport { transport }] if transport.position == "3.1.1")
    );

    link.apply(&mut set, Command::Resync).unwrap();
    assert_eq!(first(&mut link, &mut set).revision, link.revision());
    let _ = bass;
    let _ = std::fs::remove_dir_all(&set.folder);
}

#[test]
fn a_gesture_is_one_undo_step() {
    let (mut set, bass, _) = daw();
    let mut link = attach(&mut set);
    let before = set.history.undo_len();
    let param = Param::Instrument {
        track: bass.raw(),
        param: 0,
    };
    let control = state::devices(&mut set, bass).unwrap()[0].controls[0].clone();
    let (lo, hi) = (f64::from(control.min), f64::from(control.max));
    let drag = |link: &mut Bridge, set: &mut Session| {
        link.apply(
            set,
            Command::Param {
                param,
                gesture: Gesture::Begin,
            },
        )
        .unwrap();
        for i in 1..=4 {
            let value = lo + (hi - lo) * f64::from(i) / 5.0;
            link.apply(
                set,
                Command::Param {
                    param,
                    gesture: Gesture::Perform { value },
                },
            )
            .unwrap();
        }
        link.apply(
            set,
            Command::Param {
                param,
                gesture: Gesture::End,
            },
        )
        .unwrap();
    };
    drag(&mut link, &mut set);
    assert_eq!(set.history.undo_len(), before + 1, "four values, one step");
    drag(&mut link, &mut set);
    assert_eq!(
        set.history.undo_len(),
        before + 2,
        "end sealed it: a second drag is a second step"
    );

    for gesture in [
        Gesture::Begin,
        Gesture::Perform { value: -6.0 },
        Gesture::Perform { value: -9.0 },
        Gesture::End,
    ] {
        link.apply(
            &mut set,
            Command::Volume {
                track: bass.raw(),
                gesture,
            },
        )
        .unwrap();
    }
    assert_eq!(set.history.undo_len(), before + 3);
    assert_eq!(set.memory.track(bass).unwrap().state.volume_db, -9.0);
    link.apply(&mut set, Command::Undo).unwrap();
    assert_eq!(set.memory.track(bass).unwrap().state.volume_db, 0.0);
    let _ = std::fs::remove_dir_all(&set.folder);
}

#[test]
fn commands_decode_from_json() {
    let c = decode(br#"{"type":"param","param":{"kind":"instrument","track":3,"param":1},"gesture":{"phase":"perform","value":0.5}}"#).unwrap();
    assert_eq!(
        c,
        Command::Param {
            param: Param::Instrument { track: 3, param: 1 },
            gesture: Gesture::Perform { value: 0.5 }
        }
    );
    assert_eq!(decode(br#"{"type":"play"}"#).unwrap(), Command::Play);
    assert!(decode(br#"{"type":"explode"}"#).is_err());
    assert!(decode(b"not json").is_err());
    let back = serde_json::to_vec(&c).unwrap();
    assert_eq!(decode(&back).unwrap(), c, "round trip");
}

#[test]
fn the_frame_carries_the_playhead_and_every_meter() {
    let (mut set, bass, keys) = daw();
    let mut link = attach(&mut set);
    state::seek(&mut set, 6.0).unwrap();
    let bytes = link.frame(&set).to_vec();
    assert_eq!(bytes.len(), FRAME_HEADER + 2 * FRAME_TRACK);
    let f = Frame::decode(&bytes).unwrap();
    assert_eq!(f.beats, 6.0);
    assert!(!f.playing);
    assert_eq!(
        f.meters.iter().map(|m| m.0).collect::<Vec<_>>(),
        [bass.raw(), keys.raw()]
    );
    assert_eq!(Frame::decode(&bytes[..20]), None, "short");
    let capacity = link.frame.capacity();
    for _ in 0..100 {
        let _ = link.frame(&set);
    }
    assert_eq!(link.frame.capacity(), capacity, "no growth frame to frame");
    let _ = std::fs::remove_dir_all(&set.folder);
}

#[test]
fn two_sessions_two_bridges() {
    let (mut a, _, keys) = daw();
    let (mut b, _, _) = daw();
    let mut la = attach(&mut a);
    let mut lb = attach(&mut b);
    first(&mut la, &mut a);
    first(&mut lb, &mut b);
    la.apply(
        &mut a,
        Command::Mute {
            track: keys.raw(),
            on: true,
        },
    )
    .unwrap();
    assert!(la.events(&mut a).unwrap().is_some());
    assert_eq!(
        lb.events(&mut b).unwrap(),
        None,
        "b never heard of a's edit"
    );
    let _ = std::fs::remove_dir_all(&a.folder);
    let _ = std::fs::remove_dir_all(&b.folder);
}

/// The TypeScript types in packages/react/generated are these types. When
/// a wire type changes, regenerate them: `SUPERB_BLESS=1 cargo test
/// --features bridge --lib bridge::tests::the_typescript`.
#[test]
fn the_typescript_types_match_packages_react_generated() {
    let generated = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/react/generated");
    let tmp = std::env::temp_dir().join(format!("superb-ts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let cfg = ts_rs::Config::new()
        .with_out_dir(&tmp)
        .with_large_int("number");
    Event::export_all(&cfg).unwrap();
    Command::export_all(&cfg).unwrap();
    crate::plugin::wire::PluginSnapshot::export_all(&cfg).unwrap();
    crate::plugin::wire::PluginCommand::export_all(&cfg).unwrap();
    let read = |dir: &Path| -> Vec<(String, String)> {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .map(|d| d.flatten().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.path().extension().is_some_and(|x| x == "ts"))
            .map(|e| {
                let text = std::fs::read_to_string(e.path()).unwrap_or_default();
                (e.file_name().to_string_lossy().into_owned(), text)
            })
            .collect();
        files.sort();
        files
    };
    let want = read(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(want.len() > 10, "every wire type exported: {}", want.len());
    if std::env::var_os("SUPERB_BLESS").is_some() {
        let _ = std::fs::remove_dir_all(&generated);
        std::fs::create_dir_all(&generated).unwrap();
        for (name, text) in &want {
            std::fs::write(generated.join(name), text).unwrap();
        }
    }
    let have = read(&generated);
    let names = |v: &[(String, String)]| v.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
    assert_eq!(
        names(&have),
        names(&want),
        "packages/react/generated has other files; bless to regenerate"
    );
    for (h, w) in have.iter().zip(&want) {
        assert_eq!(
            h.1, w.1,
            "{} drifted from the Rust type; bless to regenerate",
            w.0
        );
    }
}
