//! Painting behind a small interface: [`Painter`] is all the renderer
//! needs (rounded rectangles and shaped text), so a skia backend could
//! replace [`VelloPainter`] without touching layout or the tree.

use crate::layout::Laid;
use crate::tree::{Kind, Tree};
use parley::{Layout, PositionedLayoutItem};
use vello::kurbo::{Affine, RoundedRect};
use vello::peniko::{Color as VColor, Fill};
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
    /// `#rrggbb` or `#rrggbbaa`.
    pub fn parse(s: &str) -> Option<Color> {
        let h = s.strip_prefix('#')?;
        let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
        match h.len() {
            6 => Some(Color {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: 255,
            }),
            8 => Some(Color {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: byte(6)?,
            }),
            _ => None,
        }
    }
}

/// What a backend draws.
pub trait Painter {
    /// A filled rectangle with rounded corners, logical pixels.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color);
    /// Shaped text with its top-left at `(x, y)`.
    fn text(&mut self, layout: &Layout<()>, x: f32, y: f32, color: Color);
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

impl Painter for VelloPainter {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
        let r = RoundedRect::new(
            f64::from(x),
            f64::from(y),
            f64::from(x + w),
            f64::from(y + h),
            f64::from(radius),
        );
        self.scene
            .fill(Fill::NonZero, self.scale, vcolor(color), None, &r);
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
}

/// Paints every placed node, parents first.
pub fn paint(tree: &Tree, laid: &Laid, painter: &mut impl Painter) {
    for b in &laid.boxes {
        let Some(node) = tree.node(b.id) else {
            continue;
        };
        match node.kind {
            Kind::View => {
                if let Some(bg) = node.style.background.as_deref().and_then(Color::parse) {
                    painter.rect(b.x, b.y, b.w, b.h, node.style.radius, bg);
                }
            }
            Kind::Text => {
                if let Some(l) = &b.text {
                    let c = node
                        .style
                        .color
                        .as_deref()
                        .and_then(Color::parse)
                        .unwrap_or(Color {
                            r: 224,
                            g: 227,
                            b: 234,
                            a: 255,
                        });
                    painter.text(l, b.x, b.y, c);
                }
            }
        }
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
        assert_eq!(Color::parse("red"), None);
    }
}
