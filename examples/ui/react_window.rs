//! A DAW in a window: a session with three tracks, the React demo app from
//! packages/react, and `superb::ui::app` between them. React draws the
//! session and its controls change it (a fader drag is one undo step);
//! meters and the playhead are drawn from the audio thread every frame. In
//! a debug build, rebuilding the app reloads the window.
//!
//! cd packages/react && bun run bundle:hermes
//! cargo run --features ui,bridge,devices,geometry \
//!   --example react_window -- [/tmp/superb-react/app.js]

use superb::prelude::*;
use superb::primitives::transport::LoopRange;
use superb::sequence;
use superb::ui::{Bundle, Code};

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/superb-react/app.js".into());
    let js = std::fs::read_to_string(&path)
        .map_err(|e| format!("{path}: {e} (cd packages/react && bun run bundle:hermes)"))?;
    // A file read at run time: what app_js!() embeds at build time.
    let app = Bundle {
        code: Code::Source(Box::leak(js.into_boxed_str())),
        file: Some(Box::leak(path.into_boxed_str())),
    };

    let mut session = session::new()?;
    for (name, notes, db) in [
        ("Bass", "C2 . C2 Eb2 . G2 . Bb1", 0.0),
        ("Keys", "C4+Eb4+G4 - - - Bb3+D4+F4 - - -", -6.0),
        ("Pad", "G4+Bb4 - - - - - - -", -12.0),
    ] {
        let t = track::add(&mut session, name, TrackKind::Midi)?;
        track::instrument(&mut session, t, Instrument::Subtractive)?;
        clip::add(
            &mut session,
            t,
            sequence::notes(notes, 0.5)?,
            TimePosition::ZERO,
        )?;
        track::volume(&mut session, t, db)?;
    }
    if let Err(e) = devices::output(&mut session, None) {
        eprintln!("no audio output ({e}); the transport still runs");
    }
    let whole = LoopRange::new(TimePosition::ZERO, session.memory.end_position())?;
    session::loop_range(&mut session, Some(whole))?;
    transport::looping(&mut session, true)?;

    let session = superb::ui::app(app).size(1100, 720).run(session)?;
    println!("closed with {} tracks", session.memory.track_count());
    std::fs::remove_dir_all(&session.folder).ok();
    Ok(())
}
