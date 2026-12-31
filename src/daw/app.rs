//! A DAW of your own: a session in a native window, drawn by a React app
//! made with `@fantasycorp/superb`. What `ui::plugin::editor` is for a
//! plugin, [`app`] is for an application.
//!
//! ```ignore
//! let session = superb::daw::session::open("My Song.superb", 256)?;
//! let mut session = superb::daw::app(superb::app_js!())
//!     .title("My DAW")
//!     .size(1100, 720)
//!     .run(session)?;
//! superb::daw::session::save(&mut session)?;
//! ```
//!
//! [`App::run`] opens the window, runs the app in Hermes, and connects it to the
//! session through [`crate::daw::bridge`]: React gets the session's tracks,
//! clips, transport and devices, its controls send commands that change
//! the session (with undo), and the session's changes reach React as they
//! happen. Meters and the playhead are drawn by Rust from the audio
//! thread's own numbers every frame, without React. When the window
//! closes, or the person quits, the session comes back.
//!
//! In a debug build the app runs from its file on disk and runs again
//! whenever the file changes, so `bun run dev` rebuilding it reloads the
//! window; `SUPERB_APP_JS`, when set, names the file instead. `superb
//! bundle` packs the program as an app for people without Rust (macOS).

use crate::audio::SuperbError;
use crate::daw::bridge::{self, Bridge, Frame};
use crate::daw::session::Session;
use crate::ui::bundle::Source;
use crate::ui::hermes::Engine;
use crate::ui::window::{self, Content, Input, Reply, UiThread};
use crate::ui::{Bundle, HighRate, Screen, UiEvent};
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime};

/// The app built into the program as a [`Bundle`]: `ui/dist/app.js` (or the
/// file given, from the crate's folder), as `superb-editor build app.tsx
/// --out dist/app.js` in `ui/` writes it. A debug build also runs the file
/// itself while it exists and reloads it when it changes.
///
/// An application links the full Hermes, so the app is embedded as
/// JavaScript in every build: it starts in tens of milliseconds, once.
#[macro_export]
macro_rules! app_js {
    () => {
        $crate::app_js!("ui/dist/app.js")
    };
    ($path:literal) => {
        $crate::ui::Bundle {
            code: $crate::ui::Code::Source(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/",
                $path
            ))),
            file: if cfg!(debug_assertions) {
                Some(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path))
            } else {
                None
            },
        }
    };
}

/// A native window running `js` ([`app_js!`](crate::app_js), or the
/// JavaScript as a string): set what differs from the defaults, then
/// [`App::run`] it on a session.
///
/// ```ignore
/// let session = superb::daw::app(superb::app_js!())
///     .title("My DAW")
///     .size(1100, 720)
///     .run(session)?;
/// ```
pub fn app(js: impl Into<Bundle>) -> App {
    App {
        bundle: js.into(),
        title: "Superb".into(),
        size: (1100, 720),
    }
}

/// An application window to be, from [`app`]. Nothing opens until
/// [`App::run`].
#[derive(Clone, Debug)]
#[must_use = "an App does nothing until it is run on a session"]
pub struct App {
    bundle: Bundle,
    title: String,
    size: (u32, u32),
}

impl App {
    /// The window's title. `"Superb"` unless set.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// The size the window opens at, in logical pixels. 1100 by 720 unless
    /// set.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }

