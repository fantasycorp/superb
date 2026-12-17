//! Painting behind a small interface: [`Painter`] is all the renderer
//! needs (rounded rectangles, strokes, shaped text, images and layers for
//! clipping and opacity), so a skia backend could replace [`VelloPainter`]
//! without touching layout or the tree.

use crate::layout::{Laid, Rect4};
use crate::tree::{Kind, Overflow, Tree};
use parley::{Layout, PositionedLayoutItem};
use std::collections::HashMap;
use vello::kurbo::{Affine, RoundedRect, Stroke};
use vello::peniko::{Color as VColor, Fill, ImageBrush, ImageData, Mix};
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
    /// An image scaled into `r`.
    fn image(&mut self, image: &ImageData, r: Rect4);
    /// Starts a layer: what follows is clipped to `clip` (rounded by
    /// `radius`) and composited at `opacity`.
    fn push(&mut self, clip: Rect4, radius: f32, opacity: f32);
    /// Ends the last layer.
    fn pop(&mut self);
}

/// The vello backend: records into a [`Scene`] at a scale factor.
pub struct VelloPainter {
    /// The scene drawn so far.
    pub scene: Scene,
    scale: Affine,
}

impl VelloPainter {
    /// An empty scene at `scale` physical pixels per logical one.
    pub fn new(scale: f64) -> Self {
        VelloPainter {
            scene: Scene::new(),
            scale: Affine::scale(scale),
        }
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
            self.scale,
            vcolor(color),
            None,
            &rounded(r, radius),
        );
    }

    fn stroke(&mut self, r: Rect4, radius: f32, width: f32, color: Color) {
        self.scene.stroke(
            &Stroke::new(f64::from(width)),
            self.scale,
            vcolor(color),
            None,
            &rounded(r, radius),
        );
    }

    fn text(&mut self, layout: &Layout<()>, x: f32, y: f32, color: Color) {
        let at = self.scale * Affine::translate((f64::from(x), f64::from(y)));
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
            .draw_image(&ImageBrush::new(image.clone()), self.scale * fit);
    }

    fn push(&mut self, clip: Rect4, radius: f32, opacity: f32) {
        self.scene.push_layer(
            Fill::NonZero,
            Mix::Normal,
            opacity,
            self.scale,
            &rounded(clip, radius),
        );
    }

    fn pop(&mut self) {
        self.scene.pop_layer();
    }
}

/// Everything but the tree that painting reads.
#[derive(Default)]
pub struct Paint<'a> {
    /// The node with keyboard focus, which gets a ring.
    pub focus: Option<u32>,
    /// Decoded images by source.
    pub images: Option<&'a HashMap<String, ImageData>>,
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
    if let Some(bg) = s.background_color.as_deref().and_then(Color::parse) {
        painter.rect(r, radius, bg);
    }
    match n.kind {
        Kind::Text => {
            if let Some(l) = &b.text {
                let c = s.color.as_deref().and_then(Color::parse).unwrap_or(TEXT);
                painter.text(l, b.x + b.inset.0, b.y + b.inset.1, c);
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
                painter.image(img, r);
                if clipped {
                    painter.pop();
                }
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
    let border = s.border_width.unwrap_or(0.0);
    if border > 0.0 {
        let c = s
            .border_color
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            });
        let half = border / 2.0;
        let inner = Rect4 {
            x: r.x + half,
            y: r.y + half,
            w: (r.w - border).max(0.0),
            h: (r.h - border).max(0.0),
        };
        painter.stroke(inner, (radius - half).max(0.0), border, c);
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
    if faded {
        painter.pop();
    }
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
}
