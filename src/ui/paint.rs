//! Painting behind a small interface: [`Painter`] is all the renderer
//! needs (rounded rectangles, strokes, shaped text, images, shadows,
//! gradients, paths, transforms and layers for clipping and opacity), so a
//! skia backend could replace [`VelloPainter`] without touching layout or
//! the tree.

use crate::ui::layout::{Laid, Rect4};
use crate::ui::tree::{Kind, Overflow, Tree};
use parley::{Layout, PositionedLayoutItem};
use std::collections::HashMap;
use vello::kurbo::{Affine, BezPath, Rect, RoundedRect, Stroke};
use vello::peniko::{Color as VColor, Fill, Gradient as VGradient, ImageBrush, ImageData, Mix};
use vello::Scene;

/// An RGBA colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha.
    pub a: u8,
}

impl Color {
    /// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)`, `rgba(r, g, b, a)` (a
    /// 0..1), `transparent`, or one of a few names (white, black, red,
    /// green, blue, gray, grey).
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim();
        let rgba = |r, g, b, a| Some(Color { r, g, b, a });
        if let Some(h) = s.strip_prefix('#') {
            let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
            let nib = |i: usize| {
                u8::from_str_radix(h.get(i..i + 1)?, 16)
                    .ok()
                    .map(|v| v * 17)
            };
            return match h.len() {
                3 => rgba(nib(0)?, nib(1)?, nib(2)?, 255),
                6 => rgba(byte(0)?, byte(2)?, byte(4)?, 255),
                8 => rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?),
                _ => None,
            };
        }
        if let Some(body) = s
            .strip_prefix("rgba(")
            .or_else(|| s.strip_prefix("rgb("))
            .and_then(|b| b.strip_suffix(')'))
        {
            let parts: Vec<f32> = body
                .split(',')
                .map(|p| p.trim().parse::<f32>())
                .collect::<Result<_, _>>()
                .ok()?;
            let ch = |v: f32| v.clamp(0.0, 255.0).round() as u8;
            return match parts[..] {
                [r, g, b] => rgba(ch(r), ch(g), ch(b), 255),
                [r, g, b, a] => rgba(ch(r), ch(g), ch(b), ch(a * 255.0)),
                _ => None,
            };
        }
        match s {
            "transparent" => rgba(0, 0, 0, 0),
            "white" => rgba(255, 255, 255, 255),
            "black" => rgba(0, 0, 0, 255),
            "red" => rgba(255, 0, 0, 255),
            "green" => rgba(0, 128, 0, 255),
            "blue" => rgba(0, 0, 255, 255),
            "gray" | "grey" => rgba(128, 128, 128, 255),
            _ => None,
        }
    }
}

/// The default text colour.
pub const TEXT: Color = Color {
    r: 224,
    g: 227,
    b: 234,
    a: 255,
};

/// The keyboard focus ring.
pub const FOCUS: Color = Color {
    r: 120,
    g: 170,
    b: 255,
    a: 255,
};

/// What a backend draws, in logical pixels.
pub trait Painter {
    /// A filled rectangle with rounded corners.
    fn rect(&mut self, r: Rect4, radius: f32, color: Color);
    /// A rectangle's outline, `width` wide, centred on its edge.
    fn stroke(&mut self, r: Rect4, radius: f32, width: f32, color: Color);
    /// Shaped text with its top-left at `(x, y)`.
    fn text(&mut self, layout: &Layout<()>, x: f32, y: f32, color: Color);
    /// Optional native text drawing hook for backends without local font files.
    fn text_run(
        &mut self,
        _text: &str,
        _style: &crate::ui::layout::TextStyle,
        _r: Rect4,
        _color: Color,
    ) -> bool {
        false
    }
    /// An image scaled into `r`.
    fn image(&mut self, image: &ImageData, r: Rect4);
    /// Starts a layer: what follows is clipped to `clip` (rounded by
    /// `radius`) and composited at `opacity`.
    fn push(&mut self, clip: Rect4, radius: f32, opacity: f32);
    /// Ends the last layer.
    fn pop(&mut self);
    /// A soft shadow the shape of `r`, blurred by `blur`. By default, none.
    fn shadow(&mut self, _r: Rect4, _radius: f32, _blur: f32, _color: Color) {}
    /// `r` filled with a linear gradient from `from` to `to` (points),
    /// `stops` spread evenly. By default, the middle colour.
    fn gradient(
        &mut self,
        r: Rect4,
        radius: f32,
        _from: (f32, f32),
        _to: (f32, f32),
        stops: &[Color],
    ) {
        if let Some(c) = stops.get(stops.len() / 2) {
            self.rect(r, radius, *c);
        }
    }
    /// A path, in logical pixels, filled and/or outlined.
    fn path(&mut self, _path: &BezPath, _fill: Option<Color>, _stroke: Option<(f32, Color)>) {}
    /// Frame `frame` of a filmstrip of `frames` equal frames stacked
    /// vertically, scaled into `r`.
    fn image_frame(&mut self, image: &ImageData, r: Rect4, frame: u32, frames: u32) {
        let frames = frames.max(1);
        let frame = frame.min(frames - 1);
        self.push(r, 0.0, 1.0);
        self.image(
            image,
            Rect4 {
                x: r.x,
                y: r.y - r.h * frame as f32,
                w: r.w,
                h: r.h * frames as f32,
            },
        );
        self.pop();
    }
    /// Starts drawing through an affine map (`[a, b, c, d, e, f]`, logical
    /// pixels) until the matching [`Painter::pop_transform`]. By default,
    /// ignored.
    fn push_transform(&mut self, _coefficients: [f64; 6]) {}
    /// Ends the last [`Painter::push_transform`].
    fn pop_transform(&mut self) {}
}

