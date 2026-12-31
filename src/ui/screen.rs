//! A [`Screen`]: the tree, its layout and paint, and the input state a
//! window feeds it (pointer, wheel, keyboard focus). It has no platform
//! code: a window turns its events into calls here, sends the
//! [`UiEvent`]s that come back to React, applies the commits React
//! answers with, and draws only when [`Screen::needs_redraw`] says so.
//!
//! Input rules:
//! - The pointer's *path* is the top-most node under it and its ancestors,
//!   innermost first. A node with `pointerEventsNone` (and what is inside
//!   it) is skipped, and so is anything outside its ancestors' clip.
//! - A button press captures the pointer for its path: moves and the
//!   release go to that path wherever the pointer is (a drag), and the
//!   release carries `hits`, the path under the pointer at that moment, so a
//!   press can tell whether it ended inside.
//! - Without a capture, moving only reports `pointerenter` and
//!   `pointerleave` for the nodes the pointer entered and left (hover); a
//!   plain move sends nothing, so an idle pointer costs nothing.
//! - The wheel scrolls the innermost scroll view under the pointer that can
//!   still move that way (natively, no round trip to JS); otherwise it is a
//!   `wheel` event for the path.
//! - Pressing a focusable node focuses it; pressing elsewhere blurs. Tab and
//!   Shift-Tab move focus through focusable nodes in paint order. Other keys
//!   go to the focused node's path as `keydown` / `keyup`.
//! - Only commits, a resize, scrolling and focus changes need a new frame,
//!   and the high-rate frame ([`Screen::high_rate`]) when a meter or the
//!   playhead on screen moves.

use crate::ui::layout::{self, Extra, Laid, Text};
use crate::ui::paint::{self, Paint, Painter, VelloPainter};
use crate::ui::tree::{Kind, Overflow, Tree};
use serde::Serialize;
use std::collections::HashMap;
use vello::peniko::ImageData;

/// A node an event goes to, with its box (logical pixels).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Target {
    /// The node.
    pub id: u32,
    /// Left.
    pub x: f32,
    /// Top.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// Modifier keys held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Mods {
    /// Shift.
    pub shift: bool,
    /// Control.
    pub ctrl: bool,
    /// Alt / Option.
    pub alt: bool,
    /// Meta / Command.
    pub meta: bool,
}

/// What happened, for React: `type` is one of `pointerdown`,
/// `pointermove`, `pointerup`, `pointerenter`, `pointerleave`, `wheel`,
/// `scroll`, `keydown`, `keyup`, `focus`, `blur`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UiEvent {
    /// The kind of event.
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// Where it goes, innermost first. Enter, leave, focus, blur and
    /// scroll list exactly the nodes concerned.
    pub path: Vec<Target>,
    /// Pointer x, logical pixels.
    pub x: f32,
    /// Pointer y, logical pixels.
    pub y: f32,
    /// The button (0 left, 1 middle, 2 right), for pointer events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<u8>,
    /// Wheel or scroll offset, x.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dx: Option<f32>,
    /// Wheel or scroll offset, y.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dy: Option<f32>,
    /// The key's value (`"a"`, `"Enter"`, `"Backspace"`), for key events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The physical key (`"KeyA"`), for key events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Held down and repeating.
    pub repeat: bool,
    /// Modifiers held.
    pub mods: Mods,
    /// On `pointerup`: the ids under the pointer at release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hits: Option<Vec<u32>>,
    /// Text payload for IME, paste, and setvalue events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Selection range for setselection events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<[usize; 2]>,
}

impl UiEvent {
    fn new(kind: &'static str, path: Vec<Target>, (x, y): (f32, f32)) -> UiEvent {
        UiEvent {
            kind,
            path,
            x,
            y,
            button: None,
            dx: None,
            dy: None,
            key: None,
            code: None,
            repeat: false,
            mods: Mods::default(),
            hits: None,
            text: None,
            selection: None,
        }
    }
}

/// The high-rate frame a window feeds the screen (from
/// `superb::daw::bridge::Frame`): the playhead and each track's peak since the
/// last frame. Meters and the playhead are drawn from it without React.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HighRate {
    /// The transport is running.
    pub playing: bool,
    /// The playhead, in beats.
    pub beats: f64,
    /// Each track's raw id with its left and right peak (linear).
    pub meters: Vec<(u64, f32, f32)>,
    /// A plugin's own meters, in its order.
    pub values: Vec<f32>,
}

/// How fast a meter falls, in dB a second.
pub const METER_FALL_DB: f32 = 24.0;

struct Capture {
    path: Vec<u32>,
    button: u8,
}

