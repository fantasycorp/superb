//! A Superb session in a [Tauri](https://tauri.app) app. Register the
//! plugin with the session, and a page built with `@fantasycorp/superb`
//! shows it and changes it with no other setup: its `createRoot` finds the
//! plugin, draws on a canvas with Superb's renderer (WebAssembly), and
//! keeps the session and the screen in step.
//!
//! ```ignore
//! let folder = superb::daw::session::Root::default().folder("My Show");   // ~/superb/My Show
//! let session = superb::daw::session::open(folder, 256)?;
//! tauri::Builder::default()
//!     .plugin(tauri_plugin_superb::init(session))
//!     .run(tauri::generate_context!())?;
//! ```
//!
//! and in the app's capabilities, `"permissions": ["superb:default"]`.
//!
//! The page's commands (a press, a fader drag) go to the session through
//! [`superb::daw::bridge`], with undo; it pulls what changed, and the meters
//! and the playhead, on every animation frame. The Rust side reaches the
//! session through [`SessionExt::superb`].

#![warn(missing_docs)]

use serde::Serialize;
use std::sync::{Mutex, MutexGuard};
use superb::daw::bridge::{self, Bridge, Command, Event, Snapshot};
use superb::daw::session::Session;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime, State};

/// The plugin, over `session`.
pub fn init<R: Runtime>(mut session: Session) -> TauriPlugin<R> {
    let link = bridge::attach(&mut session);
    let shared = Superb(Mutex::new(Linked { session, link }));
    Builder::new("superb")
        .invoke_handler(tauri::generate_handler![snapshot, command, pull])
        .setup(move |app, _api| {
            app.manage(shared);
            Ok(())
        })
        .build()
}

/// The session the app shows, and its bridge to the page.
pub struct Superb(Mutex<Linked>);

/// A session attached to its bridge.
struct Linked {
    session: Session,
    link: Bridge,
}

impl Superb {
    fn lock(&self) -> MutexGuard<'_, Linked> {
        // A panic while the session was held leaves it as it was: keep going.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` on the session (to save it, open devices, add a track…).
    /// What it changes reaches the page on its next pull.
    pub fn with<T>(&self, f: impl FnOnce(&mut Session) -> T) -> T {
        f(&mut self.lock().session)
    }
}

/// The session from anything that reaches the app: `app.superb()`.
pub trait SessionExt<R: Runtime> {
    /// The session the plugin was given.
    fn superb(&self) -> State<'_, Superb>;
}

impl<R: Runtime, T: Manager<R>> SessionExt<R> for T {
    fn superb(&self) -> State<'_, Superb> {
        self.state::<Superb>()
    }
}

/// What changed since the last pull, and the high-rate frame now (the
/// bridge's binary layout, which the page decodes).
#[derive(Serialize)]
struct Pulled {
    events: Vec<Event>,
    frame: Vec<u8>,
}

#[tauri::command]
fn snapshot(superb: State<'_, Superb>) -> Result<Snapshot, String> {
    let mut linked = superb.lock();
    let Linked { session, link } = &mut *linked;
    link.snapshot(session).map_err(|e| e.to_string())
}

#[tauri::command]
fn command(superb: State<'_, Superb>, command: Command) -> Result<(), String> {
    let mut linked = superb.lock();
    let Linked { session, link } = &mut *linked;
    link.apply(session, command).map_err(|e| e.to_string())
}

#[tauri::command]
fn pull(superb: State<'_, Superb>) -> Result<Pulled, String> {
    let mut linked = superb.lock();
    let Linked { session, link } = &mut *linked;
    let mut events = Vec::new();
    // One event carries all of a moment's changes; a few cover a burst.
    for _ in 0..8 {
        match link.events(session).map_err(|e| e.to_string())? {
            Some(event) => events.push(event),
            None => break,
        }
    }
    let frame = link.frame(session).to_vec();
    Ok(Pulled { events, frame })
}

#[cfg(test)]
mod tests {
    use super::*;
    use superb::daw::*;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    /// The page's three calls, as the IPC makes them: the snapshot, a
    /// command that changes the session, and a pull that brings the change
    /// back with a high-rate frame.
    #[test]
    fn the_page_reads_and_changes_the_session() {
        let mut session = session::new().unwrap();
        let folder = session.folder.clone();
        let bass = track::add(&mut session, "Bass", TrackKind::Midi).unwrap();
        let app = mock_builder()
            .plugin(init(session))
            .build(mock_context(noop_assets()))
            .unwrap();

        let shown = snapshot(app.state()).unwrap();
        assert_eq!(shown.tracks[0].name, "Bass");
        assert_eq!(
            pull(app.state()).unwrap().events.len(),
            0,
            "nothing changed yet"
        );

        let mute = Command::Mute {
            track: shown.tracks[0].id,
            on: true,
        };
        command(app.state(), mute).unwrap();
        let pulled = pull(app.state()).unwrap();
        assert!(!pulled.events.is_empty(), "the mute comes back");
        assert!(bridge::Frame::decode(&pulled.frame).is_some());
        let muted = app
            .superb()
            .with(|s| s.memory.track(bass).map(|t| t.state.mute).ok());
        assert_eq!(muted, Some(true));
        std::fs::remove_dir_all(folder).ok();
    }
}
