//! The node tree a React reconciler builds, one [`Op`] at a time. Node 0 is
//! the root container (the window); every other node is created, then
//! appended or inserted under a parent.
//!
//! Styles use React Native's names (`flexDirection`, `marginHorizontal`,
//! `borderRadius`, `backgroundColor`, ...), so a style object from
//! `@fantasycorp/superb` arrives as it was written.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What a node is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A box: background, border, corners, padding, children.
    #[default]
    View,
    /// A run of text (its own text, then its text children's).
    Text,
    /// A picture from a PNG file (`Props::source`).
    Image,
    /// A view whose children scroll with the wheel and are clipped to it.
    Scroll,
    /// A level meter for a track (`Props::track`), drawn from the
    /// high-rate frame without a React render: vertical when taller than
    /// wide, left and right side by side.
    Meter,
    /// The playhead: a line drawn from the high-rate frame without a React
    /// render, at `Props::px_per_beat` × (playhead − `Props::beat0`)
    /// from the node's left edge.
    Playhead,
    /// A vector shape from SVG path data (`Props::d`), fitted into the
    /// node's box from `Props::view_box`.
    Path,
}

/// A length: points, a percentage of the parent (`"50%"`) or `"auto"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Dim {
    /// Logical pixels.
    Points(f32),
    /// `"auto"` or `"N%"`.
    Text(String),
}

impl Dim {
    /// A percentage as 0..1, if it is one.
    pub fn percent(&self) -> Option<f32> {
        match self {
            Dim::Text(s) => s
                .strip_suffix('%')?
                .trim()
                .parse::<f32>()
                .ok()
                .map(|p| p / 100.0),
            Dim::Points(_) => None,
        }
    }

    /// Points, if it is a number.
    pub fn points(&self) -> Option<f32> {
        match self {
            Dim::Points(p) => Some(*p),
            Dim::Text(_) => None,
        }
    }
}

/// `flexDirection`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlexDirection {
    /// Left to right.
    Row,
    /// Top to bottom (the default).
    Column,
    /// Right to left.
    RowReverse,
    /// Bottom to top.
    ColumnReverse,
}

/// `alignItems`, `alignSelf` and `alignContent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    /// Start.
    FlexStart,
    /// Centre.
    Center,
    /// End.
    FlexEnd,
    /// Stretch.
    Stretch,
    /// Baseline.
    Baseline,
    /// Space between (alignContent).
    SpaceBetween,
    /// Space around (alignContent).
    SpaceAround,
    /// The parent's alignItems (alignSelf).
    Auto,
}

/// `justifyContent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Justify {
    /// Start.
    FlexStart,
    /// Centre.
    Center,
    /// End.
    FlexEnd,
    /// Space between.
    SpaceBetween,
    /// Space around.
    SpaceAround,
    /// Space evenly.
    SpaceEvenly,
}

/// `flexWrap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wrap {
    /// One line.
    Nowrap,
    /// More lines when needed.
    Wrap,
}

/// `position`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Position {
    /// In the flow (top/left nudge it).
    Relative,
    /// Out of the flow, placed by top/right/bottom/left in its parent.
    Absolute,
}

/// `display`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Display {
    /// Laid out with flexbox.
    Flex,
    /// Not laid out, drawn or hit.
    None,
}

/// `overflow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Overflow {
    /// Children may draw outside.
    Visible,
    /// Children are clipped to the box.
    Hidden,
    /// Clipped and scrollable (what a ScrollView sets).
    Scroll,
}

/// `textAlign`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextAlign {
    /// The start of the line.
    Auto,
    /// Left.
    Left,
    /// Centre.
    Center,
    /// Right.
    Right,
}

/// A font weight: a number (100..900), `"normal"` or `"bold"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Weight {
    /// 100..900.
    Number(f32),
    /// `"normal"`, `"bold"` or a number as text (`"600"`).
    Text(String),
}

impl Weight {
    /// As 100..900.
    pub fn value(&self) -> f32 {
        match self {
            Weight::Number(n) => *n,
            Weight::Text(s) if s == "bold" => 700.0,
            Weight::Text(s) => s.parse().unwrap_or(400.0),
        }
    }
}