    /// Opens the window on `session`, runs until it closes, and returns the
    /// session. Call it on the main thread. When the app or the window
    /// cannot start, the error holds the session
    /// ([`AppError::into_session`]).
    ///
    /// Made of: [`bridge::attach`] → [`Engine`] running the app, handed
    /// [`Bridge::snapshot`] → [`window::standalone`], whose events, ticks
    /// and frames go to the app, with [`Bridge::apply`] for its commands,
    /// [`Bridge::events`] for the session's changes and [`Bridge::frame`]
    /// for meters and the playhead.
    pub fn run(self, session: Session) -> Result<Session, AppError> {
        let source = Source::pick(self.bundle, "SUPERB_APP_JS");
        let (runner, commits) = Runner::start(session, source)?;
        let mut screen = Screen::default();
        for c in &commits {
            if let Err(e) = screen.commit(c) {
                return Err(AppError::new(runner.session, AppFailure::Script(e)));
            }
        }
        // Shared with the window's handler, and taken back when the window
        // is gone, whether or not it opened.
        let runner = Rc::new(RefCell::new(Some(runner)));
        let mut shared = UiThread(Rc::clone(&runner));
        let handler: window::Handler =
            Box::new(
                move |input| match (shared.get().borrow_mut().as_mut(), input) {
                    (Some(runner), Input::Events(events)) => runner.events(events),
                    (Some(runner), Input::Tick) => runner.tick(100),
                    (Some(runner), Input::Frame) => runner.frame(),
                    (None, _) => Reply {
                        commits: Vec::new(),
                        animate: false,
                        high_rate: None,
                    },
                },
            );
        let content = Content {
            screen,
            handler: Some(handler),
        };
        let (width, height) = (f64::from(self.size.0), f64::from(self.size.1));
        let shown = window::standalone(&self.title, width, height, content, None);
        let session = runner
            .borrow_mut()
            .take()
            .expect("only this function takes the runner")
            .session;
        match shown {
            Ok(()) => Ok(session),
            Err(e) => Err(AppError::new(session, AppFailure::Window(e))),
        }
    }
}

/// Why an [`App`] did not run.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AppFailure {
    /// The app's JavaScript could not be read, threw while starting, or
    /// never rendered with `createRoot`: the reason.
    Script(String),
    /// The window could not open: the reason.
    Window(String),
}

/// An [`App`] that did not run, with the session it was given: nothing in
/// the session is lost.
///
/// ```ignore
/// let mut session = match superb::daw::app(superb::app_js!()).run(session) {
///     Ok(session) => session,
///     Err(e) => {
///         eprintln!("{e}");
///         e.into_session()
///     }
/// };
/// superb::daw::session::save(&mut session)?;
/// ```
pub struct AppError {
    failure: AppFailure,
    // Boxed to keep the error small; in a Mutex so the error is Sync, as
    // error-reporting crates ask, though a Session is not.
    session: Box<Mutex<Session>>,
}

impl AppError {
    fn new(session: Session, failure: AppFailure) -> Self {
        AppError {
            failure,
            session: Box::new(Mutex::new(session)),
        }
    }

    /// What went wrong.
    pub fn failure(&self) -> &AppFailure {
        &self.failure
    }

    /// The session the app was given.
    pub fn into_session(self) -> Session {
        self.session
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.failure {
            AppFailure::Script(why) => write!(f, "the app did not start: {why}"),
            AppFailure::Window(why) => write!(f, "the window did not open: {why}"),
        }
    }
}

impl fmt::Debug for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppError")
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

impl std::error::Error for AppError {}

/// Keeps the message and drops the session, for `?` where the session is
/// not needed again.
impl From<AppError> for SuperbError {
    fn from(e: AppError) -> Self {
        SuperbError::Message(e.to_string())
    }
}

/// The session, its bridge and the app's engine: what the window's
/// handler drives.
struct Runner {
    session: Session,
    link: Bridge,
    js: Engine,
    source: Source,
    stamp: Option<SystemTime>,
    last_frame: Instant,
}

impl Runner {
    /// Attaches the bridge and starts the app; returns its first commits.
    fn start(mut session: Session, source: Source) -> Result<(Self, Vec<String>), AppError> {
        let mut link = bridge::attach(&mut session);
        let js = match Self::load(&mut session, &mut link, &source) {
            Ok(js) => js,
            Err(e) => return Err(AppError::new(session, AppFailure::Script(e))),
        };
        let mut runner = Runner {
            stamp: source.stamp(),
            session,
            link,
            js,
            source,
            last_frame: Instant::now(),
        };
        let reply = runner.settle();
        Ok((runner, reply.commits))
    }