/// A screen: the tree, its text engine, layout and paint caches, and input
/// state.
pub struct Screen {
    /// The nodes, as the ops built them.
    pub tree: Tree,
    /// Fonts and text layout.
    pub text: Text,
    size: (f32, f32, f64),
    laid: Option<Laid>,
    dirty: bool,
    extra: Extra,
    images: HashMap<String, ImageData>,
    focus: Option<u32>,
    hover: Vec<u32>,
    cursor: (f32, f32),
    capture: Option<Capture>,
    mods: Mods,
    paints: u64,
    levels: HashMap<u64, (f32, f32)>,
    values: Vec<f32>,
    beats: f64,
    playing: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Screen {
            tree: Tree::default(),
            text: Text::default(),
            size: (0.0, 0.0, 1.0),
            laid: None,
            dirty: true,
            extra: Extra::default(),
            images: HashMap::new(),
            focus: None,
            hover: Vec::new(),
            cursor: (-1.0, -1.0),
            capture: None,
            mods: Mods::default(),
            paints: 0,
            levels: HashMap::new(),
            values: Vec::new(),
            beats: 0.0,
            playing: false,
        }
    }
}

impl Screen {
    /// Applies a commit: a JSON array of [`crate::ui::Op`]s. Always needs a new
    /// frame afterwards.
    pub fn commit(&mut self, json: &str) -> Result<(), String> {
        let r = self.tree.apply_json(json);
        self.invalidate();
        self.load_images();
        if self.focus.is_some_and(|f| self.tree.node(f).is_none()) {
            self.focus = None;
        }
        self.hover.retain(|h| self.tree.node(*h).is_some());
        r
    }

    /// The window's size in logical pixels and its scale factor (a scale
    /// that isn't finite counts as 1, and none is under 0.5). When the
    /// size changed, a `resize` event (no path; `x` and `y` are the new
    /// width and height) for the content, which picks breakpoint styles
    /// (`sm:`, `md:`) by it.
    pub fn resize(&mut self, width: f32, height: f32, scale: f64) -> Vec<UiEvent> {
        let scale = if scale.is_finite() {
            scale.max(0.5)
        } else {
            1.0
        };
        if self.size == (width, height, scale) {
            return Vec::new();
        }
        let grew = (self.size.0, self.size.1) != (width, height);
        self.size = (width, height, scale);
        self.invalidate();
        if grew {
            vec![UiEvent::new("resize", Vec::new(), (width, height))]
        } else {
            Vec::new()
        }
    }

    /// Current HiDPI scale factor.
    pub fn scale(&self) -> f64 {
        self.size.2
    }

    /// Current logical viewport size.
    pub fn logical_size(&self) -> (f32, f32) {
        (self.size.0, self.size.1)
    }

    /// Current physical surface size at the active scale factor.
    pub fn physical_size(&self) -> (u32, u32) {
        let (w, h, scale) = self.size;
        (
            (f64::from(w) * scale).round().max(1.0) as u32,
            (f64::from(h) * scale).round().max(1.0) as u32,
        )
    }

    fn invalidate(&mut self) {
        self.laid = None;
        self.dirty = true;
    }

    /// Whether something changed since the last [`Screen::paint`].
    pub fn needs_redraw(&self) -> bool {
        self.dirty
    }

    /// How many times the screen has been painted.
    pub fn paints(&self) -> u64 {
        self.paints
    }

    /// The node with keyboard focus.
    pub fn focus(&self) -> Option<u32> {
        self.focus
    }

    /// The current layout (computed if a commit or resize made it stale).
    pub fn laid(&mut self) -> &Laid {
        if self.laid.is_none() {
            let (w, h, _) = self.size;
            self.laid = Some(layout::layout_with(
                &self.tree,
                &mut self.text,
                w,
                h,
                &self.extra,
            ));
        }
        self.laid.as_ref().expect("laid out")
    }

    /// Paints the current state through any [`Painter`] and marks it drawn.
    pub fn paint_with(&mut self, painter: &mut impl Painter) {
        self.laid();
        let laid = self.laid.as_ref().expect("laid out");
        let extra = Paint {
            focus: self.focus,
            images: Some(&self.images),
            meters: Some(&self.levels),
            values: &self.values,
            beats: self.beats,
        };
        paint::paint_with(&self.tree, laid, &extra, painter);
        self.dirty = false;
        self.paints += 1;
    }

    /// Paints the current state into a vello scene and marks it drawn.
    pub fn paint(&mut self) -> vello::Scene {
        let mut painter = VelloPainter::new(self.size.2);
        self.paint_with(&mut painter);
        painter.scene
    }