/// A node's style with React Native's names (camelCase on the wire). Every
/// field is optional; unknown fields are ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[allow(missing_docs)]
pub struct Style {
    pub display: Option<Display>,
    pub flex_direction: Option<FlexDirection>,
    pub flex_wrap: Option<Wrap>,
    /// React Native's shorthand: grow by this, shrink 1, basis 0.
    pub flex: Option<f32>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub flex_basis: Option<Dim>,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub align_content: Option<Align>,
    pub justify_content: Option<Justify>,
    pub width: Option<Dim>,
    pub height: Option<Dim>,
    pub min_width: Option<Dim>,
    pub min_height: Option<Dim>,
    pub max_width: Option<Dim>,
    pub max_height: Option<Dim>,
    pub aspect_ratio: Option<f32>,
    pub margin: Option<Dim>,
    pub margin_horizontal: Option<Dim>,
    pub margin_vertical: Option<Dim>,
    pub margin_top: Option<Dim>,
    pub margin_right: Option<Dim>,
    pub margin_bottom: Option<Dim>,
    pub margin_left: Option<Dim>,
    pub padding: Option<Dim>,
    pub padding_horizontal: Option<Dim>,
    pub padding_vertical: Option<Dim>,
    pub padding_top: Option<Dim>,
    pub padding_right: Option<Dim>,
    pub padding_bottom: Option<Dim>,
    pub padding_left: Option<Dim>,
    pub gap: Option<f32>,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub position: Option<Position>,
    pub top: Option<Dim>,
    pub right: Option<Dim>,
    pub bottom: Option<Dim>,
    pub left: Option<Dim>,
    pub overflow: Option<Overflow>,
    pub border_width: Option<f32>,
    pub border_top_width: Option<f32>,
    pub border_right_width: Option<f32>,
    pub border_bottom_width: Option<f32>,
    pub border_left_width: Option<f32>,
    pub border_color: Option<String>,
    pub border_top_color: Option<String>,
    pub border_right_color: Option<String>,
    pub border_bottom_color: Option<String>,
    pub border_left_color: Option<String>,
    pub border_radius: Option<f32>,
    pub background_color: Option<String>,
    pub opacity: Option<f32>,
    pub color: Option<String>,
    pub font_size: Option<f32>,
    pub font_weight: Option<Weight>,
    pub font_family: Option<String>,
    /// `"italic"` or `"normal"`.
    pub font_style: Option<String>,
    /// Points.
    pub line_height: Option<f32>,
    pub letter_spacing: Option<f32>,
    pub text_align: Option<TextAlign>,
    /// One drop shadow under the box.
    pub box_shadow: Option<Shadow>,
    /// A linear gradient over the background colour.
    pub background_gradient: Option<Gradient>,
    /// Rotate, scale and move the box and its children about its centre.
    /// Drawing only: layout and hit testing use the untransformed box.
    pub transform: Option<Transform>,
}

/// A drop shadow: offset and blur in logical pixels, and a CSS colour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shadow {
    /// Rightward offset.
    pub x: f32,
    /// Downward offset.
    pub y: f32,
    /// Blur radius.
    pub blur: f32,
    /// How far the shadow grows past the box on every side before the
    /// blur (CSS's spread; Tailwind's `ring-*` is a spread with no blur).
    pub spread: f32,
    /// The shadow's colour.
    pub color: String,
}

/// A linear gradient: `angle` in degrees as in CSS (0 runs bottom to top,
/// 90 left to right), CSS colours spread evenly along it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gradient {
    /// The direction, degrees.
    pub angle: f32,
    /// The colours, first to last.
    pub stops: Vec<String>,
}

/// A 2D transform about the box's centre: scaled, then rotated (degrees,
/// clockwise), then moved (logical pixels).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Transform {
    /// Clockwise rotation, degrees.
    pub rotate: f32,
    /// Horizontal scale; 1 when absent.
    pub scale_x: Option<f32>,
    /// Vertical scale; 1 when absent.
    pub scale_y: Option<f32>,
    /// Rightward move.
    pub translate_x: f32,
    /// Downward move.
    pub translate_y: f32,
}

impl Transform {
    /// The affine map (kurbo's `[a, b, c, d, e, f]`) about `centre`.
    pub fn coefficients(&self, centre: (f32, f32)) -> [f64; 6] {
        let (cx, cy) = (f64::from(centre.0), f64::from(centre.1));
        let sx = f64::from(self.scale_x.unwrap_or(1.0));
        let sy = f64::from(self.scale_y.unwrap_or(1.0));
        let (sin, cos) = f64::from(self.rotate).to_radians().sin_cos();
        // T(centre + translate) * R * S * T(-centre)
        let (a, b, c, d) = (cos * sx, sin * sx, -sin * sy, cos * sy);
        let e = cx + f64::from(self.translate_x) - (a * cx + c * cy);
        let f = cy + f64::from(self.translate_y) - (b * cx + d * cy);
        [a, b, c, d, e, f]
    }
}

/// A side of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    /// The top.
    Top,
    /// The bottom.
    Bottom,
    /// The left.
    Left,
    /// The right.
    Right,
}

