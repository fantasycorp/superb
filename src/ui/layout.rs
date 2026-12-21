//! Flexbox layout with taffy; text measured and broken into lines by parley.
//! Scroll views offset their children and, like `overflow: "hidden"`, clip
//! them; every placed box carries the clip its ancestors impose, which the
//! painter and the hit test both use.

use crate::ui::tree::{self, Dim, Kind, Tree};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontStyle, FontWeight, Layout, LayoutContext,
    LineHeight, StyleProperty,
};
use std::collections::HashMap;
use taffy::prelude::*;

/// Default text size, logical pixels.
pub const FONT_SIZE: f32 = 14.0;

/// How a run of text is set.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Size in logical pixels.
    pub size: f32,
    /// 100..900.
    pub weight: f32,
    /// Italic.
    pub italic: bool,
    /// A CSS font-family list (`None`: the system sans-serif).
    pub family: Option<String>,
    /// Line height in logical pixels.
    pub line_height: Option<f32>,
    /// Extra space between letters.
    pub letter_spacing: f32,
    /// Alignment within the box.
    pub align: tree::TextAlign,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            size: FONT_SIZE,
            weight: 400.0,
            italic: false,
            family: None,
            line_height: None,
            letter_spacing: 0.0,
            align: tree::TextAlign::Auto,
        }
    }
}

impl TextStyle {
    /// A text node's style.
    pub fn of(s: &tree::Style) -> TextStyle {
        TextStyle {
            size: s.font_size.unwrap_or(FONT_SIZE),
            weight: s.font_weight.as_ref().map_or(400.0, tree::Weight::value),
            italic: s.font_style.as_deref() == Some("italic"),
            family: s.font_family.clone(),
            line_height: s.line_height,
            letter_spacing: s.letter_spacing.unwrap_or(0.0),
            align: s.text_align.unwrap_or(tree::TextAlign::Auto),
        }
    }
}

/// Measures a run of text (the browser installs one; see
/// [`Text::set_measurer`]).
#[cfg(not(target_arch = "wasm32"))]
type TextMeasurer = Box<dyn FnMut(&str, &TextStyle, Option<f32>) -> (f32, f32) + Send>;
#[cfg(target_arch = "wasm32")]
type TextMeasurer = Box<dyn FnMut(&str, &TextStyle, Option<f32>) -> (f32, f32)>;

/// Fonts and text-layout scratch, kept across frames.
pub struct Text {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    measurer: Option<TextMeasurer>,
}

impl Default for Text {
    fn default() -> Self {
        Text {
            fonts: FontContext::new(),
            layouts: LayoutContext::new(),
            measurer: None,
        }
    }
}