    /// Lays the tree out at `width` × `height` logical pixels and paints it
    /// at `scale` physical pixels per logical one.
    pub fn scene(&mut self, width: f32, height: f32, scale: f64) -> vello::Scene {
        self.resize(width, height, scale);
        self.paint()
    }

    /// What the meters and playheads on screen show: each meter's two
    /// fractions and each playhead's x, to compare frames.
    fn shown(&mut self) -> Vec<f32> {
        self.laid();
        let laid = self.laid.as_ref().expect("laid out");
        let mut out = Vec::new();
        for b in &laid.boxes {
            let Some(n) = self.tree.node(b.id) else {
                continue;
            };
            match n.kind {
                Kind::Meter if n.props.meter.is_some() => {
                    let index = n.props.meter.unwrap_or(0) as usize;
                    let value = self.values.get(index).copied().unwrap_or(0.0);
                    let r = layout::Rect4 {
                        x: 0.0,
                        y: 0.0,
                        w: b.w,
                        h: b.h,
                    };
                    // One side is the bar's length, the other never moves.
                    let bar = paint::value_bar(&n.props, value, r);
                    out.push(bar.w + bar.h);
                }
                Kind::Meter => {
                    let (l, r) = n
                        .props
                        .track
                        .and_then(|t| self.levels.get(&t))
                        .copied()
                        .unwrap_or((0.0, 0.0));
                    out.push(paint::meter_fraction(l) * b.h.max(b.w));
                    out.push(paint::meter_fraction(r) * b.h.max(b.w));
                }
                Kind::Playhead => out.push(paint::playhead_x(&n.props, b.x, self.beats)),
                _ => {}
            }
        }
        out
    }

    /// Takes a high-rate frame, `dt` seconds after the last one: meters
    /// show the new peak or fall at [`METER_FALL_DB`] a second, whichever is
    /// higher, and the playhead moves. Needs a redraw only when a meter or
    /// playhead on screen moved by a quarter pixel or more. Returns whether
    /// they are still moving (playing, or a meter still falling), so the
    /// window keeps asking for frames.
    pub fn high_rate(&mut self, frame: &HighRate, dt: f32) -> bool {
        let before = self.shown();
        let fall = 10f32.powf(-METER_FALL_DB * dt.max(0.0) / 20.0);
        let mut next: HashMap<u64, (f32, f32)> = HashMap::new();
        for (track, l, r) in &frame.meters {
            let (ol, or) = self.levels.get(track).copied().unwrap_or((0.0, 0.0));
            let held = |new: f32, old: f32| {
                let v = new.max(old * fall);
                if v < 1e-4 {
                    0.0
                } else {
                    v
                }
            };
            next.insert(*track, (held(*l, ol), held(*r, or)));
        }
        self.levels = next;
        self.values.clone_from(&frame.values);
        self.beats = frame.beats;
        self.playing = frame.playing;
        let after = self.shown();
        let moved = before.len() != after.len()
            || before
                .iter()
                .zip(&after)
                .any(|(a, b)| (a - b).abs() >= 0.25);
        if moved {
            self.dirty = true;
        }
        let seen: Vec<u64> = self
            .tree
            .iter()
            .filter(|(_, n)| n.kind == Kind::Meter)
            .filter_map(|(_, n)| n.props.track)
            .collect();
        self.playing
            || self.values.iter().any(|v| *v != 0.0)
            || seen.iter().any(|t| {
                self.levels
                    .get(t)
                    .is_some_and(|(l, r)| *l > 0.0 || *r > 0.0)
            })
    }

    /// A track's meter level now (linear, left and right).
    pub fn level(&self, track: u64) -> (f32, f32) {
        self.levels.get(&track).copied().unwrap_or((0.0, 0.0))
    }

    /// The playhead from the last high-rate frame, in beats.
    pub fn beats(&self) -> f64 {
        self.beats
    }

    fn load_images(&mut self) {
        let wanted: Vec<String> = self
            .tree
            .iter()
            .filter(|(_, n)| n.kind == Kind::Image)
            .filter_map(|(_, n)| n.props.source.clone())
            .filter(|s| !self.images.contains_key(s))
            .collect();
        for src in wanted {
            match decode(&src) {
                Ok(img) => {
                    self.extra
                        .images
                        .insert(src.clone(), (img.width as f32, img.height as f32));
                    self.images.insert(src, img);
                }
                Err(e) => {
                    eprintln!("image {src}: {e}");
                    self.images.insert(src, empty_image());
                }
            }
        }
    }

