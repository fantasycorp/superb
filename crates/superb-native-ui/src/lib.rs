//! Spike of Superb's native renderer for React screens: a tree of boxes and
//! text built from the ops a React reconciler emits ([`tree`]), laid out
//! with taffy flexbox ([`layout`], parley for text), painted with vello
//! behind a small paint interface ([`paint`]) so another backend (skia)
//! could replace it, and shown offscreen as a PNG ([`offscreen`]) or in a
//! baseview window, standalone or parented inside a host's window like a
//! plugin editor ([`window`], feature `window`). Feature `hermes` embeds the
//! Hermes JS engine ([`hermes`]) to run the React bundle.
//!
//! The paint and layout path (`tree`, `layout`, `paint`) has no platform
//! code and compiles for `wasm32-unknown-unknown`.

pub mod layout;
#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;
pub mod paint;
pub mod tree;

#[cfg(feature = "hermes")]
pub mod hermes;
#[cfg(feature = "window")]
pub mod window;

pub use layout::{Laid, Text};
pub use paint::{Color, Painter, VelloPainter};
pub use tree::{Kind, Op, Style, Tree};

/// A screen: the tree, its text engine, and the scene it paints.
#[derive(Default)]
pub struct Screen {
    /// The nodes, as the ops built them.
    pub tree: Tree,
    /// Fonts and text layout.
    pub text: Text,
}

impl Screen {
    /// Applies a commit: a JSON array of [`Op`]s.
    pub fn commit(&mut self, json: &str) -> Result<(), String> {
        self.tree.apply_json(json)
    }

    /// Lays the tree out at `width` × `height` logical pixels and paints it
    /// into a vello scene at `scale` physical pixels per logical one.
    pub fn scene(&mut self, width: f32, height: f32, scale: f64) -> vello::Scene {
        let laid = layout::layout(&self.tree, &mut self.text, width, height, scale as f32);
        let mut painter = VelloPainter::new(scale);
        paint::paint(&self.tree, &laid, &mut painter);
        painter.scene
    }
}

/// A small transport bar and track list as ops, the same tree the React
/// demo commits: for the offscreen and window examples.
pub fn demo_ops() -> String {
    let mut ops = Vec::new();
    let mut id = 0;
    let mut node = |kind: Kind, style: Style, text: Option<&str>, parent: u32| {
        id += 1;
        ops.push(Op::Create {
            id,
            kind,
            style,
            text: text.map(str::to_owned),
        });
        ops.push(Op::Append { parent, child: id });
        id
    };
    let col = |gap: f32, pad: f32, bg: &str| Style {
        direction: Some(tree::Direction::Column),
        gap,
        padding: pad,
        background: Some(bg.into()),
        grow: 1.0,
        ..Style::default()
    };
    let root = node(Kind::View, col(10.0, 16.0, "#14161c"), None, 0);
    let bar = node(
        Kind::View,
        Style {
            direction: Some(tree::Direction::Row),
            gap: 8.0,
            padding: 8.0,
            radius: 8.0,
            background: Some("#232733".into()),
            align: Some(tree::Align::Center),
            ..Style::default()
        },
        None,
        root,
    );
    for (label, bg) in [("Play", "#3ddc84"), ("Stop", "#e0e3ea"), ("Rec", "#ff5c5c")] {
        let b = node(
            Kind::View,
            Style {
                padding: 8.0,
                radius: 6.0,
                background: Some(bg.into()),
                ..Style::default()
            },
            None,
            bar,
        );
        node(
            Kind::Text,
            Style {
                color: Some("#101216".into()),
                font_size: Some(14.0),
                ..Style::default()
            },
            Some(label),
            b,
        );
    }
    node(
        Kind::Text,
        Style {
            color: Some("#e0e3ea".into()),
            font_size: Some(14.0),
            ..Style::default()
        },
        Some("120.0 BPM   4/4   1.1.1"),
        bar,
    );
    for (name, colour) in [("Bass", "#5b8cff"), ("Keys", "#c77dff")] {
        let row = node(
            Kind::View,
            Style {
                direction: Some(tree::Direction::Row),
                height: Some(48.0),
                gap: 8.0,
                radius: 6.0,
                background: Some("#1c1f27".into()),
                align: Some(tree::Align::Center),
                padding: 8.0,
                ..Style::default()
            },
            None,
            root,
        );
        node(
            Kind::Text,
            Style {
                color: Some("#e0e3ea".into()),
                font_size: Some(15.0),
                width: Some(80.0),
                ..Style::default()
            },
            Some(name),
            row,
        );
        node(
            Kind::View,
            Style {
                height: Some(28.0),
                width: Some(160.0),
                radius: 4.0,
                background: Some(colour.into()),
                ..Style::default()
            },
            None,
            row,
        );
    }
    serde_json::to_string(&ops).unwrap_or_default()
}