/// A node's properties other than style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Props {
    /// Tab reaches it, and pressing it takes keyboard focus.
    pub focusable: bool,
    /// The pointer passes through it to what is underneath
    /// (React Native's `pointerEvents="none"`).
    pub pointer_events_none: bool,
    /// An image's PNG file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A meter's track (its raw id in the bridge).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<u64>,
    /// Which of a plugin's own meters a meter shows, by its place in the
    /// plugin's list, instead of a track's level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meter: Option<u32>,
    /// The values at a plugin meter's two ends; 0 to 1 when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<[f32; 2]>,
    /// The edge a plugin meter fills from: the bottom when it is taller
    /// than wide, else the left, when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Edge>,
    /// Optional [low, mid, high] CSS colours for a meter's bands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meter_colors: Option<[String; 3]>,
    /// The beat at a playhead node's left edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beat0: Option<f64>,
    /// A playhead node's pixels a beat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub px_per_beat: Option<f32>,
    /// An image's filmstrip frame count: equal frames stacked vertically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<u32>,
    /// The filmstrip frame an image shows, from 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
    /// A path's SVG path data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub d: Option<String>,
    /// The box a path's coordinates are in: x, y, width, height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_box: Option<[f32; 4]>,
    /// A path's or a plugin meter's fill colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    /// A path's outline colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    /// A path's outline width, in view-box units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f32>,
    /// Caret character index inside a text node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<usize>,
    /// Selected character range [start, end] inside a text node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<[usize; 2]>,
    /// Active IME composition (preedit) string inserted at caret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preedit: Option<String>,
    /// Optional CSS colour for the text selection highlight.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_color: Option<String>,
    /// Optional CSS colour for the text caret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret_color: Option<String>,
    /// Accessibility role (button, textbox, slider, meter, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Accessible label for screen readers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessibility_label: Option<String>,
    /// Accessible string value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessibility_value: Option<String>,
    /// Accessible numeric minimum.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessibility_min: Option<f64>,
    /// Accessible numeric maximum.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessibility_max: Option<f64>,
    /// Accessible current numeric value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessibility_now: Option<f64>,
    /// Whether the control is disabled for accessibility.
    pub disabled: bool,
}

/// One change to the tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)]
pub enum Op {
    /// A new node, not yet attached.
    Create {
        /// Its id (not 0).
        id: u32,
        /// What it is.
        kind: Kind,
        /// Its style (boxed: a style is large and most ops are small).
        #[serde(default)]
        style: Box<Style>,
        /// A text node's text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// Its other properties.
        #[serde(default)]
        props: Box<Props>,
    },
    /// New text for a text node.
    Text {
        /// The node.
        id: u32,
        /// The text.
        text: String,
    },
    /// A new style.
    Style {
        /// The node.
        id: u32,
        /// The style.
        style: Box<Style>,
    },
    /// New properties.
    Props {
        /// The node.
        id: u32,
        /// The properties.
        props: Box<Props>,
    },
    /// `child` becomes `parent`'s last child.
    Append {
        /// The parent (0 for the root).
        parent: u32,
        /// The child.
        child: u32,
    },
    /// `child` goes in before `before`.
    Insert {
        /// The parent.
        parent: u32,
        /// The child.
        child: u32,
        /// The sibling it goes before.
        before: u32,
    },
    /// `child` leaves `parent` (and the tree, with its children).
    Remove {
        /// The parent.
        parent: u32,
        /// The child.
        child: u32,
    },
    /// Every node goes but the root: a new JavaScript bundle (a reload)
    /// draws from scratch.
    Reset,
}

/// One node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    /// What it is.
    pub kind: Kind,
    /// Its style.
    pub style: Style,
    /// Its other properties.
    pub props: Props,
    /// A text node's text.
    pub text: String,
    /// Its children, in order.
    pub children: Vec<u32>,
    /// Its parent (0 for the root and for nodes not attached).
    pub parent: u32,
}

/// The nodes by id; node 0 is the root.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    nodes: HashMap<u32, Node>,
}

impl Default for Tree {
    fn default() -> Self {
        let mut nodes = HashMap::new();
        nodes.insert(0, Node::default());
        Tree { nodes }
    }
}

