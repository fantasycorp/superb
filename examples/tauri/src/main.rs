//! A DAW in a Tauri window: a session with three synth tracks, played
//! through the default output, and the React app in ui/ drawing it. The
//! page connects to the session by itself (tauri-plugin-superb).
//!
//! cd examples/tauri/ui && bun run build && cd .. && cargo run

use superb::prelude::*;
use superb::primitives::transport::LoopRange;
use superb::sequence;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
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

    tauri::Builder::default()
        .plugin(tauri_plugin_superb::init(session))
        .run(tauri::generate_context!())?;
    Ok(())
}