    /// The top-most node under `(x, y)` and its ancestors, innermost first.
    pub fn hit(&mut self, x: f32, y: f32) -> Vec<u32> {
        self.laid();
        let laid = self.laid.as_ref().expect("laid out");
        let tree = &self.tree;
        let passes = |id: u32| {
            tree.ancestry(id)
                .iter()
                .any(|a| tree.node(*a).is_some_and(|n| n.props.pointer_events_none))
        };
        laid.boxes
            .iter()
            .rev()
            .filter(|b| b.id != 0)
            .find(|b| b.hit(x, y) && !passes(b.id))
            .map(|b| tree.ancestry(b.id))
            .unwrap_or_default()
    }

    fn targets(&mut self, ids: &[u32]) -> Vec<Target> {
        self.laid();
        let laid = self.laid.as_ref().expect("laid out");
        ids.iter()
            .map(|id| {
                laid.get(*id).map_or(
                    Target {
                        id: *id,
                        x: 0.0,
                        y: 0.0,
                        w: 0.0,
                        h: 0.0,
                    },
                    |b| Target {
                        id: *id,
                        x: b.x,
                        y: b.y,
                        w: b.w,
                        h: b.h,
                    },
                )
            })
            .collect()
    }

    fn event(&mut self, kind: &'static str, ids: &[u32]) -> UiEvent {
        let mut e = UiEvent::new(kind, self.targets(ids), self.cursor);
        e.mods = self.mods;
        e
    }

    /// The modifier keys now held (sent with every event).
    pub fn set_mods(&mut self, mods: Mods) {
        self.mods = mods;
    }

    fn hover_to(&mut self, path: Vec<u32>) -> Vec<UiEvent> {
        let left: Vec<u32> = self
            .hover
            .iter()
            .filter(|h| !path.contains(h))
            .copied()
            .collect();
        let entered: Vec<u32> = path
            .iter()
            .filter(|p| !self.hover.contains(p))
            .copied()
            .collect();
        self.hover = path;
        let mut out = Vec::new();
        if !left.is_empty() {
            out.push(self.event("pointerleave", &left));
        }
        if !entered.is_empty() {
            out.push(self.event("pointerenter", &entered));
        }
        out
    }

    /// The pointer moved to `(x, y)`.
    pub fn pointer_move(&mut self, x: f32, y: f32) -> Vec<UiEvent> {
        self.cursor = (x, y);
        if let Some(c) = &self.capture {
            let (path, button) = (c.path.clone(), c.button);
            let mut e = self.event("pointermove", &path);
            e.button = Some(button);
            return vec![e];
        }
        let path = self.hit(x, y);
        self.hover_to(path)
    }

    /// The pointer left the window.
    pub fn pointer_leave(&mut self) -> Vec<UiEvent> {
        self.cursor = (-1.0, -1.0);
        if self.capture.is_some() {
            return Vec::new();
        }
        self.hover_to(Vec::new())
    }

    /// A button went down where the pointer is.
    pub fn pointer_down(&mut self, button: u8) -> Vec<UiEvent> {
        let (x, y) = self.cursor;
        let path = self.hit(x, y);
        let mut out = Vec::new();
        if button == 0 {
            let focusable = path
                .iter()
                .copied()
                .find(|id| self.tree.node(*id).is_some_and(|n| n.props.focusable));
            out.extend(self.set_focus(focusable));
        }
        let mut e = self.event("pointerdown", &path);
        e.button = Some(button);
        out.push(e);
        self.capture = Some(Capture { path, button });
        out
    }

    /// A button came up: the release goes to the captured path.
    pub fn pointer_up(&mut self, button: u8) -> Vec<UiEvent> {
        let Some(c) = self.capture.take_if(|c| c.button == button) else {
            return Vec::new();
        };
        let (x, y) = self.cursor;
        let hits = self.hit(x, y);
        let mut e = self.event("pointerup", &c.path);
        e.button = Some(button);
        e.hits = Some(hits.clone());
        let mut out = vec![e];
        out.extend(self.hover_to(hits));
        out
    }

    /// The wheel turned by `(dx, dy)` logical pixels (positive `dy`: towards
    /// the top of the content, as macOS reports it).
    pub fn wheel(&mut self, dx: f32, dy: f32) -> Vec<UiEvent> {
        let (x, y) = self.cursor;
        let path = self.hit(x, y);
        for id in &path {
            let Some(n) = self.tree.node(*id) else {
                continue;
            };
            let scrolls = n.kind == Kind::Scroll || n.style.overflow == Some(Overflow::Scroll);
            if !scrolls {
                continue;
            }
            let Some(b) = self.laid().get(*id) else {
                continue;
            };
            let max = ((b.content.0 - b.w).max(0.0), (b.content.1 - b.h).max(0.0));
            let (ox, oy) = self.extra.scroll.get(id).copied().unwrap_or((0.0, 0.0));
            let next = ((ox - dx).clamp(0.0, max.0), (oy - dy).clamp(0.0, max.1));
            if next != (ox, oy) {
                self.extra.scroll.insert(*id, next);
                self.invalidate();
                let mut e = self.event("scroll", &[*id]);
                (e.dx, e.dy) = (Some(next.0), Some(next.1));
                return vec![e];
            }
        }
        let mut e = self.event("wheel", &path);
        (e.dx, e.dy) = (Some(dx), Some(dy));
        vec![e]
    }

