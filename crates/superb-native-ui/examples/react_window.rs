//! The React app in a real window: a Superb session behind superb::bridge
//! (playing through the default output), the bundle from packages/react in
//! Hermes, clicks hit-tested and sent to React's onPress, the commands React
//! sends applied to the session, and the session's changes sent back.
//!
//! cd packages/react && bun run bundle:hermes
//! HERMES_SRC=.. HERMES_BUILD=.. cargo run -p superb-native-ui --features window,hermes \
//!   --example react_window -- [/tmp/superb-native-ui/app.js] [parented] [seconds]

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use superb::bridge::{self, Bridge, Event};
use superb::prelude::*;
use superb_native_ui::hermes::Engine;
use superb_native_ui::window::{Content, PressHandler};
use superb_native_ui::{window, Screen};

/// Hermes is not thread-safe, but baseview only asks its window builder to
/// be Send; the runtime is made and used on the main thread only.
struct MainThreadEngine(Engine);
// SAFETY: never accessed from another thread (see above).
unsafe impl Send for MainThreadEngine {}

impl std::ops::Deref for MainThreadEngine {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        &self.0
    }
}
impl std::ops::DerefMut for MainThreadEngine {
    fn deref_mut(&mut self) -> &mut Engine {
        &mut self.0
    }
}

/// The session and its link, shared by the press handler.
struct Live {
    set: superb::session::Session,
    link: Bridge,
    js: MainThreadEngine,
    screen_commits: usize,
}

impl Live {
    /// Applies what React sent, then queues what changed for React.
    fn settle(&mut self, screen: &mut Screen) -> Vec<String> {
        let out = self.js.take();
        for line in &out.logs {
            eprintln!("js: {line}");
        }
        for json in &out.sent {
            match bridge::decode(json.as_bytes()) {
                Ok(c) => {
                    eprintln!("command from React: {c:?}");
                    if let Err(e) = self.link.apply(&mut self.set, c) {
                        eprintln!("command failed: {e}");
                    }
                }
                Err(e) => eprintln!("bad command {json}: {e}"),
            }
        }
        let mut commits = out.commits;
        match self.link.events(&mut self.set) {
            Ok(Some(event)) => {
                match &event {
                    Event::Snapshot { snapshot } => {
                        eprintln!("event: snapshot rev {}", snapshot.revision)
                    }
                    Event::Changed { revision, changes } => {
                        eprintln!("event: changed rev {revision}, {} change(s)", changes.len())
                    }
                }
                if let Ok(json) = String::from_utf8(bridge::encode(&event)) {
                    self.js.queue_for_js(json);
                }
                if let Err(e) = self.js.call("__superbTick", "0") {
                    eprintln!("tick failed: {e}");
                }
                let more = self.js.take();
                commits.extend(more.commits);
            }
            Ok(None) => {}
            Err(e) => eprintln!("events failed: {e}"),
        }
        self.screen_commits += commits.len();
        for c in &commits {
            if let Err(e) = screen.commit(c) {
                eprintln!("bad commit: {e}");
            }
        }
        commits
    }
}

fn main() -> std::result::Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bundle = args
        .iter()
        .find(|a| a.ends_with(".js"))
        .cloned()
        .unwrap_or_else(|| "/tmp/superb-native-ui/app.js".into());
    let parented = args.iter().any(|a| a == "parented");
    let close = args
        .iter()
        .find_map(|a| a.parse::<f64>().ok())
        .map(Duration::from_secs_f64);

    let e = |e: SuperbError| e.to_string();
    let mut set = session::new().map_err(e)?;
    let bass = track::add_instrument(&mut set, "Bass", Instrument::Subtractive).map_err(e)?;
    clip::write(&mut set, bass, "C2 . C2 Eb2 . G2 . Bb1").map_err(e)?;
    insert::add(&mut set, bass, Effect::Compressor).map_err(e)?;
    let keys = track::add_instrument(&mut set, "Keys", Instrument::Subtractive).map_err(e)?;
    clip::write(&mut set, keys, "C4+Eb4+G4 - - - Bb3+D4+F4 - - -").map_err(e)?;
    track::volume(&mut set, keys, -6.0).map_err(e)?;
    match devices::output(&mut set, None) {
        Ok(()) => eprintln!("output: default device"),
        Err(e) => eprintln!("no audio output ({e}); the transport still runs"),
    }
    transport::looping(&mut set, true).map_err(e)?;
    let mut link = bridge::attach(&mut set);

    let mut js = MainThreadEngine(Engine::new());
    js.eval(
        &std::fs::read_to_string(&bundle).map_err(|e| format!("{bundle}: {e}"))?,
        "app.js",
    )?;
    let snapshot = link.snapshot(&mut set).map_err(e)?;
    js.call(
        "__superbSnapshot",
        &serde_json::to_string(&snapshot).map_err(|e| e.to_string())?,
    )?;
    js.call("__superbTick", "0")?;
    let mut screen = Screen::default();
    let mut live = Live {
        set,
        link,
        js,
        screen_commits: 0,
    };
    live.settle(&mut screen);
    eprintln!("react: {} nodes after the first commits", screen.tree.len());
    let live = Arc::new(Mutex::new(live));

    let pressed = live.clone();
    let on_press: PressHandler = Box::new(move |_x, _y, hits| {
        let mut live = pressed.lock().expect("live");
        let ids = hits
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        if let Err(e) = live.js.call("__superbPress", &ids) {
            eprintln!("press failed: {e}");
        }
        if let Err(e) = live.js.call("__superbTick", "0") {
            eprintln!("tick failed: {e}");
        }
        // Apply commands and collect the commits React made.
        let mut scratch = Screen::default();
        let commits = live.settle(&mut scratch);
        eprintln!("press handled: {} commit(s) from React", commits.len());
        commits
    });
    let ticked = live.clone();
    let on_tick: superb_native_ui::window::TickHandler = Box::new(move || {
        let mut live = ticked.lock().expect("live");
        let mut scratch = Screen::default();
        live.settle(&mut scratch)
    });
    let content = Content {
        screen,
        on_press: Some(on_press),
        on_tick: Some(on_tick),
    };
    let result = if parented {
        window::parented("Superb host (React editor)", 600.0, 240.0, content, close)
    } else {
        window::standalone("Superb React", 600.0, 240.0, content, close)
    };
    let live = live.lock().expect("live");
    let _ = std::fs::remove_dir_all(&live.set.folder);
    result
}