/// The vello backend: records into a [`Scene`] at a scale factor.
pub struct VelloPainter {
    /// The scene drawn so far.
    pub scene: Scene,
    scale: Affine,
    /// The scale, then each pushed transform: the last is current.
    maps: Vec<Affine>,
}

impl VelloPainter {
    /// An empty scene at `scale` physical pixels per logical one.
    pub fn new(scale: f64) -> Self {
        VelloPainter {
            scene: Scene::new(),
            scale: Affine::scale(scale),
            maps: Vec::new(),
        }
    }

    fn at(&self) -> Affine {
        self.maps.last().copied().unwrap_or(self.scale)
    }
}

fn vcolor(c: Color) -> VColor {
    VColor::from_rgba8(c.r, c.g, c.b, c.a)
}

fn rounded(r: Rect4, radius: f32) -> RoundedRect {
    RoundedRect::new(
        f64::from(r.x),
        f64::from(r.y),
        f64::from(r.x + r.w),
        f64::from(r.y + r.h),
        f64::from(radius),
    )
}

impl Painter for VelloPainter {
    fn rect(&mut self, r: Rect4, radius: f32, color: Color) {
        self.scene.fill(
            Fill::NonZero,
            self.at(),
            vcolor(color),
            None,
            &rounded(r, radius),
        );
    }

    fn stroke(&mut self, r: Rect4, radius: f32, width: f32, color: Color) {
        self.scene.stroke(
            &Stroke::new(f64::from(width)),
            self.at(),
            vcolor(color),
            None,
            &rounded(r, radius),
        );
    }

    fn text(&mut self, layout: &Layout<()>, x: f32, y: f32, color: Color) {
        let at = self.at() * Affine::translate((f64::from(x), f64::from(y)));
        let mut coords = Vec::new();
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else {
                    continue;
                };
                let r = run.run();
                self.scene
                    .draw_glyphs(r.font())
                    .font_size(r.font_size())
                    .transform(at)
                    .normalized_coords({
                        coords.clear();
                        coords.extend(r.normalized_coords().iter().map(|c| c.to_bits()));
                        &coords
                    })
                    .brush(vcolor(color))
                    .draw(
                        Fill::NonZero,
                        run.positioned_glyphs().map(|g| vello::Glyph {
                            id: g.id,
                            x: g.x,
                            y: g.y,
                        }),
                    );
            }
        }
    }

    fn image(&mut self, image: &ImageData, r: Rect4) {
        if image.width == 0 || image.height == 0 {
            return;
        }
        let fit = Affine::translate((f64::from(r.x), f64::from(r.y)))
            * Affine::scale_non_uniform(
                f64::from(r.w) / f64::from(image.width),
                f64::from(r.h) / f64::from(image.height),
            );
        self.scene
            .draw_image(&ImageBrush::new(image.clone()), self.at() * fit);
    }

    fn push(&mut self, clip: Rect4, radius: f32, opacity: f32) {
        self.scene.push_layer(
            Fill::NonZero,
            Mix::Normal,
            opacity,
            self.at(),
            &rounded(clip, radius),
        );
    }

    fn pop(&mut self) {
        self.scene.pop_layer();
    }

    fn shadow(&mut self, r: Rect4, radius: f32, blur: f32, color: Color) {
        let rect = Rect::new(
            f64::from(r.x),
            f64::from(r.y),
            f64::from(r.x + r.w),
            f64::from(r.y + r.h),
        );
        // CSS's blur radius is twice the Gaussian's standard deviation.
        let deviation = f64::from(blur.max(0.0)) / 2.0;
        if deviation <= 0.0 {
            self.rect(r, radius, color);
        } else {
            self.scene.draw_blurred_rounded_rect(
                self.at(),
                rect,
                vcolor(color),
                f64::from(radius),
                deviation,
            );
        }
    }

    fn gradient(
        &mut self,
        r: Rect4,
        radius: f32,
        from: (f32, f32),
        to: (f32, f32),
        stops: &[Color],
    ) {
        let colours: Vec<VColor> = stops.iter().map(|c| vcolor(*c)).collect();
        let brush = VGradient::new_linear(
            (f64::from(from.0), f64::from(from.1)),
            (f64::from(to.0), f64::from(to.1)),
        )
        .with_stops(colours.as_slice());
        self.scene
            .fill(Fill::NonZero, self.at(), &brush, None, &rounded(r, radius));
    }

    fn path(&mut self, path: &BezPath, fill: Option<Color>, stroke: Option<(f32, Color)>) {
        if let Some(c) = fill {
            self.scene
                .fill(Fill::NonZero, self.at(), vcolor(c), None, path);
        }
        if let Some((width, c)) = stroke {
            self.scene.stroke(
                &Stroke::new(f64::from(width)),
                self.at(),
                vcolor(c),
                None,
                path,
            );
        }
    }

    fn push_transform(&mut self, c: [f64; 6]) {
        let next = self.at() * Affine::new(c);
        self.maps.push(next);
    }

    fn pop_transform(&mut self) {
        self.maps.pop();
    }
}

