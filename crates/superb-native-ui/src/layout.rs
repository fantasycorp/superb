//! Flexbox layout with taffy; text measured and broken into lines by parley.

use crate::tree::{Align, Direction, Justify, Kind, Tree};
use parley::{FontContext, Layout, LayoutContext, StyleProperty};
use taffy::prelude::*;

/// Default text size, logical pixels.
pub const FONT_SIZE: f32 = 14.0;

/// Fonts and text-layout scratch, kept across frames.
pub struct Text {
    fonts: FontContext,
    layouts: LayoutContext<()>,
}

impl Default for Text {
    fn default() -> Self {
        Text {
            fonts: FontContext::new(),
            layouts: LayoutContext::new(),
        }
    }
}

impl Text {
    /// `text` at `size`, broken at `max_width` (logical pixels).
    pub fn shape(&mut self, text: &str, size: f32, max_width: Option<f32>) -> Layout<()> {
        let mut b = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, true);
        b.push_default(StyleProperty::FontSize(size));
        let mut l: Layout<()> = b.build(text);
        l.break_all_lines(max_width);
        l
    }
}

/// One node placed: its absolute box, and a text node's lines.
pub struct Placed {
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
    /// A text node's shaped lines.
    pub text: Option<Layout<()>>,
}

/// Every node placed, parents before children (paint order).
#[derive(Default)]
pub struct Laid {
    /// The nodes.
    pub boxes: Vec<Placed>,
}

fn style_of(tree: &Tree, id: u32, root: Option<(f32, f32)>) -> Style {
    let node = tree.node(id).expect("node exists");
    let s = &node.style;
    let len = |v: Option<f32>| v.map_or(Dimension::auto(), Dimension::length);
    let (w, h) = root.map_or((len(s.width), len(s.height)), |(w, h)| {
        (Dimension::length(w), Dimension::length(h))
    });
    Style {
        display: Display::Flex,
        flex_direction: match s.direction {
            Some(Direction::Row) => FlexDirection::Row,
            _ => FlexDirection::Column,
        },
        size: Size {
            width: w,
            height: h,
        },
        padding: Rect::length(s.padding),
        gap: Size::length(s.gap),
        flex_grow: s.grow,
        flex_shrink: if node.kind == Kind::Text { 0.0 } else { 1.0 },
        align_items: s
            .align
            .map(|a| match a {
                Align::Start => AlignItems::FLEX_START,
                Align::Center => AlignItems::CENTER,
                Align::End => AlignItems::FLEX_END,
                Align::Stretch => AlignItems::STRETCH,
            })
            .unwrap_or(AlignItems::NORMAL),
        justify_content: s
            .justify
            .map(|j| match j {
                Justify::Start => JustifyContent::FLEX_START,
                Justify::Center => JustifyContent::CENTER,
                Justify::End => JustifyContent::FLEX_END,
                Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
            })
            .unwrap_or(JustifyContent::NORMAL),
        ..Style::default()
    }
}

type Measure = Option<(String, f32)>;

fn build(
    tree: &Tree,
    id: u32,
    taffy: &mut TaffyTree<Measure>,
    ids: &mut Vec<(NodeId, u32)>,
    root: Option<(f32, f32)>,
) -> NodeId {
    let node = tree.node(id).expect("node exists");
    let style = style_of(tree, id, root);
    let n = if node.kind == Kind::Text {
        let size = node.style.font_size.unwrap_or(FONT_SIZE);
        taffy
            .new_leaf_with_context(style, Some((node.text.clone(), size)))
            .expect("leaf")
    } else {
        let kids: Vec<NodeId> = node
            .children
            .iter()
            .filter(|k| tree.node(**k).is_some())
            .map(|k| build(tree, *k, taffy, ids, None))
            .collect();
        taffy.new_with_children(style, &kids).expect("node")
    };
    ids.push((n, id));
    n
}

/// Lays `tree` out in a `width` × `height` window (logical pixels).
pub fn layout(tree: &Tree, text: &mut Text, width: f32, height: f32, _scale: f32) -> Laid {
    let mut taffy: TaffyTree<Measure> = TaffyTree::new();
    let mut ids = Vec::new();
    let root = build(tree, 0, &mut taffy, &mut ids, Some((width, height)));
    let available = Size {
        width: AvailableSpace::Definite(width),
        height: AvailableSpace::Definite(height),
    };
    let _ = taffy.compute_layout_with_measure(root, available, |input, _, ctx, _| {
        let (known, avail) = (input.known_dimensions, input.available_space);
        let size = match ctx {
            Some(Some((s, size))) => {
                let max = known.width.or(match avail.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let l = text.shape(s, *size, max);
                Size {
                    width: known.width.unwrap_or(l.full_width().ceil()),
                    height: known.height.unwrap_or(l.height().ceil()),
                }
            }
            _ => Size {
                width: known.width.unwrap_or(0.0),
                height: known.height.unwrap_or(0.0),
            },
        };
        taffy::LayoutOutput::from_outer_size(size)
    });
    let mut laid = Laid::default();
    place(tree, text, &taffy, root, &ids, 0.0, 0.0, &mut laid);
    laid
}

#[allow(clippy::too_many_arguments)]
fn place(
    tree: &Tree,
    text: &mut Text,
    taffy: &TaffyTree<Measure>,
    n: NodeId,
    ids: &[(NodeId, u32)],
    ox: f32,
    oy: f32,
    out: &mut Laid,
) {
    let Ok(l) = taffy.layout(n) else { return };
    let id = ids.iter().find(|(t, _)| *t == n).map_or(0, |(_, i)| *i);
    let (x, y) = (ox + l.location.x, oy + l.location.y);
    let shaped = tree
        .node(id)
        .filter(|node| node.kind == Kind::Text)
        .map(|node| {
            text.shape(
                &node.text,
                node.style.font_size.unwrap_or(FONT_SIZE),
                Some(l.size.width + 0.5),
            )
        });
    out.boxes.push(Placed {
        id,
        x,
        y,
        w: l.size.width,
        h: l.size.height,
        text: shaped,
    });
    for k in taffy.children(n).unwrap_or_default() {
        place(tree, text, taffy, k, ids, x, y, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_text_lays_out_left_to_right() {
        let mut tree = Tree::default();
        tree.apply_json(
            r#"[
            {"op":"create","id":1,"kind":"view","style":{"direction":"row","gap":10,"padding":5}},
            {"op":"create","id":2,"kind":"text","text":"Play"},
            {"op":"create","id":3,"kind":"view","style":{"width":40,"height":20}},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":1,"child":2},
            {"op":"append","parent":1,"child":3}
        ]"#,
        )
        .unwrap();
        let laid = layout(&tree, &mut Text::default(), 400.0, 300.0, 1.0);
        let at = |id| laid.boxes.iter().find(|b| b.id == id).unwrap();
        assert_eq!((at(0).w, at(0).h), (400.0, 300.0));
        let (t, b) = (at(2), at(3));
        assert_eq!((t.x, t.y), (5.0, 5.0));
        assert!(t.w > 10.0, "text has width: {}", t.w);
        assert_eq!(b.x, t.x + t.w + 10.0);
        assert_eq!((b.w, b.h), (40.0, 20.0));
    }
}