    /// A fresh engine running the app, handed the session as it is now.
    fn load(session: &mut Session, link: &mut Bridge, source: &Source) -> Result<Engine, String> {
        let mut js = Engine::new();
        source.run(&mut js, "app")?;
        let snapshot = link.snapshot(session).map_err(|e| e.to_string())?;
        let json = serde_json::to_string(&snapshot).map_err(|e| e.to_string())?;
        js.call("__superbSnapshot", &json).map_err(|e| {
            format!("{e} (the app is not connected: does it render with createRoot from @fantasycorp/superb?)")
        })?;
        js.call("__superbTick", "0")?;
        Ok(js)
    }

    /// When the app's file changed, runs it again from scratch on a reset
    /// screen. An app that fails to load leaves the old one running.
    fn reload(&mut self) -> Vec<String> {
        let stamp = self.source.stamp();
        if stamp.is_none() || stamp == self.stamp {
            return Vec::new();
        }
        self.stamp = stamp;
        match Self::load(&mut self.session, &mut self.link, &self.source) {
            Ok(js) => {
                self.js = js;
                let mut commits = vec![r#"[{"op":"reset"}]"#.to_string()];
                commits.extend(self.settle().commits);
                eprintln!("superb: app reloaded");
                commits
            }
            Err(e) => {
                eprintln!("superb: the new app failed to load, keeping the old one: {e}");
                Vec::new()
            }
        }
    }

    fn events(&mut self, events: &[UiEvent]) -> Reply {
        match serde_json::to_string(events) {
            Ok(json) => {
                if let Err(e) = self.js.call("__superbEvents", &json) {
                    eprintln!("superb app: events failed: {e}");
                }
            }
            Err(e) => eprintln!("superb app: events: {e}"),
        }
        self.settle()
    }

    /// Every 100 ms: reloads a changed file, runs timers, picks up the
    /// session's changes (the transport moving), and draws meters.
    fn tick(&mut self, ms: u32) -> Reply {
        let reloaded = self.reload();
        if let Err(e) = self.js.call("__superbTick", &ms.to_string()) {
            eprintln!("superb app: tick failed: {e}");
        }
        let mut reply = self.settle();
        if !reloaded.is_empty() {
            reply.commits.splice(0..0, reloaded);
        }
        self.attach_high_rate(&mut reply);
        reply
    }

    /// Runs the animation frame callbacks React asked for.
    fn frame(&mut self) -> Reply {
        let ms = self.last_frame.elapsed().as_millis().clamp(1, 100) as u32;
        self.last_frame = Instant::now();
        if let Err(e) = self.js.call("__superbAnimationFrame", &ms.to_string()) {
            eprintln!("superb app: frame failed: {e}");
        }
        let mut reply = self.settle();
        self.attach_high_rate(&mut reply);
        reply
    }

    /// The playhead and meters, read from the audio thread's numbers; keeps
    /// frames coming while the transport plays.
    fn attach_high_rate(&mut self, reply: &mut Reply) {
        let f = Frame::decode(self.link.frame(&self.session)).unwrap_or_default();
        reply.animate |= f.playing;
        reply.high_rate = Some(HighRate {
            playing: f.playing,
            beats: f.beats,
            meters: f.meters,
            values: Vec::new(),
        });
    }

    /// Takes what React drew and sent, applies its commands to the session,
    /// and hands React the session's changes, until both are quiet.
    fn settle(&mut self) -> Reply {
        let mut reply = Reply {
            commits: Vec::new(),
            animate: false,
            high_rate: None,
        };
        for _ in 0..8 {
            let out = self.js.take();
            for line in &out.logs {
                eprintln!("app: {line}");
            }
            reply.commits.extend(out.commits);
            reply.animate |= out.frame;
            for json in &out.sent {
                match bridge::decode(json.as_bytes()) {
                    Ok(command) => {
                        if let Err(e) = self.link.apply(&mut self.session, command) {
                            eprintln!("superb app: {command:?} failed: {e}");
                        }
                    }
                    Err(e) => eprintln!("superb app: an unknown command ({e}): {json}"),
                }
            }
            match self.link.events(&mut self.session) {
                Ok(Some(event)) => {
                    if let Ok(json) = String::from_utf8(bridge::encode(&event)) {
                        self.js.queue_for_js(json);
                    }
                    if let Err(e) = self.js.call("__superbTick", "0") {
                        eprintln!("superb app: tick failed: {e}");
                    }
                }
                Ok(None) if out.sent.is_empty() => break,
                Ok(None) => {}
                Err(e) => {
                    eprintln!("superb app: session events failed: {e}");
                    break;
                }
            }
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daw::primitives::session::{Instrument, TrackKind};
    use crate::daw::{session, track, transport};

    /// The React demo app (`bun run bundle:hermes` in packages/react), or
    /// `None` with a note when it has not been built.
    fn demo() -> Option<Source> {
        let path = std::env::var("SUPERB_REACT_BUNDLE")
            .unwrap_or_else(|_| "/tmp/superb-react/app.js".into());
        if std::path::Path::new(&path).is_file() {
            Some(Source::File(path.into()))
        } else {
            eprintln!("skipped: no bundle at {path} (cd packages/react && bun run bundle:hermes)");
            None
        }
    }

    #[test]
    fn the_app_draws_the_session_and_its_commands_change_it() {
        let Some(source) = demo() else { return };
        let mut set = session::new().unwrap();
        let bass = track::add(&mut set, "Bass", TrackKind::Midi).unwrap();
        track::instrument(&mut set, bass, Instrument::Subtractive).unwrap();
        let folder = set.folder.clone();

        let (mut runner, commits) = Runner::start(set, source).expect("the app starts");
        let mut screen = Screen::default();
        screen.resize(1100.0, 720.0, 1.0);
        for c in &commits {
            screen.commit(c).unwrap();
        }
        assert!(screen.tree.len() >= 20, "{} nodes", screen.tree.len());
        assert!(
            screen.tree.iter().any(|(_, n)| n.text == "Bass"),
            "the session's track is on screen"
        );

        // A command from the app changes the session; its change comes back.
        runner
            .js
            .eval(
                r#"__superbSend(JSON.stringify({ type: "play" }))"#,
                "play.js",
            )
            .unwrap();
        runner.settle();
        // No sound card here: run the audio thread's blocks by hand.
        session::steps::render_blocks(&mut runner.session, 2).unwrap();
        assert!(transport::state(&runner.session).is_rolling());
        let reply = runner.tick(100);
        assert!(!reply.commits.is_empty(), "React redrew the transport");
        assert!(reply.high_rate.is_some_and(|f| f.playing));
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn an_app_that_cannot_start_gives_the_session_back() {
        fn reportable<E: std::error::Error + Send + Sync + 'static>(_: &E) {}
        let mut set = session::new().unwrap();
        let folder = set.folder.clone();
        track::add(&mut set, "Unsaved", TrackKind::Midi).unwrap();

        let Err(e) = app("throw new Error('broken app')").title("Test").run(set) else {
            panic!("a broken app ran");
        };
        reportable(&e);
        assert!(matches!(e.failure(), AppFailure::Script(why) if why.contains("broken app")));
        assert!(e.to_string().starts_with("the app did not start: "));
        let set = e.into_session();
        assert_eq!(set.memory.tracks()[0].name, "Unsaved");

        // JavaScript that runs but never renders is a failure too.
        let e = app("1 + 1").run(set).expect_err("nothing rendered");
        assert!(e.to_string().contains("createRoot"), "{e}");
        assert_eq!(e.into_session().memory.track_count(), 1);
        std::fs::remove_dir_all(folder).ok();
    }
}