    /// A scroll view's offset.
    pub fn scroll_of(&self, id: u32) -> (f32, f32) {
        self.extra.scroll.get(&id).copied().unwrap_or((0.0, 0.0))
    }

    /// Moves keyboard focus to `id` (or nowhere).
    pub fn set_focus(&mut self, id: Option<u32>) -> Vec<UiEvent> {
        if id == self.focus {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(old) = self.focus {
            out.push(self.event("blur", &[old]));
        }
        self.focus = id;
        if let Some(new) = id {
            out.push(self.event("focus", &[new]));
        }
        self.dirty = true;
        out
    }

    /// A key went down (`down`) or up. `key` is its value (`"a"`, `"Tab"`),
    /// `code` the physical key.
    pub fn key(&mut self, down: bool, key: &str, code: &str, repeat: bool) -> Vec<UiEvent> {
        if key == "Tab" {
            if !down {
                return Vec::new();
            }
            let order: Vec<u32> = {
                let tree = &self.tree;
                self.laid
                    .get_or_insert_with(|| {
                        layout::layout_with(
                            tree,
                            &mut self.text,
                            self.size.0,
                            self.size.1,
                            &self.extra,
                        )
                    })
                    .boxes
                    .iter()
                    .filter(|b| tree.node(b.id).is_some_and(|n| n.props.focusable))
                    .map(|b| b.id)
                    .collect()
            };
            if order.is_empty() {
                return Vec::new();
            }
            let at = self.focus.and_then(|f| order.iter().position(|o| *o == f));
            let next = match (at, self.mods.shift) {
                (None, false) => 0,
                (None, true) => order.len() - 1,
                (Some(i), false) => (i + 1) % order.len(),
                (Some(i), true) => (i + order.len() - 1) % order.len(),
            };
            return self.set_focus(Some(order[next]));
        }
        let path = self
            .focus
            .map(|f| self.tree.ancestry(f))
            .unwrap_or_default();
        let mut e = self.event(if down { "keydown" } else { "keyup" }, &path);
        e.key = Some(key.to_owned());
        e.code = Some(code.to_owned());
        e.repeat = repeat;
        vec![e]
    }

    /// Delivers an IME compositionstart event to the focused node.
    pub fn composition_start(&mut self) -> Vec<UiEvent> {
        let Some(f) = self.focus else {
            return Vec::new();
        };
        let path = self.tree.ancestry(f);
        vec![self.event("compositionstart", &path)]
    }

    /// Delivers an IME compositionupdate event to the focused node.
    pub fn composition_update(&mut self, text: &str) -> Vec<UiEvent> {
        let Some(f) = self.focus else {
            return Vec::new();
        };
        let path = self.tree.ancestry(f);
        let mut e = self.event("compositionupdate", &path);
        e.text = Some(text.to_string());
        vec![e]
    }

    /// Delivers an IME compositionend event to the focused node.
    pub fn composition_end(&mut self, text: &str) -> Vec<UiEvent> {
        let Some(f) = self.focus else {
            return Vec::new();
        };
        let path = self.tree.ancestry(f);
        let mut e = self.event("compositionend", &path);
        e.text = Some(text.to_string());
        vec![e]
    }

    /// Delivers a clipboard paste event to the focused node.
    pub fn paste(&mut self, text: &str) -> Vec<UiEvent> {
        let Some(f) = self.focus else {
            return Vec::new();
        };
        let path = self.tree.ancestry(f);
        let mut e = self.event("paste", &path);
        e.text = Some(text.to_string());
        vec![e]
    }

    /// Delivers an accessibility setvalue event to node id.
    pub fn set_value(&mut self, id: u32, text: &str) -> Vec<UiEvent> {
        let path = self.tree.ancestry(id);
        let mut e = self.event("setvalue", &path);
        e.text = Some(text.to_string());
        vec![e]
    }

    /// Projects the current laid-out tree into an accesskit::TreeUpdate.
    pub fn a11y_tree(&mut self, window_title: &str) -> accesskit::TreeUpdate {
        self.laid();
        let laid = self.laid.as_ref().expect("laid out");
        crate::ui::a11y::tree_update(&self.tree, laid, self.focus, window_title)
    }

    /// Handles an incoming accesskit::ActionRequest.
    pub fn a11y_action(&mut self, req: &accesskit::ActionRequest) -> Vec<UiEvent> {
        crate::ui::a11y::handle_action(self, req)
    }
}

fn empty_image() -> ImageData {
    ImageData {
        data: Vec::<u8>::new().into(),
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width: 0,
        height: 0,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn decode(path: &str) -> Result<ImageData, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => px
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    Ok(ImageData {
        data: rgba.into(),
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width: info.width,
        height: info.height,
    })
}

#[cfg(target_arch = "wasm32")]
fn decode(_path: &str) -> Result<ImageData, String> {
    Err("images are not loaded on wasm32 yet".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_size_is_told_to_the_content_once() {
        let mut s = Screen::default();
        let told = s.resize(400.0, 300.0, 2.0);
        assert_eq!(told.len(), 1);
        assert_eq!(
            (told[0].kind, told[0].x, told[0].y),
            ("resize", 400.0, 300.0)
        );
        assert!(told[0].path.is_empty());
        assert!(s.resize(400.0, 300.0, 2.0).is_empty(), "the same size");
        assert!(
            s.resize(400.0, 300.0, 1.0).is_empty(),
            "only the scale changed"
        );
        assert_eq!(s.resize(640.0, 300.0, 1.0).len(), 1);
    }

    /// A row with a button (focusable, with a label), a fader track with a
    /// thumb inside, an overlay that lets the pointer through, a text input
    /// and a scroll view with 10 rows.
    fn screen() -> Screen {
        let mut s = Screen::default();
        s.resize(400.0, 300.0, 1.0);
        s.commit(
            r#"[
            {"op":"create","id":1,"kind":"view","style":{"flexDirection":"row","gap":10,"padding":10}},
            {"op":"create","id":2,"kind":"view","style":{"width":60,"height":30},"props":{"focusable":true}},
            {"op":"create","id":3,"kind":"text","text":"Play"},
            {"op":"create","id":4,"kind":"view","style":{"width":200,"height":30}},
            {"op":"create","id":5,"kind":"view","style":{"width":10,"height":30}},
            {"op":"create","id":6,"kind":"view","style":{"position":"absolute","left":0,"top":0,"width":400,"height":50},"props":{"pointerEventsNone":true}},
            {"op":"create","id":7,"kind":"view","style":{"width":60,"height":30},"props":{"focusable":true}},
            {"op":"create","id":8,"kind":"scroll","style":{"height":100}},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":1,"child":2},
            {"op":"append","parent":2,"child":3},
            {"op":"append","parent":1,"child":4},
            {"op":"append","parent":4,"child":5},
            {"op":"append","parent":1,"child":7},
            {"op":"append","parent":0,"child":6},
            {"op":"append","parent":0,"child":8}
        ]"#,
        )
        .unwrap();
        let rows: Vec<String> = (0..10)
            .map(|i| {
                let id = 100 + i;
                format!(
                    r#"{{"op":"create","id":{id},"kind":"view","style":{{"height":40}}}},{{"op":"append","parent":8,"child":{id}}}"#
                )
            })
            .collect();
        s.commit(&format!("[{}]", rows.join(","))).unwrap();
        s.paint();
        s
    }

    #[test]
    fn hit_test_finds_the_top_most_node_and_its_ancestors() {
        let mut s = screen();
        // The label inside the button: the overlay (id 6, pointer events
        // off) is on top but lets the pointer through.
        assert_eq!(s.hit(15.0, 15.0), [3, 2, 1]);
        // Inside the fader track, on the thumb.
        assert_eq!(s.hit(85.0, 20.0), [5, 4, 1]);
        // Inside the track, past the thumb.
        assert_eq!(s.hit(150.0, 20.0), [4, 1]);
        // The gap between the button and the track: only the row.
        assert_eq!(s.hit(75.0, 20.0), [1]);
        // A scroll view row, then the same row after scrolling 40 px.
        let top = s.laid().get(8).unwrap().y;
        assert_eq!(s.hit(20.0, top + 5.0), [100, 8]);
        s.pointer_move(20.0, top + 5.0);
        s.wheel(0.0, -40.0);
        assert_eq!(s.hit(20.0, top + 5.0), [101, 8]);
        // Below the scroll view's box: rows scrolled out are clipped away.
        assert_eq!(s.hit(20.0, top + 120.0), Vec::<u32>::new());
    }

    #[test]
    fn a_drag_is_captured_until_release() {
        let mut s = screen();
        let kinds = |es: &[UiEvent]| es.iter().map(|e| e.kind).collect::<Vec<_>>();
        let enter = s.pointer_move(85.0, 20.0);
        assert_eq!(kinds(&enter), ["pointerenter"]);
        let down = s.pointer_down(0);
        assert_eq!(kinds(&down), ["pointerdown"]);
        assert_eq!(
            down[0].path.iter().map(|t| t.id).collect::<Vec<_>>(),
            [5, 4, 1]
        );
        assert_eq!(
            down[0].path[1].x, 80.0,
            "the track's box comes with the event"
        );
        // Far outside the track and the window's content: still the drag.
        let moved = s.pointer_move(390.0, 280.0);
        assert_eq!(kinds(&moved), ["pointermove"]);
        assert_eq!(moved[0].path[0].id, 5);
        assert_eq!((moved[0].x, moved[0].y), (390.0, 280.0));
        let up = s.pointer_up(0);
        assert_eq!(kinds(&up), ["pointerup", "pointerleave"]);
        assert_eq!(up[0].path[0].id, 5);
        assert_eq!(up[0].hits.as_deref(), Some(&[][..]), "released outside");
        // After the release, moves are hover again.
        assert!(s.pointer_move(391.0, 280.0).is_empty());
    }

    #[test]
    fn tab_moves_focus_and_keys_go_to_the_focused_path() {
        let mut s = screen();
        let first = s.key(true, "Tab", "Tab", false);
        assert_eq!(first[0].kind, "focus");
        assert_eq!(s.focus(), Some(2));
        let second = s.key(true, "Tab", "Tab", false);
        assert_eq!(
            second
                .iter()
                .map(|e| (e.kind, e.path[0].id))
                .collect::<Vec<_>>(),
            [("blur", 2), ("focus", 7)]
        );
        s.set_mods(Mods {
            shift: true,
            ..Mods::default()
        });
        s.key(true, "Tab", "Tab", false);
        assert_eq!(s.focus(), Some(2), "shift-tab goes back");
        s.set_mods(Mods::default());
        let k = s.key(true, "Enter", "Enter", false);
        assert_eq!(k[0].kind, "keydown");
        assert_eq!(k[0].path.iter().map(|t| t.id).collect::<Vec<_>>(), [2, 1]);
        // Pressing a non-focusable node blurs.
        s.pointer_move(150.0, 20.0);
        let down = s.pointer_down(0);
        assert_eq!(down[0].kind, "blur");
        assert_eq!(s.focus(), None);
    }

    #[test]
    fn meters_and_the_playhead_redraw_only_when_they_move() {
        let mut s = Screen::default();
        s.resize(400.0, 200.0, 1.0);
        s.commit(
            r#"[
            {"op":"create","id":1,"kind":"meter","style":{"width":8,"height":100},"props":{"track":7}},
            {"op":"create","id":2,"kind":"playhead","style":{"width":300,"height":50},"props":{"beat0":0,"pxPerBeat":20}},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":0,"child":2}
        ]"#,
        )
        .unwrap();
        s.paint();
        let frame = |playing, beats, peak| HighRate {
            playing,
            beats,
            meters: vec![(7, peak, peak), (8, 1.0, 1.0)],
            values: Vec::new(),
        };
        // Silence while stopped: nothing moves, nothing to draw.
        assert!(!s.high_rate(&frame(false, 0.0, 0.0), 0.016));
        assert!(!s.needs_redraw());
        // A peak: the meter jumps, the screen needs a frame.
        assert!(s.high_rate(&frame(false, 0.0, 0.5), 0.016));
        assert!(s.needs_redraw());
        assert_eq!(s.level(7), (0.5, 0.5));
        s.paint();
        // Then it falls at 24 dB a second rather than dropping at once.
        assert!(s.high_rate(&frame(false, 0.0, 0.0), 0.5));
        let db = 20.0 * s.level(7).0.log10();
        assert!((db - (-6.02 - 12.0)).abs() < 0.01, "{db}");
        assert!(s.needs_redraw());
        s.paint();
        // A track with no meter on screen (8) changes nothing drawn, and a
        // playhead move under a quarter pixel neither.
        let mut f = frame(true, 0.01, 0.0);
        f.meters.retain(|m| m.0 == 8);
        s.levels.clear();
        s.paint();
        assert!(s.high_rate(&f, 0.0), "playing keeps frames coming");
        assert!(!s.needs_redraw(), "0.2 px of playhead and an unseen meter");
        f.beats = 1.0;
        s.high_rate(&f, 0.0);
        assert!(s.needs_redraw(), "the playhead moved 20 px");
        assert_eq!(
            crate::ui::paint::playhead_x(&s.tree.node(2).unwrap().props, 0.0, 1.0),
            20.0
        );
        // Stopped and silent again: the window may stop asking for frames.
        s.paint();
        assert!(!s.high_rate(&HighRate::default(), 1.0));
    }

    #[test]
    fn a_plugin_meter_redraws_when_it_moves() {
        let mut s = Screen::default();
        s.resize(400.0, 200.0, 1.0);
        s.commit(
            r#"[
            {"op":"create","id":1,"kind":"meter","style":{"width":8,"height":100},"props":{"meter":0,"range":[0,20],"from":"top"}},
            {"op":"append","parent":0,"child":1}
        ]"#,
        )
        .unwrap();
        s.paint();
        let frame = |value| HighRate {
            values: vec![value],
            ..HighRate::default()
        };
        assert!(s.high_rate(&frame(6.0), 0.016), "keeps frames coming");
        assert!(s.needs_redraw());
        s.paint();
        assert!(s.high_rate(&frame(6.01), 0.016));
        assert!(!s.needs_redraw(), "a twentieth of a pixel");
        assert!(!s.high_rate(&frame(0.0), 0.016), "back at rest");
        assert!(s.needs_redraw());
    }

