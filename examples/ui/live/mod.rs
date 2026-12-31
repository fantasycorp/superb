//! A Superb session behind superb::daw::bridge with the React bundle from
//! packages/react running in Hermes, driven by hand: shared by the
//! offscreen `react` example and the `ui_react_bundle` test.
//!
//! Input goes to React as events (`__superbEvents`); the bridge commands
//! React sends (`__superbSend`) are applied to the session; the session's
//! changes go back to React (`__superbTake` + `__superbTick`); what comes
//! out is the commits React made and whether it asked for an animation
//! frame.

#![allow(dead_code)]

use superb::daw::bridge::{self, Bridge, Command, Event, Frame, Gesture};
use superb::daw::*;
use superb::ui::hermes::Engine;
use superb::ui::{HighRate, Kind, Screen, UiEvent};

/// Commits for the screen, and whether React wants a frame soon.
pub struct Out {
    pub commits: Vec<String>,
    pub animate: bool,
    /// Meters and the playhead now (from ticks and frames).
    pub high_rate: Option<HighRate>,
}

pub struct Live {
    pub set: superb::daw::session::Session,
    pub link: Bridge,
    pub js: Engine,
    /// Every command React sent, in order.
    pub sent: Vec<Command>,
    /// Print logs and commands to stderr.
    pub verbose: bool,
}

