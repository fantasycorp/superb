//! The React app in a real window: a Superb session behind superb::bridge
//! (playing through the default output), the bundle from packages/react in
//! Hermes, pointer, wheel and keyboard input routed through the screen's
//! hit test and focus to React's handlers, the commands React sends applied
//! to the session (a fader drag is one gesture, one undo step), and the
//! session's changes sent back. The window draws only when something
//! changed.
//!
//! cd packages/react && bun run bundle:hermes
//! cargo run -p superb-native-ui --features window,hermes \
//!   --example react_window -- [/tmp/superb-native-ui/app.js] [parented] [seconds]

#[path = "live/mod.rs"]
mod live;

use live::{Live, Out};
use std::time::{Duration, Instant};
use superb_native_ui::window::{self, Content, Input, Reply};
use superb_native_ui::Screen;

/// Hermes is not thread-safe, but baseview only asks its window builder to
/// be Send; the runtime is made and used on the main thread only.
struct MainThread(Live);
// SAFETY: never accessed from another thread (see above).
unsafe impl Send for MainThread {}

impl MainThread {
    fn get(&mut self) -> &mut Live {
        &mut self.0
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

    let (mut live, first) = Live::new(&bundle, true)?;
    live.verbose = true;
    let mut screen = Screen::default();
    for c in &first.commits {
        screen.commit(c)?;
    }
    eprintln!("react: {} nodes after the first commits", screen.tree.len());

    let mut live = MainThread(live);
    let mut last_frame = Instant::now();
    let reply = |o: Out| Reply {
        commits: o.commits,
        animate: o.animate,
        high_rate: o.high_rate,
    };
    let handler: window::Handler = Box::new(move |input| {
        let live = live.get();
        match input {
            Input::Events(events) => reply(live.events(events)),
            Input::Tick => reply(live.tick(100)),
            Input::Frame => {
                let ms = last_frame.elapsed().as_millis().min(100) as u32;
                last_frame = Instant::now();
                reply(live.frame(ms))
            }
        }
    });
    let content = Content {
        screen,
        handler: Some(handler),
    };
    if parented {
        window::parented("Superb host (React editor)", 1100.0, 720.0, content, close)
    } else {
        window::standalone("Superb React", 1100.0, 720.0, content, close)
    }
}
