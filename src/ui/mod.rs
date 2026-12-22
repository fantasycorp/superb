//! The native renderer for React screens and plugin editors: a tree of
//! boxes, text, images and scroll views built from the ops the
//! `@fantasycorp/superb` reconciler emits ([`tree`]), laid out with taffy
//! flexbox ([`layout`], parley for text), painted with vello behind a small
//! paint interface ([`paint`]), with pointer, wheel and keyboard input
//! routed to nodes ([`screen`]) and an accessibility tree ([`a11y`]).
//!
//! Features:
//!
//! - `ui-render`: the renderer alone, shown offscreen as a PNG
//!   ([`offscreen`]). No JavaScript engine and no window.
//! - `ui`: adds a baseview window, standalone or parented inside a host's
//!   window (the `window` module), and the Hermes JavaScript engine that
//!   runs the React bundle (the `hermes` module). With `vst3-export`,
//!   `au-export` or `clap-export` it adds the plugin editor
//!   (the `plugin` module) that `export_plugin!` opens. Hermes comes from
//!   `superb setup` (`cargo install superb-cli`).
//! - `ui-wasm`: the same renderer on an HTML canvas in a browser (the
//!   `wasm` module, `wasm32-unknown-unknown`).
//!
//! The tree, layout, paint and input path has no platform code and compiles
//! for `wasm32-unknown-unknown`.

pub mod a11y;
pub mod clipboard;
pub mod layout;
#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;
pub mod paint;
pub mod screen;
pub mod tree;

#[cfg(all(feature = "ui", feature = "bridge"))]
mod app;
#[cfg(feature = "ui")]
mod bundle;
#[cfg(feature = "ui")]
#[allow(unsafe_code)]
pub mod hermes;
#[cfg(all(
    feature = "ui",
    any(
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )
))]
#[allow(unsafe_code)]
pub mod plugin;
#[cfg(feature = "ui-wasm")]
pub mod wasm;
#[cfg(feature = "ui")]
#[allow(unsafe_code)]
pub mod window;

#[cfg(all(feature = "ui", feature = "bridge"))]
pub use app::{app, App, AppError, AppFailure};
#[cfg(feature = "ui")]
pub use bundle::{Bundle, Code};
pub use layout::{Laid, Text};
pub use paint::{Color, Painter, VelloPainter};
pub use screen::{HighRate, Mods, Screen, Target, UiEvent};
pub use tree::{Kind, Op, Style, Tree};

/// A small transport bar and track list as ops, close to the tree the React
/// demo commits: for the offscreen and window examples.
pub fn demo_ops() -> String {
    use serde_json::{json, Value};
    let mut ops: Vec<Value> = Vec::new();
    let mut id = 0;
    let mut node = |kind: &str, style: Value, text: Option<&str>, parent: u32| {
        id += 1;
        ops.push(json!({"op": "create", "id": id, "kind": kind, "style": style, "text": text}));
        ops.push(json!({"op": "append", "parent": parent, "child": id}));
        id
    };
    let root = node(
        "view",
        json!({"flex": 1, "padding": 16, "gap": 12, "backgroundColor": "#111318"}),
        None,
        0,
    );
    let bar = node(
        "view",
        json!({"flexDirection": "row", "gap": 8, "padding": 8, "alignItems": "center",
               "borderRadius": 6, "backgroundColor": "#1d2028"}),
        None,
        root,
    );
    for label in ["Play", "Stop", "Rec"] {
        let button = node(
            "view",
            json!({"paddingHorizontal": 12, "paddingVertical": 6, "borderRadius": 4,
                   "backgroundColor": "#2c3240"}),
            None,
            bar,
        );
        node("text", json!({}), Some(label), button);
    }
    node("text", json!({"color": "#9aa3b2"}), Some("120 BPM"), bar);
    for (name, colour) in [
        ("Drums", "#e07a5f"),
        ("Bass", "#3d85c6"),
        ("Keys", "#81b29a"),
    ] {
        let row = node(
            "view",
            json!({"flexDirection": "row", "gap": 12, "padding": 8, "alignItems": "center",
                   "borderRadius": 4, "backgroundColor": "#1a1d24"}),
            None,
            root,
        );
        node("text", json!({"width": 80}), Some(name), row);
        node(
            "view",
            json!({"height": 28, "width": 160, "borderRadius": 4, "backgroundColor": colour}),
            None,
            row,
        );
    }
    serde_json::to_string(&ops).unwrap_or_default()
}