/// Everything but the tree that painting reads.
#[derive(Default)]
pub struct Paint<'a> {
    /// The node with keyboard focus, which gets a ring.
    pub focus: Option<u32>,
    /// Decoded images by source.
    pub images: Option<&'a HashMap<String, ImageData>>,
    /// Meter levels by track (linear peaks, left and right).
    pub meters: Option<&'a HashMap<u64, (f32, f32)>>,
    /// A plugin's own meters, in its order.
    pub values: &'a [f32],
    /// The playhead, in beats.
    pub beats: f64,
}

/// The part of `r` a plugin meter at `value` fills.
pub(crate) fn value_bar(props: &crate::ui::tree::Props, value: f32, r: Rect4) -> Rect4 {
    use crate::ui::tree::Edge;
    let [low, high] = props.range.unwrap_or([0.0, 1.0]);
    let f = (value - low) / (high - low);
    let f = if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (w, h) = (r.w * f, r.h * f);
    let from = props
        .from
        .unwrap_or(if r.h >= r.w { Edge::Bottom } else { Edge::Left });
    match from {
        Edge::Top => Rect4 { h, ..r },
        Edge::Bottom => Rect4 {
            y: r.y + r.h - h,
            h,
            ..r
        },
        Edge::Left => Rect4 { w, ..r },
        Edge::Right => Rect4 {
            x: r.x + r.w - w,
            w,
            ..r
        },
    }
}

/// A linear peak on a meter's scale: -60 dB at 0, +6 dB at 1.
pub fn meter_fraction(peak: f32) -> f32 {
    if peak <= 0.0 {
        return 0.0;
    }
    ((20.0 * peak.log10() + 60.0) / 66.0).clamp(0.0, 1.0)
}

const METER_GREEN: Color = Color {
    r: 61,
    g: 220,
    b: 132,
    a: 255,
};
const METER_YELLOW: Color = Color {
    r: 255,
    g: 200,
    b: 71,
    a: 255,
};
const METER_RED: Color = Color {
    r: 255,
    g: 84,
    b: 84,
    a: 255,
};
const SELECTION_BG: Color = Color {
    r: 59,
    g: 130,
    b: 246,
    a: 96,
};
const PLAYHEAD: Color = Color {
    r: 255,
    g: 179,
    b: 71,
    a: 255,
};

/// A playhead node's line x, from its box and the playhead.
pub fn playhead_x(props: &crate::ui::tree::Props, x: f32, beats: f64) -> f32 {
    x + props.px_per_beat.unwrap_or(0.0) * (beats - props.beat0.unwrap_or(0.0)) as f32
}

fn meter(r: Rect4, (l, rr): (f32, f32), colours: [Color; 3], painter: &mut impl Painter) {
    let vertical = r.h >= r.w;
    // Low to -12 dB, mid to -3 dB, high above.
    let bands = [
        (meter_fraction(10f32.powf(-12.0 / 20.0)), colours[0]),
        (meter_fraction(10f32.powf(-3.0 / 20.0)), colours[1]),
        (1.0, colours[2]),
    ];
    for (i, level) in [l, rr].into_iter().enumerate() {
        let f = meter_fraction(level);
        let gap = 1.0;
        let lane = if vertical {
            let w = ((r.w - gap) / 2.0).max(1.0);
            Rect4 {
                x: r.x + i as f32 * (w + gap),
                y: r.y,
                w,
                h: r.h,
            }
        } else {
            let h = ((r.h - gap) / 2.0).max(1.0);
            Rect4 {
                x: r.x,
                y: r.y + i as f32 * (h + gap),
                w: r.w,
                h,
            }
        };
        let mut from = 0.0;
        for (to, colour) in bands {
            let upto = f.min(to);
            if upto > from {
                let seg = if vertical {
                    Rect4 {
                        x: lane.x,
                        y: lane.y + lane.h * (1.0 - upto),
                        w: lane.w,
                        h: lane.h * (upto - from),
                    }
                } else {
                    Rect4 {
                        x: lane.x + lane.w * from,
                        y: lane.y,
                        w: lane.w * (upto - from),
                        h: lane.h,
                    }
                };
                painter.rect(seg, 0.0, colour);
            }
            from = to;
        }
    }
}