impl Live {
    /// A session with Bass, Keys and Pad tracks, the bundle evaluated and
    /// sent the first snapshot. With `output`, plays through the default
    /// device.
    pub fn new(bundle: &str, output: bool) -> std::result::Result<(Live, Out), String> {
        let e = |e: SuperbError| e.to_string();
        let mut set = session::new().map_err(e)?;
        let bass = track::add(&mut set, "Bass", TrackKind::Midi).map_err(e)?;
        track::instrument(&mut set, bass, Instrument::Subtractive).map_err(e)?;
        clip::add(
            &mut set,
            bass,
            sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5).map_err(e)?,
            TimePosition::ZERO,
        )
        .map_err(e)?;
        insert::add(&mut set, bass, Effect::Compressor).map_err(e)?;
        let keys = track::add(&mut set, "Keys", TrackKind::Midi).map_err(e)?;
        track::instrument(&mut set, keys, Instrument::Subtractive).map_err(e)?;
        clip::add(
            &mut set,
            keys,
            sequence::notes("C4+Eb4+G4 - - - Bb3+D4+F4 - - -", 0.5).map_err(e)?,
            TimePosition::ZERO,
        )
        .map_err(e)?;
        track::volume(&mut set, keys, -6.0).map_err(e)?;
        let pad = track::add(&mut set, "Pad", TrackKind::Midi).map_err(e)?;
        track::instrument(&mut set, pad, Instrument::Subtractive).map_err(e)?;
        clip::add(
            &mut set,
            pad,
            sequence::notes("G4+Bb4 - - - - - - -", 0.5).map_err(e)?,
            TimePosition::ZERO,
        )
        .map_err(e)?;
        track::volume(&mut set, pad, -12.0).map_err(e)?;
        if output {
            match devices::output(&mut set, None) {
                Ok(()) => eprintln!("output: default device"),
                Err(e) => eprintln!("no audio output ({e}); the transport still runs"),
            }
        }
        transport::looping(&mut set, true).map_err(e)?;
        let mut link = bridge::attach(&mut set);
        let mut js = Engine::new();
        let src = std::fs::read_to_string(bundle).map_err(|e| format!("{bundle}: {e}"))?;
        js.eval(&src, "app.js")?;
        let snapshot = link.snapshot(&mut set).map_err(e)?;
        js.call(
            "__superbSnapshot",
            &serde_json::to_string(&snapshot).map_err(|e| e.to_string())?,
        )?;
        js.call("__superbTick", "0")?;
        let mut live = Live {
            set,
            link,
            js,
            sent: Vec::new(),
            verbose: false,
        };
        let out = live.settle();
        Ok((live, out))
    }

    /// Hands input events to React.
    pub fn events(&mut self, events: &[UiEvent]) -> Out {
        match serde_json::to_string(events) {
            Ok(json) => {
                if let Err(e) = self.js.call("__superbEvents", &json) {
                    eprintln!("events failed: {e}");
                }
            }
            Err(e) => eprintln!("events: {e}"),
        }
        self.settle()
    }

    /// Runs JS timers due after `ms` more milliseconds and picks up session
    /// changes (the transport moving).
    pub fn tick(&mut self, ms: u32) -> Out {
        if let Err(e) = self.js.call("__superbTick", &ms.to_string()) {
            eprintln!("tick failed: {e}");
        }
        let mut out = self.settle();
        out.high_rate = Some(self.high_rate());
        out.animate |= out.high_rate.as_ref().is_some_and(|f| f.playing);
        out
    }

    /// The bridge's high-rate frame: playhead and peaks since the last one.
    pub fn high_rate(&mut self) -> HighRate {
        let f = Frame::decode(self.link.frame(&self.set)).unwrap_or_default();
        HighRate {
            playing: f.playing,
            beats: f.beats,
            meters: f.meters,
            ..HighRate::default()
        }
    }

    /// Runs the animation frame callbacks React asked for.
    pub fn frame(&mut self, ms: u32) -> Out {
        if let Err(e) = self.js.call("__superbAnimationFrame", &ms.to_string()) {
            eprintln!("frame failed: {e}");
        }
        let mut out = self.settle();
        out.high_rate = Some(self.high_rate());
        out.animate |= out.high_rate.as_ref().is_some_and(|f| f.playing);
        out
    }

    /// Applies what React sent, sends back what changed, until quiet.
    fn settle(&mut self) -> Out {
        let mut out = Out {
            commits: Vec::new(),
            animate: false,
            high_rate: None,
        };
        for _ in 0..8 {
            let o = self.js.take();
            for line in &o.logs {
                eprintln!("js: {line}");
            }
            out.commits.extend(o.commits);
            out.animate |= o.frame;
            for json in &o.sent {
                match bridge::decode(json.as_bytes()) {
                    Ok(c) => {
                        let loud = !matches!(
                            c,
                            Command::Volume {
                                gesture: Gesture::Perform { .. },
                                ..
                            } | Command::Pan {
                                gesture: Gesture::Perform { .. },
                                ..
                            } | Command::Param {
                                gesture: Gesture::Perform { .. },
                                ..
                            }
                        );
                        if self.verbose && loud {
                            eprintln!("command from React: {c:?}");
                        }
                        if let Err(e) = self.link.apply(&mut self.set, c) {
                            eprintln!("command failed: {e}");
                        }
                        self.sent.push(c);
                    }
                    Err(e) => eprintln!("bad command {json}: {e}"),
                }
            }
            match self.link.events(&mut self.set) {
                Ok(Some(event)) => {
                    if self.verbose {
                        match &event {
                            Event::Snapshot { snapshot } => {
                                eprintln!("event: snapshot rev {}", snapshot.revision)
                            }
                            Event::Changed { revision, changes } => {
                                eprintln!("event: rev {revision}, {} change(s)", changes.len())
                            }
                        }
                    }
                    if let Ok(json) = String::from_utf8(bridge::encode(&event)) {
                        self.js.queue_for_js(json);
                    }
                    if let Err(e) = self.js.call("__superbTick", "0") {
                        eprintln!("tick failed: {e}");
                    }
                }
                Ok(None) if o.sent.is_empty() => break,
                Ok(None) => {}
                Err(e) => {
                    eprintln!("events failed: {e}");
                    break;
                }
            }
        }
        out
    }

    /// A track's volume as the session has it.
    pub fn volume(&mut self, name: &str) -> Option<f32> {
        let snap = self.link.snapshot(&mut self.set).ok()?;
        snap.tracks
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.volume_db)
    }
}

/// The text node whose text is `text`.
pub fn find_text(screen: &Screen, text: &str) -> Option<u32> {
    screen
        .tree
        .iter()
        .find(|(_, n)| n.kind == Kind::Text && n.text == text)
        .map(|(id, _)| id)
}

/// Presses and releases the left button at `(x, y)`, moving there first;
/// returns the events the screen produced.
pub fn click(screen: &mut Screen, x: f32, y: f32) -> Vec<UiEvent> {
    let mut events = screen.pointer_move(x, y);
    events.extend(screen.pointer_down(0));
    events.extend(screen.pointer_up(0));
    events
}

/// The centre of a node's box.
pub fn centre(screen: &mut Screen, id: u32) -> Option<(f32, f32)> {
    screen
        .laid()
        .get(id)
        .map(|b| (b.x + b.w / 2.0, b.y + b.h / 2.0))
}

/// Applies commits to the screen.
pub fn apply(screen: &mut Screen, out: &Out) -> std::result::Result<(), String> {
    for c in &out.commits {
        screen.commit(c)?;
    }
    Ok(())
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.set.folder);
    }
}