impl Tree {
    /// A node.
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Every node with its id, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &Node)> {
        self.nodes.iter().map(|(id, n)| (*id, n))
    }

    /// How many nodes, the root included.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Only the root.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    /// `id` and its ancestors, innermost first, without the root.
    pub fn ancestry(&self, id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut at = id;
        while at != 0 {
            let Some(n) = self.nodes.get(&at) else { break };
            out.push(at);
            at = n.parent;
        }
        out
    }

    /// A text node's text followed by its text children's, in order.
    pub fn text_of(&self, id: u32) -> String {
        let mut s = String::new();
        self.collect_text(id, &mut s);
        s
    }

    fn collect_text(&self, id: u32, out: &mut String) {
        if let Some(n) = self.nodes.get(&id) {
            out.push_str(&n.text);
            for k in &n.children {
                self.collect_text(*k, out);
            }
        }
    }

    /// Applies a JSON array of ops.
    pub fn apply_json(&mut self, json: &str) -> Result<(), String> {
        let ops: Vec<Op> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        ops.into_iter().try_for_each(|op| self.apply(op))
    }

    /// Applies one op.
    pub fn apply(&mut self, op: Op) -> Result<(), String> {
        match op {
            Op::Create {
                id,
                kind,
                style,
                text,
                props,
            } => {
                if id == 0 {
                    return Err("node 0 is the root".into());
                }
                self.nodes.insert(
                    id,
                    Node {
                        kind,
                        style: *style,
                        props: *props,
                        text: text.unwrap_or_default(),
                        children: Vec::new(),
                        parent: 0,
                    },
                );
            }
            Op::Text { id, text } => self.get(id)?.text = text,
            Op::Style { id, style } => self.get(id)?.style = *style,
            Op::Props { id, props } => self.get(id)?.props = *props,
            Op::Append { parent, child } => {
                self.get(child)?;
                self.detach(child);
                self.get(parent)?.children.push(child);
                self.get(child)?.parent = parent;
            }
            Op::Insert {
                parent,
                child,
                before,
            } => {
                self.get(child)?;
                self.detach(child);
                let kids = &mut self.get(parent)?.children;
                let at = kids.iter().position(|k| *k == before).unwrap_or(kids.len());
                kids.insert(at, child);
                self.get(child)?.parent = parent;
            }
            Op::Remove { parent, child } => {
                self.get(parent)?.children.retain(|k| *k != child);
                self.drop_subtree(child);
            }
            Op::Reset => *self = Tree::default(),
        }
        Ok(())
    }

    fn get(&mut self, id: u32) -> Result<&mut Node, String> {
        self.nodes
            .get_mut(&id)
            .ok_or_else(|| format!("no node {id}"))
    }

    fn detach(&mut self, child: u32) {
        let parent = self.nodes.get(&child).map(|n| n.parent);
        if let Some(p) = parent.and_then(|p| self.nodes.get_mut(&p)) {
            p.children.retain(|k| *k != child);
        }
    }

    fn drop_subtree(&mut self, id: u32) {
        if let Some(n) = self.nodes.remove(&id) {
            for k in n.children {
                self.drop_subtree(k);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_build_reorder_and_remove() {
        let mut t = Tree::default();
        t.apply_json(
            r#"[
            {"op":"create","id":1,"kind":"view","style":{"padding":4}},
            {"op":"create","id":2,"kind":"text","text":"a"},
            {"op":"create","id":3,"kind":"text","text":"b"},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":1,"child":2},
            {"op":"insert","parent":1,"child":3,"before":2},
            {"op":"text","id":2,"text":"c"}
        ]"#,
        )
        .unwrap();
        assert_eq!(t.node(1).unwrap().children, [3, 2]);
        assert_eq!(t.node(2).unwrap().text, "c");
        assert_eq!(t.node(1).unwrap().style.padding, Some(Dim::Points(4.0)));
        assert_eq!(t.ancestry(2), [2, 1]);
        assert_eq!(t.text_of(1), "bc");
        t.apply(Op::Remove {
            parent: 0,
            child: 1,
        })
        .unwrap();
        assert!(t.is_empty());
        assert!(t
            .apply(Op::Text {
                id: 9,
                text: "x".into()
            })
            .is_err());
    }

    #[test]
    fn react_native_style_names_parse() {
        let s: Style = serde_json::from_str(
            r##"{"flexDirection":"row-reverse","width":"50%","marginHorizontal":"auto",
                "justifyContent":"space-evenly","position":"absolute","fontWeight":"bold",
                "backgroundColor":"#123456","unknownProp":1}"##,
        )
        .unwrap();
        assert_eq!(s.flex_direction, Some(FlexDirection::RowReverse));
        assert_eq!(s.width.as_ref().and_then(Dim::percent), Some(0.5));
        assert_eq!(s.margin_horizontal, Some(Dim::Text("auto".into())));
        assert_eq!(s.justify_content, Some(Justify::SpaceEvenly));
        assert_eq!(s.font_weight.as_ref().map(Weight::value), Some(700.0));
        assert_eq!(s.position, Some(Position::Absolute));
        assert_eq!(s.background_color.as_deref(), Some("#123456"));
    }
}