/// Paints the tree from the root, parents under children.
pub fn paint(tree: &Tree, laid: &Laid, painter: &mut impl Painter) {
    paint_with(tree, laid, &Paint::default(), painter);
}

/// [`paint`] with a focus ring and images.
pub fn paint_with(tree: &Tree, laid: &Laid, extra: &Paint, painter: &mut impl Painter) {
    node(tree, laid, extra, 0, painter);
}

const EVERYWHERE: Rect4 = Rect4 {
    x: -1.0e6,
    y: -1.0e6,
    w: 2.0e6,
    h: 2.0e6,
};

fn node(tree: &Tree, laid: &Laid, extra: &Paint, id: u32, painter: &mut impl Painter) {
    let (Some(n), Some(b)) = (tree.node(id), laid.get(id)) else {
        return;
    };
    let s = &n.style;
    let r = b.rect();
    let radius = s.border_radius.unwrap_or(0.0);
    let opacity = s.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }
    let faded = opacity < 1.0;
    if faded {
        painter.push(EVERYWHERE, 0.0, opacity);
    }
    let transformed = match &s.transform {
        Some(t) => {
            painter.push_transform(t.coefficients((r.x + r.w / 2.0, r.y + r.h / 2.0)));
            true
        }
        None => false,
    };
    if let Some(sh) = &s.box_shadow {
        if let Some(c) = Color::parse(&sh.color).filter(|c| c.a > 0) {
            let at = Rect4 {
                x: r.x + sh.x - sh.spread,
                y: r.y + sh.y - sh.spread,
                w: (r.w + 2.0 * sh.spread).max(0.0),
                h: (r.h + 2.0 * sh.spread).max(0.0),
            };
            painter.shadow(at, (radius + sh.spread).max(0.0), sh.blur, c);
        }
    }
    if let Some(bg) = s.background_color.as_deref().and_then(Color::parse) {
        painter.rect(r, radius, bg);
    }
    if let Some(g) = &s.background_gradient {
        let stops: Vec<Color> = g.stops.iter().filter_map(|c| Color::parse(c)).collect();
        if !stops.is_empty() {
            let (from, to) = gradient_line(r, g.angle);
            painter.gradient(r, radius, from, to, &stops);
        }
    }
    match n.kind {
        Kind::Text => {
            let c = s.color.as_deref().and_then(Color::parse).unwrap_or(TEXT);
            let inner = Rect4 {
                x: b.x + b.inset.0,
                y: b.y + b.inset.1,
                w: (b.w - b.inset.0 * 2.0).max(0.0),
                h: (b.h - b.inset.1 * 2.0).max(0.0),
            };
            let style = crate::ui::layout::TextStyle::of(s);
            let raw = tree.text_of(id);
            let total_chars = raw.chars().count();
            let char_x = |idx: usize| -> f32 {
                if total_chars == 0 || idx == 0 {
                    return inner.x;
                }
                let frac = (idx.min(total_chars) as f32) / (total_chars as f32);
                let mw = b
                    .text
                    .as_ref()
                    .map(|l| l.full_width())
                    .filter(|w| *w > 0.0)
                    .unwrap_or_else(|| (total_chars as f32 * style.size * 0.56).min(inner.w));
                inner.x + mw * frac
            };
            let lh = style
                .line_height
                .unwrap_or(style.size * 1.25)
                .min(inner.h.max(style.size));
            if let Some([a, z]) = n.props.selection {
                let (lo, hi) = (a.min(z), a.max(z));
                if hi > lo {
                    let (x0, x1) = (char_x(lo), char_x(hi));
                    let sel_col = n
                        .props
                        .selection_color
                        .as_deref()
                        .and_then(Color::parse)
                        .unwrap_or(SELECTION_BG);
                    painter.rect(
                        Rect4 {
                            x: x0,
                            y: inner.y,
                            w: (x1 - x0).max(2.0),
                            h: lh,
                        },
                        2.0,
                        sel_col,
                    );
                }
            }
            if !painter.text_run(&raw, &style, inner, c) {
                if let Some(l) = &b.text {
                    painter.text(l, inner.x, inner.y, c);
                }
            }
            if let Some(pre) = n.props.preedit.as_deref().filter(|p| !p.is_empty()) {
                let ci = n.props.caret.unwrap_or(total_chars).min(total_chars);
                let (x0, x1) = (char_x(ci.saturating_sub(pre.chars().count())), char_x(ci));
                painter.rect(
                    Rect4 {
                        x: x0,
                        y: inner.y + lh - 1.5,
                        w: (x1 - x0).max(style.size * 0.5),
                        h: 1.5,
                    },
                    0.0,
                    c,
                );
            }
            if let Some(ci) = n.props.caret {
                if !n.props.selection.is_some_and(|[a, z]| a != z) {
                    let col = n
                        .props
                        .caret_color
                        .as_deref()
                        .and_then(Color::parse)
                        .unwrap_or(c);
                    painter.rect(
                        Rect4 {
                            x: char_x(ci),
                            y: inner.y + 1.0,
                            w: 1.5,
                            h: (lh - 2.0).max(8.0),
                        },
                        0.0,
                        col,
                    );
                }
            }
        }
        Kind::Image => {
            let img = n
                .props
                .source
                .as_ref()
                .and_then(|src| extra.images.and_then(|i| i.get(src)));
            if let Some(img) = img {
                let clipped = radius > 0.0;
                if clipped {
                    painter.push(r, radius, 1.0);
                }
                match n.props.frames {
                    Some(frames) if frames > 1 => {
                        painter.image_frame(img, r, n.props.frame.unwrap_or(0), frames)
                    }
                    _ => painter.image(img, r),
                }
                if clipped {
                    painter.pop();
                }
            }
        }
        Kind::Meter if n.props.meter.is_some() => {
            let index = n.props.meter.unwrap_or(0) as usize;
            let value = extra.values.get(index).copied().unwrap_or(0.0);
            let fill = n.props.fill.as_deref().and_then(Color::parse);
            painter.push(r, radius, 1.0);
            painter.rect(
                value_bar(&n.props, value, r),
                0.0,
                fill.unwrap_or(METER_YELLOW),
            );
            painter.pop();
        }
        Kind::Meter => {
            let level = n
                .props
                .track
                .and_then(|t| extra.meters.and_then(|m| m.get(&t)))
                .copied()
                .unwrap_or((0.0, 0.0));
            let defaults = [METER_GREEN, METER_YELLOW, METER_RED];
            let colours = match &n.props.meter_colors {
                Some([lo, mid, hi]) => [
                    Color::parse(lo).unwrap_or(defaults[0]),
                    Color::parse(mid).unwrap_or(defaults[1]),
                    Color::parse(hi).unwrap_or(defaults[2]),
                ],
                None => defaults,
            };
            painter.push(r, radius, 1.0);
            meter(r, level, colours, painter);
            painter.pop();
        }
        Kind::Playhead => {
            let x = playhead_x(&n.props, r.x, extra.beats);
            if x >= r.x - 1.0 && x <= r.x + r.w + 1.0 {
                let c = s
                    .color
                    .as_deref()
                    .and_then(Color::parse)
                    .unwrap_or(PLAYHEAD);
                painter.rect(
                    Rect4 {
                        x: x - 1.0,
                        y: r.y,
                        w: 2.0,
                        h: r.h,
                    },
                    0.0,
                    c,
                );
            }
        }
        Kind::Path => {
            if let Some(path) = n
                .props
                .d
                .as_deref()
                .and_then(|d| fitted_path(d, n.props.view_box, r))
            {
                let (shape, scale) = path;
                let fill = n.props.fill.as_deref().and_then(Color::parse);
                let stroke = n
                    .props
                    .stroke
                    .as_deref()
                    .and_then(Color::parse)
                    .map(|c| (n.props.stroke_width.unwrap_or(1.0) * scale, c));
                painter.path(&shape, fill, stroke);
            }
        }
        Kind::View | Kind::Scroll => {
            let clips = n.kind == Kind::Scroll
                || matches!(s.overflow, Some(Overflow::Hidden | Overflow::Scroll));
            if clips {
                painter.push(r, radius, 1.0);
            }
            for k in &n.children {
                node(tree, laid, extra, *k, painter);
            }
            if clips {
                painter.pop();
            }
        }
    }
    let bt = s.border_top_width.or(s.border_width).unwrap_or(0.0);
    let br = s.border_right_width.or(s.border_width).unwrap_or(0.0);
    let bb = s.border_bottom_width.or(s.border_width).unwrap_or(0.0);
    let bl = s.border_left_width.or(s.border_width).unwrap_or(0.0);
    if bt > 0.0 || br > 0.0 || bb > 0.0 || bl > 0.0 {
        let base = s
            .border_color
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            });
        let ct = s
            .border_top_color
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(base);
        let cr = s
            .border_right_color
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(base);
        let cb = s
            .border_bottom_color
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(base);
        let cl = s
            .border_left_color
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(base);
        if bt == br && br == bb && bb == bl && ct == cr && cr == cb && cb == cl {
            let half = bt / 2.0;
            let inner = Rect4 {
                x: r.x + half,
                y: r.y + half,
                w: (r.w - bt).max(0.0),
                h: (r.h - bt).max(0.0),
            };
            painter.stroke(inner, (radius - half).max(0.0), bt, ct);
        } else {
            if bt > 0.0 {
                painter.rect(
                    Rect4 {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: bt,
                    },
                    0.0,
                    ct,
                );
            }
            if bb > 0.0 {
                painter.rect(
                    Rect4 {
                        x: r.x,
                        y: r.y + r.h - bb,
                        w: r.w,
                        h: bb,
                    },
                    0.0,
                    cb,
                );
            }
            if bl > 0.0 {
                painter.rect(
                    Rect4 {
                        x: r.x,
                        y: r.y,
                        w: bl,
                        h: r.h,
                    },
                    0.0,
                    cl,
                );
            }
            if br > 0.0 {
                painter.rect(
                    Rect4 {
                        x: r.x + r.w - br,
                        y: r.y,
                        w: br,
                        h: r.h,
                    },
                    0.0,
                    cr,
                );
            }
        }
    }
    if extra.focus == Some(id) {
        let ring = Rect4 {
            x: r.x - 2.0,
            y: r.y - 2.0,
            w: r.w + 4.0,
            h: r.h + 4.0,
        };
        painter.stroke(ring, radius + 2.0, 2.0, FOCUS);
    }
    if transformed {
        painter.pop_transform();
    }
    if faded {
        painter.pop();
    }
}