impl Text {
    /// Installs a custom text measurer (used by the browser WASM backend).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_measurer(
        &mut self,
        f: impl FnMut(&str, &TextStyle, Option<f32>) -> (f32, f32) + Send + 'static,
    ) {
        self.measurer = Some(Box::new(f));
    }

    /// Installs a custom text measurer: the browser's canvas measures text
    /// on the WASM backend.
    #[cfg(target_arch = "wasm32")]
    pub fn set_measurer(
        &mut self,
        f: impl FnMut(&str, &TextStyle, Option<f32>) -> (f32, f32) + 'static,
    ) {
        self.measurer = Some(Box::new(f));
    }

    /// Measures text in style, returning (width, height) in logical pixels.
    pub fn measure(&mut self, text: &str, style: &TextStyle, max_width: Option<f32>) -> (f32, f32) {
        if let Some(m) = self.measurer.as_mut() {
            let (w, h) = m(text, style, max_width);
            return (w.ceil(), h.ceil());
        }
        let l = self.shape(text, style, max_width);
        let (w, h) = (l.full_width().ceil(), l.height().ceil());
        if w > 0.0 || text.is_empty() {
            return (w, h);
        }
        let lh = style.line_height.unwrap_or(style.size * 1.25);
        let est_w = text.chars().count() as f32 * (style.size * 0.6 + style.letter_spacing);
        match max_width {
            Some(mw) if mw > 0.0 && est_w > mw => {
                let lines = (est_w / mw).ceil().max(1.0);
                (mw.ceil(), (lines * lh).ceil())
            }
            _ => (est_w.ceil(), lh.ceil()),
        }
    }

    /// `text` set in `style`, broken at `max_width` (logical pixels) and
    /// aligned within it.
    pub fn shape(&mut self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Layout<()> {
        let mut b = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, true);
        b.push_default(StyleProperty::FontSize(style.size));
        b.push_default(StyleProperty::FontWeight(FontWeight::new(style.weight)));
        if style.italic {
            b.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        if let Some(f) = &style.family {
            b.push_default(StyleProperty::FontFamily(parley::FontFamily::Source(
                f.as_str().into(),
            )));
        }
        if let Some(h) = style.line_height {
            b.push_default(StyleProperty::LineHeight(LineHeight::Absolute(h)));
        }
        if style.letter_spacing != 0.0 {
            b.push_default(StyleProperty::LetterSpacing(style.letter_spacing));
        }
        let mut l: Layout<()> = b.build(text);
        l.break_all_lines(max_width);
        let align = match style.align {
            tree::TextAlign::Auto => None,
            tree::TextAlign::Left => Some(Alignment::Left),
            tree::TextAlign::Center => Some(Alignment::Center),
            tree::TextAlign::Right => Some(Alignment::Right),
        };
        if let Some(a) = align {
            l.set_alignment(a, AlignmentOptions::default());
        }
        l
    }
}

/// An axis-aligned rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect4 {
    /// Left.
    pub x: f32,
    /// Top.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect4 {
    /// Whether `(x, y)` is inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// The overlap of two rectangles (empty if none).
    pub fn intersect(&self, o: &Rect4) -> Rect4 {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = (
            (self.x + self.w).min(o.x + o.w),
            (self.y + self.h).min(o.y + o.h),
        );
        Rect4 {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0.0),
            h: (y1 - y0).max(0.0),
        }
    }
}

/// One node placed: its absolute box, the clip its ancestors impose, and a
/// text node's lines.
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
    /// What the ancestors let show (`None`: everything).
    pub clip: Option<Rect4>,
    /// Where a text node's lines start, relative to `(x, y)` (padding and border).
    pub inset: (f32, f32),
    /// A text node's shaped lines.
    pub text: Option<Layout<()>>,
    /// A scroll view's content size (its children's extent, with padding).
    pub content: (f32, f32),
}