    #[test]
    fn only_changes_need_a_redraw() {
        let mut s = screen();
        assert!(!s.needs_redraw(), "just painted");
        // Hover, a press, a drag and a release change nothing on screen by
        // themselves: React decides, with a commit, whether they do.
        s.pointer_move(85.0, 20.0);
        s.pointer_down(0);
        s.pointer_move(200.0, 25.0);
        s.pointer_up(0);
        s.key(true, "a", "KeyA", false);
        assert!(!s.needs_redraw());
        // The wheel over something that cannot scroll: nothing.
        s.pointer_move(150.0, 20.0);
        s.wheel(0.0, -10.0);
        assert!(!s.needs_redraw());
        // A commit does.
        s.commit(r#"[{"op":"text","id":3,"text":"Pause"}]"#)
            .unwrap();
        assert!(s.needs_redraw());
        s.paint();
        // Scrolling does, until the end is reached.
        let top = s.laid().get(8).unwrap().y;
        s.pointer_move(20.0, top + 5.0);
        s.wheel(0.0, -1000.0);
        assert!(s.needs_redraw());
        assert_eq!(s.scroll_of(8), (0.0, 300.0), "10 rows of 40 in 100");
        s.paint();
        s.wheel(0.0, -10.0);
        assert!(!s.needs_redraw(), "already at the end");
        // Focus does (the ring), and resizing does.
        s.key(true, "Tab", "Tab", false);
        assert!(s.needs_redraw());
        s.paint();
        s.resize(400.0, 300.0, 1.0);
        assert!(!s.needs_redraw(), "same size");
        s.resize(500.0, 300.0, 1.0);
        assert!(s.needs_redraw());
        let n = s.paints();
        s.paint();
        assert_eq!(s.paints(), n + 1);
    }

    #[test]
    fn hidpi_scale_change_invalidates_and_updates_physical_size() {
        let mut s = Screen::default();
        s.resize(640.0, 360.0, 1.0);
        assert_eq!(s.physical_size(), (640, 360));
        let _ = s.paint();
        assert!(!s.needs_redraw());
        s.resize(640.0, 360.0, 2.0);
        assert!(s.needs_redraw());
        assert_eq!(s.scale(), 2.0);
        assert_eq!(s.physical_size(), (1280, 720));
        let _ = s.paint();
        s.resize(640.0, 360.0, 1.5);
        assert!(s.needs_redraw());
        assert_eq!(s.physical_size(), (960, 540));
    }

    #[test]
    fn ime_composition_and_paste_route_to_focused_node() {
        let mut s = Screen::default();
        s.resize(300.0, 100.0, 1.0);
        let ops = serde_json::json!([{"op": "create", "id": 1, "kind": "view", "style": {"width": 200, "height": 30}, "props": {"focusable": true}}, {"op": "append", "parent": 0, "child": 1}]);
        s.commit(&ops.to_string()).unwrap();
        assert!(s.composition_update("a").is_empty());
        s.set_focus(Some(1));
        assert_eq!(s.composition_start()[0].kind, "compositionstart");
        assert_eq!(s.composition_update("ab")[0].text.as_deref(), Some("ab"));
        assert_eq!(s.composition_end("AB")[0].text.as_deref(), Some("AB"));
        assert_eq!(s.paste("clip")[0].text.as_deref(), Some("clip"));
    }
}