/// The ends of a CSS linear gradient at `angle` degrees across `r`: the
/// line through the centre long enough that its perpendiculars through
/// the ends touch the far corners.
pub fn gradient_line(r: Rect4, angle: f32) -> ((f32, f32), (f32, f32)) {
    let (sin, cos) = angle.to_radians().sin_cos();
    let half = (r.w * sin.abs() + r.h * cos.abs()) / 2.0;
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    // 0 degrees points up (towards -y), 90 to the right.
    let (dx, dy) = (sin * half, -cos * half);
    ((cx - dx, cy - dy), (cx + dx, cy + dy))
}

/// SVG path data fitted into `r` from its view box (default 0 0 24 24),
/// scaled evenly and centred as SVG does by default; with the scale, for
/// stroke widths. None when the data does not parse.
pub fn fitted_path(d: &str, view_box: Option<[f32; 4]>, r: Rect4) -> Option<(BezPath, f32)> {
    let mut path = BezPath::from_svg(d).ok()?;
    let [vx, vy, vw, vh] = view_box.unwrap_or([0.0, 0.0, 24.0, 24.0]);
    if vw <= 0.0 || vh <= 0.0 {
        return None;
    }
    let scale = (r.w / vw).min(r.h / vh);
    let x = r.x + (r.w - vw * scale) / 2.0 - vx * scale;
    let y = r.y + (r.h - vh * scale) / 2.0 - vy * scale;
    path.apply_affine(
        Affine::translate((f64::from(x), f64::from(y))) * Affine::scale(f64::from(scale)),
    );
    Some((path, scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_parse() {
        assert_eq!(
            Color::parse("#ff0080"),
            Some(Color {
                r: 255,
                g: 0,
                b: 128,
                a: 255
            })
        );
        assert_eq!(Color::parse("#ff008040").map(|c| c.a), Some(64));
        assert_eq!(Color::parse("#f08").map(|c| (c.r, c.b)), Some((255, 136)));
        assert_eq!(
            Color::parse("rgba(10, 20, 30, 0.5)").map(|c| (c.r, c.a)),
            Some((10, 128))
        );
        assert_eq!(Color::parse("transparent").map(|c| c.a), Some(0));
        assert_eq!(Color::parse("chartreuse"), None);
    }

    #[test]
    fn meter_scale_is_minus_60_to_plus_6_db() {
        assert_eq!(meter_fraction(0.0), 0.0);
        assert!((meter_fraction(1.0) - 60.0 / 66.0).abs() < 1e-6, "0 dB");
        assert!((meter_fraction(0.001) - 0.0).abs() < 1e-6, "-60 dB");
        assert_eq!(meter_fraction(4.0), 1.0, "clipped at +6 dB");
    }

    #[derive(Default)]
    struct Spy {
        rects: Vec<(Rect4, Color)>,
        strokes: Vec<(Rect4, f32, Color)>,
    }

    impl Painter for Spy {
        fn rect(&mut self, r: Rect4, _radius: f32, color: Color) {
            self.rects.push((r, color));
        }
        fn stroke(&mut self, r: Rect4, _radius: f32, width: f32, color: Color) {
            self.strokes.push((r, width, color));
        }
        fn text(&mut self, _layout: &Layout<()>, _x: f32, _y: f32, _color: Color) {}
        fn image(&mut self, _image: &ImageData, _r: Rect4) {}
        fn push(&mut self, _clip: Rect4, _radius: f32, _opacity: f32) {}
        fn pop(&mut self) {}
    }

    #[test]
    fn a_plugin_meter_fills_its_range_from_its_edge() {
        let mut tree = Tree::default();
        tree.apply_json(
            r##"[
              {"op":"create","id":1,"kind":"meter","style":{"width":10,"height":100},"props":{"meter":1,"range":[0,20],"from":"top","fill":"#112233"}},
              {"op":"append","parent":0,"child":1},
              {"op":"create","id":2,"kind":"meter","style":{"width":200,"height":4},"props":{"meter":0,"range":[-10,10],"fill":"#445566"}},
              {"op":"append","parent":0,"child":2},
              {"op":"create","id":3,"kind":"meter","style":{"width":10,"height":50},"props":{"meter":9,"range":[1,1],"fill":"#778899"}},
              {"op":"append","parent":0,"child":3}
            ]"##,
        )
        .unwrap();
        let mut text = crate::ui::layout::Text::default();
        let laid = crate::ui::layout::layout(&tree, &mut text, 200.0, 200.0, 1.0);
        let mut spy = Spy::default();
        let extra = Paint {
            values: &[5.0, 5.0],
            ..Default::default()
        };
        paint_with(&tree, &laid, &extra, &mut spy);
        let bar = |color: &str| {
            let c = Color::parse(color).unwrap();
            spy.rects.iter().find(|(_, x)| *x == c).unwrap().0
        };
        let (gain, wide, unknown) = (bar("#112233"), bar("#445566"), bar("#778899"));
        assert_eq!((gain.y, gain.h, gain.w), (0.0, 25.0, 10.0), "from the top");
        assert_eq!((wide.x, wide.w), (0.0, 150.0), "from the left");
        assert_eq!(unknown.h, 0.0, "no such meter, no range");
    }

    #[test]
    fn per_side_borders_and_custom_meter_colors() {
        let mut tree = Tree::default();
        tree.apply_json(
            r##"[
              {"op":"create","id":1,"kind":"view","style":{"width":100,"height":40,"borderBottomWidth":2,"borderBottomColor":"#ff0000","borderRightWidth":1,"borderColor":"#0000ff"}},
              {"op":"append","parent":0,"child":1},
              {"op":"create","id":2,"kind":"meter","style":{"width":10,"height":100},"props":{"track":7,"meterColors":["#112233","#445566","#778899"]}},
              {"op":"append","parent":0,"child":2}
            ]"##,
        )
        .unwrap();
        let mut text = crate::ui::layout::Text::default();
        let laid = crate::ui::layout::layout(&tree, &mut text, 200.0, 200.0, 1.0);
        let mut meters = HashMap::new();
        meters.insert(7u64, (1.0f32, 1.0f32));
        let mut spy = Spy::default();
        paint_with(
            &tree,
            &laid,
            &Paint {
                meters: Some(&meters),
                ..Default::default()
            },
            &mut spy,
        );
        assert!(
            spy.strokes.is_empty(),
            "non-uniform borders paint per-side rects"
        );
        assert!(spy
            .rects
            .iter()
            .any(|(r, c)| r.h == 2.0 && r.w == 100.0 && *c == Color::parse("#ff0000").unwrap()));
        assert!(spy
            .rects
            .iter()
            .any(|(r, c)| r.w == 1.0 && r.h == 40.0 && *c == Color::parse("#0000ff").unwrap()));
        assert!(spy
            .rects
            .iter()
            .any(|(_, c)| *c == Color::parse("#112233").unwrap()));
        assert!(spy
            .rects
            .iter()
            .any(|(_, c)| *c == Color::parse("#445566").unwrap()));
        assert!(spy
            .rects
            .iter()
            .any(|(_, c)| *c == Color::parse("#778899").unwrap()));
    }
}