impl Placed {
    /// The box.
    pub fn rect(&self) -> Rect4 {
        Rect4 {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }

    /// Whether `(x, y)` is inside the box and inside its clip.
    pub fn hit(&self, x: f32, y: f32) -> bool {
        self.rect().contains(x, y) && self.clip.is_none_or(|c| c.contains(x, y))
    }
}

/// Every node placed, parents before children (paint order).
#[derive(Default)]
pub struct Laid {
    /// The nodes.
    pub boxes: Vec<Placed>,
    index: HashMap<u32, usize>,
}

impl Laid {
    /// A node's placement.
    pub fn get(&self, id: u32) -> Option<&Placed> {
        self.index.get(&id).map(|i| &self.boxes[*i])
    }
}

/// What layout needs besides the tree.
#[derive(Default)]
pub struct Extra {
    /// Scroll offsets by node.
    pub scroll: HashMap<u32, (f32, f32)>,
    /// Image sizes by source, for images without a width and height.
    pub images: HashMap<String, (f32, f32)>,
}

fn dim(d: &Option<Dim>) -> Dimension {
    match d {
        Some(Dim::Points(p)) => Dimension::length(*p),
        Some(d) => d.percent().map_or(Dimension::auto(), Dimension::percent),
        None => Dimension::auto(),
    }
}

fn lpa(d: Option<&Dim>) -> LengthPercentageAuto {
    match d {
        Some(Dim::Points(p)) => LengthPercentageAuto::length(*p),
        Some(d) => d
            .percent()
            .map_or(LengthPercentageAuto::auto(), LengthPercentageAuto::percent),
        None => LengthPercentageAuto::length(0.0),
    }
}

fn lp(d: Option<&Dim>) -> LengthPercentage {
    match d {
        Some(Dim::Points(p)) => LengthPercentage::length(*p),
        Some(d) => d
            .percent()
            .map_or(LengthPercentage::length(0.0), LengthPercentage::percent),
        None => LengthPercentage::length(0.0),
    }
}

fn opt_lpa(d: &Option<Dim>) -> LengthPercentageAuto {
    match d {
        None => LengthPercentageAuto::auto(),
        Some(_) => lpa(d.as_ref()),
    }
}

/// The four sides: the side's own value, else the axis value, else the
/// shorthand.
fn sides<'a>(
    all: &'a Option<Dim>,
    horizontal: &'a Option<Dim>,
    vertical: &'a Option<Dim>,
    [top, right, bottom, left]: [&'a Option<Dim>; 4],
) -> [Option<&'a Dim>; 4] {
    let pick = |side: &'a Option<Dim>, axis: &'a Option<Dim>| {
        side.as_ref().or(axis.as_ref()).or(all.as_ref())
    };
    [
        pick(top, vertical),
        pick(right, horizontal),
        pick(bottom, vertical),
        pick(left, horizontal),
    ]
}

fn align_items(a: tree::Align) -> AlignItems {
    match a {
        tree::Align::FlexStart | tree::Align::Auto => AlignItems::FLEX_START,
        tree::Align::Center => AlignItems::CENTER,
        tree::Align::FlexEnd => AlignItems::FLEX_END,
        tree::Align::Baseline => AlignItems::BASELINE,
        _ => AlignItems::STRETCH,
    }
}

fn style_of(tree: &Tree, id: u32, root: Option<(f32, f32)>) -> Style {
    let node = tree.node(id).expect("node exists");
    let s = &node.style;
    let (w, h) = root.map_or((dim(&s.width), dim(&s.height)), |(w, h)| {
        (Dimension::length(w), Dimension::length(h))
    });
    let [mt, mr, mb, ml] = sides(
        &s.margin,
        &s.margin_horizontal,
        &s.margin_vertical,
        [
            &s.margin_top,
            &s.margin_right,
            &s.margin_bottom,
            &s.margin_left,
        ],
    );
    let [pt, pr, pb, pl] = sides(
        &s.padding,
        &s.padding_horizontal,
        &s.padding_vertical,
        [
            &s.padding_top,
            &s.padding_right,
            &s.padding_bottom,
            &s.padding_left,
        ],
    );
    let clips = matches!(
        s.overflow,
        Some(tree::Overflow::Hidden | tree::Overflow::Scroll)
    ) || node.kind == Kind::Scroll;
    let overflow = if clips {
        taffy::Overflow::Scroll
    } else {
        taffy::Overflow::Visible
    };
    // React Native defaults: flexShrink 0, flex: n means grow n, shrink 1, basis 0.
    let (mut grow, mut shrink, mut basis) = (0.0, 0.0, dim(&s.flex_basis));
    if let Some(f) = s.flex.filter(|f| *f > 0.0) {
        (grow, shrink, basis) = (f, 1.0, Dimension::length(0.0));
    }
    let bt = s.border_top_width.or(s.border_width).unwrap_or(0.0);
    let br = s.border_right_width.or(s.border_width).unwrap_or(0.0);
    let bb = s.border_bottom_width.or(s.border_width).unwrap_or(0.0);
    let bl = s.border_left_width.or(s.border_width).unwrap_or(0.0);
    Style {
        display: if s.display == Some(tree::Display::None) {
            taffy::Display::None
        } else {
            taffy::Display::Flex
        },
        flex_direction: match s.flex_direction {
            Some(tree::FlexDirection::Row) => FlexDirection::Row,
            Some(tree::FlexDirection::RowReverse) => FlexDirection::RowReverse,
            Some(tree::FlexDirection::ColumnReverse) => FlexDirection::ColumnReverse,
            _ => FlexDirection::Column,
        },
        flex_wrap: if s.flex_wrap == Some(tree::Wrap::Wrap) {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        },
        flex_grow: s.flex_grow.unwrap_or(grow),
        flex_shrink: s.flex_shrink.unwrap_or(shrink),
        flex_basis: basis,
        size: Size {
            width: w,
            height: h,
        },
        min_size: Size {
            width: opt_lpa(&s.min_width),
            height: opt_lpa(&s.min_height),
        },
        max_size: Size {
            width: opt_lpa(&s.max_width),
            height: opt_lpa(&s.max_height),
        },
        aspect_ratio: s.aspect_ratio,
        margin: taffy::Rect {
            top: lpa(mt),
            right: lpa(mr),
            bottom: lpa(mb),
            left: lpa(ml),
        },
        padding: taffy::Rect {
            top: lp(pt),
            right: lp(pr),
            bottom: lp(pb),
            left: lp(pl),
        },
        border: taffy::Rect {
            top: LengthPercentage::length(bt),
            right: LengthPercentage::length(br),
            bottom: LengthPercentage::length(bb),
            left: LengthPercentage::length(bl),
        },
        gap: Size {
            width: LengthPercentage::length(s.column_gap.or(s.gap).unwrap_or(0.0)),
            height: LengthPercentage::length(s.row_gap.or(s.gap).unwrap_or(0.0)),
        },
        position: if s.position == Some(tree::Position::Absolute) {
            taffy::Position::Absolute
        } else {
            taffy::Position::Relative
        },
        inset: taffy::Rect {
            top: opt_lpa(&s.top),
            right: opt_lpa(&s.right),
            bottom: opt_lpa(&s.bottom),
            left: opt_lpa(&s.left),
        },
        overflow: taffy::Point {
            x: overflow,
            y: overflow,
        },
        scrollbar_width: 0.0,
        align_items: s.align_items.map_or(AlignItems::NORMAL, align_items),
        align_self: s
            .align_self
            .filter(|a| *a != tree::Align::Auto)
            .map(align_items),
        align_content: s
            .align_content
            .map(|a| match a {
                tree::Align::FlexStart => AlignContent::FLEX_START,
                tree::Align::Center => AlignContent::CENTER,
                tree::Align::FlexEnd => AlignContent::FLEX_END,
                tree::Align::SpaceBetween => AlignContent::SPACE_BETWEEN,
                tree::Align::SpaceAround => AlignContent::SPACE_AROUND,
                _ => AlignContent::STRETCH,
            })
            .unwrap_or(AlignContent::NORMAL),
        justify_content: s
            .justify_content
            .map(|j| match j {
                tree::Justify::FlexStart => JustifyContent::FLEX_START,
                tree::Justify::Center => JustifyContent::CENTER,
                tree::Justify::FlexEnd => JustifyContent::FLEX_END,
                tree::Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
                tree::Justify::SpaceAround => JustifyContent::SPACE_AROUND,
                tree::Justify::SpaceEvenly => JustifyContent::SPACE_EVENLY,
            })
            .unwrap_or(JustifyContent::NORMAL),
        ..Style::default()
    }
}

enum Measure {
    Text(String, TextStyle),
    Image(f32, f32),
}

fn build(
    tree: &Tree,
    id: u32,
    extra: &Extra,
    taffy: &mut TaffyTree<Option<Measure>>,
    ids: &mut HashMap<NodeId, u32>,
    root: Option<(f32, f32)>,
) -> NodeId {
    let node = tree.node(id).expect("node exists");
    let style = style_of(tree, id, root);
    let n = match node.kind {
        Kind::Text => taffy
            .new_leaf_with_context(
                style,
                Some(Measure::Text(tree.text_of(id), TextStyle::of(&node.style))),
            )
            .expect("leaf"),
        Kind::Image => {
            let size = node
                .props
                .source
                .as_ref()
                .and_then(|s| extra.images.get(s))
                .copied()
                .map(|(w, h)| (w, h / node.props.frames.unwrap_or(1).max(1) as f32))
                .unwrap_or((0.0, 0.0));
            taffy
                .new_leaf_with_context(style, Some(Measure::Image(size.0, size.1)))
                .expect("leaf")
        }
        Kind::View | Kind::Scroll | Kind::Meter | Kind::Playhead | Kind::Path => {
            let kids: Vec<NodeId> = node
                .children
                .iter()
                .filter(|k| tree.node(**k).is_some())
                .map(|k| build(tree, *k, extra, taffy, ids, None))
                .collect();
            taffy.new_with_children(style, &kids).expect("node")
        }
    };
    ids.insert(n, id);
    n
}

/// Lays `tree` out in a `width` × `height` window (logical pixels).
pub fn layout(tree: &Tree, text: &mut Text, width: f32, height: f32, _scale: f32) -> Laid {
    layout_with(tree, text, width, height, &Extra::default())
}

/// [`layout`] with scroll offsets and image sizes.
pub fn layout_with(tree: &Tree, text: &mut Text, width: f32, height: f32, extra: &Extra) -> Laid {
    let mut taffy: TaffyTree<Option<Measure>> = TaffyTree::new();
    let mut ids = HashMap::new();
    let root = build(tree, 0, extra, &mut taffy, &mut ids, Some((width, height)));
    let available = Size {
        width: AvailableSpace::Definite(width),
        height: AvailableSpace::Definite(height),
    };
    let _ = taffy.compute_layout_with_measure(root, available, |input, _, ctx, _| {
        let (known, avail) = (input.known_dimensions, input.available_space);
        let size = match ctx {
            Some(Some(Measure::Text(s, style))) => {
                let max = known.width.or(match avail.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let (tw, th) = text.measure(s, style, max);
                Size {
                    width: known.width.unwrap_or(tw),
                    height: known.height.unwrap_or(th),
                }
            }
            Some(Some(Measure::Image(w, h))) => match (known.width, known.height) {
                (Some(kw), None) if *w > 0.0 => Size {
                    width: kw,
                    height: kw * *h / *w,
                },
                (None, Some(kh)) if *h > 0.0 => Size {
                    width: kh * *w / *h,
                    height: kh,
                },
                _ => Size {
                    width: known.width.unwrap_or(*w),
                    height: known.height.unwrap_or(*h),
                },
            },
            _ => Size {
                width: known.width.unwrap_or(0.0),
                height: known.height.unwrap_or(0.0),
            },
        };
        taffy::LayoutOutput::from_outer_size(size)
    });
    let mut laid = Laid::default();
    let mut walk = Walk {
        tree,
        text,
        taffy: &taffy,
        ids: &ids,
        extra,
        out: &mut laid,
    };
    walk.place(root, 0.0, 0.0, None);
    laid
}

struct Walk<'a> {
    tree: &'a Tree,
    text: &'a mut Text,
    taffy: &'a TaffyTree<Option<Measure>>,
    ids: &'a HashMap<NodeId, u32>,
    extra: &'a Extra,
    out: &'a mut Laid,
}

impl Walk<'_> {
    fn place(&mut self, n: NodeId, ox: f32, oy: f32, clip: Option<Rect4>) {
        let Ok(l) = self.taffy.layout(n) else { return };
        let id = self.ids.get(&n).copied().unwrap_or(0);
        let Some(node) = self.tree.node(id) else {
            return;
        };
        if node.style.display == Some(tree::Display::None) {
            return;
        }
        let (x, y) = (ox + l.location.x, oy + l.location.y);
        let inset = (l.padding.left + l.border.left, l.padding.top + l.border.top);
        let shaped = (node.kind == Kind::Text).then(|| {
            let width = l.size.width - inset.0 - l.padding.right - l.border.right;
            self.text.shape(
                &self.tree.text_of(id),
                &TextStyle::of(&node.style),
                Some(width + 0.5),
            )
        });
        let kids = self.taffy.children(n).unwrap_or_default();
        let mut content = (0.0f32, 0.0f32);
        for k in &kids {
            if let Ok(kl) = self.taffy.layout(*k) {
                content.0 = content.0.max(kl.location.x + kl.size.width);
                content.1 = content.1.max(kl.location.y + kl.size.height);
            }
        }
        content.0 += l.padding.right + l.border.right;
        content.1 += l.padding.bottom + l.border.bottom;
        let i = self.out.boxes.len();
        self.out.index.insert(id, i);
        self.out.boxes.push(Placed {
            id,
            x,
            y,
            w: l.size.width,
            h: l.size.height,
            clip,
            inset,
            text: shaped,
            content,
        });
        let clips = node.kind == Kind::Scroll
            || matches!(
                node.style.overflow,
                Some(tree::Overflow::Hidden | tree::Overflow::Scroll)
            );
        let own = Rect4 {
            x,
            y,
            w: l.size.width,
            h: l.size.height,
        };
        let child_clip = if clips {
            Some(clip.map_or(own, |c| c.intersect(&own)))
        } else {
            clip
        };
        let (sx, sy) = self.extra.scroll.get(&id).copied().unwrap_or((0.0, 0.0));
        for k in kids {
            self.place(k, x - sx, y - sy, child_clip);
        }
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
            {"op":"create","id":1,"kind":"view","style":{"flexDirection":"row","gap":10,"padding":5}},
            {"op":"create","id":2,"kind":"text","text":"Play"},
            {"op":"create","id":3,"kind":"view","style":{"width":40,"height":20}},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":1,"child":2},
            {"op":"append","parent":1,"child":3}
        ]"#,
        )
        .unwrap();
        let laid = layout(&tree, &mut Text::default(), 400.0, 300.0, 1.0);
        let at = |id| laid.get(id).unwrap();
        assert_eq!((at(0).w, at(0).h), (400.0, 300.0));
        let (t, b) = (at(2), at(3));
        assert_eq!((t.x, t.y), (5.0, 5.0));
        assert!(t.w > 10.0, "text has width: {}", t.w);
        assert_eq!(b.x, t.x + t.w + 10.0);
        assert_eq!((b.w, b.h), (40.0, 20.0));
    }

    #[test]
    fn margins_percentages_absolute_and_scroll() {
        let mut tree = Tree::default();
        tree.apply_json(
            r#"[
            {"op":"create","id":1,"kind":"view","style":{"width":"50%","height":100,"marginHorizontal":10,"marginTop":4,"borderWidth":2}},
            {"op":"create","id":2,"kind":"view","style":{"position":"absolute","top":5,"right":5,"width":20,"height":10}},
            {"op":"create","id":3,"kind":"scroll","style":{"height":50}},
            {"op":"create","id":4,"kind":"view","style":{"height":200}},
            {"op":"create","id":5,"kind":"view","style":{"display":"none","height":30}},
            {"op":"append","parent":0,"child":1},
            {"op":"append","parent":1,"child":2},
            {"op":"append","parent":0,"child":3},
            {"op":"append","parent":3,"child":4},
            {"op":"append","parent":0,"child":5}
        ]"#,
        )
        .unwrap();
        let mut extra = Extra::default();
        extra.scroll.insert(3, (0.0, 30.0));
        let laid = layout_with(&tree, &mut Text::default(), 400.0, 300.0, &extra);
        let at = |id| laid.get(id).unwrap();
        assert_eq!((at(1).x, at(1).y, at(1).w), (10.0, 4.0, 200.0));
        // Inset from the padding box: inside the 2 px border.
        assert_eq!(
            (at(2).x, at(2).y),
            (10.0 + 200.0 - 2.0 - 5.0 - 20.0, 4.0 + 2.0 + 5.0)
        );
        assert_eq!(at(3).h, 50.0);
        assert_eq!(at(3).content.1, 200.0);
        assert_eq!(at(4).y, at(3).y - 30.0, "scrolled up by 30");
        assert_eq!(at(4).clip, Some(at(3).rect()));
        assert!(laid.get(5).is_none(), "display none is not placed");
    }
}