#[cfg(test)]
mod effects {
    use super::*;

    #[derive(Default)]
    struct Spy {
        calls: Vec<String>,
    }

    impl Painter for Spy {
        fn rect(&mut self, _r: Rect4, _radius: f32, _color: Color) {
            self.calls.push("rect".into());
        }
        fn stroke(&mut self, _r: Rect4, _radius: f32, _width: f32, _color: Color) {}
        fn text(&mut self, _layout: &Layout<()>, _x: f32, _y: f32, _color: Color) {}
        fn image(&mut self, _image: &ImageData, _r: Rect4) {}
        fn push(&mut self, _clip: Rect4, _radius: f32, _opacity: f32) {}
        fn pop(&mut self) {}
        fn shadow(&mut self, r: Rect4, radius: f32, blur: f32, _color: Color) {
            if r.w == 100.0 && r.h == 40.0 {
                self.calls.push(format!("shadow {} {} {blur}", r.x, r.y));
            } else {
                self.calls.push(format!(
                    "shadow {} {} {} {} r{radius} {blur}",
                    r.x, r.y, r.w, r.h
                ));
            }
        }
        fn gradient(
            &mut self,
            _r: Rect4,
            _radius: f32,
            from: (f32, f32),
            to: (f32, f32),
            stops: &[Color],
        ) {
            self.calls.push(format!(
                "gradient ({:.0}, {:.0}) ({:.0}, {:.0}) {}",
                from.0,
                from.1,
                to.0,
                to.1,
                stops.len()
            ));
        }
        fn path(&mut self, path: &BezPath, fill: Option<Color>, stroke: Option<(f32, Color)>) {
            let b = vello::kurbo::Shape::bounding_box(path);
            self.calls.push(format!(
                "path {} {} {} {} {} {:?}",
                b.x0,
                b.y0,
                b.x1,
                b.y1,
                fill.is_some(),
                stroke.map(|s| s.0)
            ));
        }
        fn push_transform(&mut self, c: [f64; 6]) {
            self.calls
                .push(format!("transform {:.0} {:.0}", c[4], c[5]));
        }
        fn pop_transform(&mut self) {
            self.calls.push("untransform".into());
        }
    }

    #[test]
    fn shadows_gradients_paths_and_transforms_reach_the_painter_in_order() {
        let mut tree = Tree::default();
        tree.apply_json(
            r##"[
              {"op":"create","id":1,"kind":"view","style":{"width":100,"height":40,
                "boxShadow":{"x":0,"y":4,"blur":6,"color":"#0000001a"},
                "backgroundColor":"#ffffff",
                "backgroundGradient":{"angle":90,"stops":["#ff0000","#0000ff"]},
                "transform":{"rotate":180}}},
              {"op":"append","parent":0,"child":1},
              {"op":"create","id":2,"kind":"path","style":{"width":48,"height":24},
                "props":{"d":"M0 0 L24 24","viewBox":[0,0,24,24],"stroke":"#000","strokeWidth":2}},
              {"op":"append","parent":0,"child":2}
            ]"##,
        )
        .unwrap();
        let mut text = crate::ui::layout::Text::default();
        let laid = crate::ui::layout::layout(&tree, &mut text, 200.0, 200.0, 1.0);
        let mut spy = Spy::default();
        paint(&tree, &laid, &mut spy);
        // Rotating 180 degrees about (50, 20) maps the origin to (100, 40).
        assert_eq!(
            spy.calls,
            [
                "transform 100 40",
                "shadow 0 4 6",
                "rect",
                "gradient (0, 20) (100, 20) 2",
                "untransform",
                // Fitted evenly (24 high) and centred in the 48-wide box.
                "path 12 40 36 64 false Some(2.0)",
            ]
        );
    }

    #[test]
    fn a_spread_grows_the_shadow_like_a_ring() {
        let mut tree = Tree::default();
        tree.apply_json(
            r##"[
              {"op":"create","id":1,"kind":"view","style":{"width":50,"height":20,"borderRadius":4,
                "boxShadow":{"x":0,"y":0,"blur":0,"spread":2,"color":"#1f45c4"}}},
              {"op":"append","parent":0,"child":1}
            ]"##,
        )
        .unwrap();
        let mut text = crate::ui::layout::Text::default();
        let laid = crate::ui::layout::layout(&tree, &mut text, 200.0, 200.0, 1.0);
        let mut spy = Spy::default();
        paint(&tree, &laid, &mut spy);
        assert_eq!(spy.calls, ["shadow -2 -2 54 24 r6 0"]);
    }

    #[test]
    fn gradient_lines_follow_css_angles() {
        let r = Rect4 {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 50.0,
        };
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        let (from, to) = gradient_line(r, 0.0);
        assert!(
            close(from, (50.0, 50.0)) && close(to, (50.0, 0.0)),
            "to top"
        );
        let (from, to) = gradient_line(r, 180.0);
        assert!(
            close(from, (50.0, 0.0)) && close(to, (50.0, 50.0)),
            "to bottom"
        );
        let (from, to) = gradient_line(r, 270.0);
        assert!(
            close(from, (100.0, 25.0)) && close(to, (0.0, 25.0)),
            "to left"
        );
    }

    #[test]
    fn bad_path_data_draws_nothing() {
        let r = Rect4 {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        };
        assert!(fitted_path("M 0 0 Q", None, r).is_none());
        assert!(fitted_path("M0 0 L1 1", Some([0.0, 0.0, 0.0, 1.0]), r).is_none());
    }
}
