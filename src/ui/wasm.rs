//! Browser target (`wasm` feature): paints a [`Screen`] onto an HTML
//! `<canvas>` through [`web_sys::CanvasRenderingContext2d`] and exposes
//! [`BrowserScreen`] to `@fantasycorp/superb` via `wasm-bindgen`.
//!
//! React runs natively in the browser's JS engine (no Hermes needed); this
//! module handles tree mutations, taffy flexbox layout, pointer/wheel/keyboard
//! hit-testing, high-rate meter/playhead updates, and HiDPI canvas painting.

use crate::ui::layout::{Rect4, TextStyle};
use crate::ui::paint::{Color, Painter};
use crate::ui::screen::{HighRate, Mods, Screen, UiEvent};
use crate::ui::tree::TextAlign;
use parley::Layout;
use vello::kurbo::{BezPath, PathEl};
use vello::peniko::ImageData;
use wasm_bindgen::prelude::*;
use wasm_bindgen::Clamped;
use web_sys::CanvasRenderingContext2d;

fn css_color(c: Color) -> String {
    if c.a == 255 {
        format!("rgb({},{},{})", c.r, c.g, c.b)
    } else {
        format!(
            "rgba({},{},{},{:.4})",
            c.r,
            c.g,
            c.b,
            f32::from(c.a) / 255.0
        )
    }
}

fn css_font(style: &TextStyle) -> String {
    let italic = if style.italic { "italic " } else { "" };
    let weight = style.weight.round() as u32;
    let family = match style.family.as_deref() {
        Some("monospace") => "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace",
        Some(f) if !f.is_empty() => f,
        _ => "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    };
    format!("{italic}{weight} {:.2}px {family}", style.size)
}

fn trace_rounded_rect(ctx: &CanvasRenderingContext2d, r: Rect4, radius: f32) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let rad = radius.clamp(0.0, (r.w * 0.5).min(r.h * 0.5));
    let (x, y, w, h) = (
        f64::from(r.x),
        f64::from(r.y),
        f64::from(r.w),
        f64::from(r.h),
    );
    let rad = f64::from(rad);
    ctx.begin_path();
    if rad <= 0.01 {
        ctx.rect(x, y, w, h);
        return;
    }
    ctx.move_to(x + rad, y);
    ctx.line_to(x + w - rad, y);
    let _ = ctx.arc(x + w - rad, y + rad, rad, -FRAC_PI_2, 0.0);
    ctx.line_to(x + w, y + h - rad);
    let _ = ctx.arc(x + w - rad, y + h - rad, rad, 0.0, FRAC_PI_2);
    ctx.line_to(x + rad, y + h);
    let _ = ctx.arc(x + rad, y + h - rad, rad, FRAC_PI_2, PI);
    ctx.line_to(x, y + rad);
    let _ = ctx.arc(x + rad, y + rad, rad, PI, PI + FRAC_PI_2);
    ctx.close_path();
}

fn wrap_lines(ctx: &CanvasRenderingContext2d, text: &str, max_width: Option<f32>) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let Some(mw) = max_width.filter(|w| *w > 0.0) else {
            lines.push(para.to_string());
            continue;
        };
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let candidate = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            let w = ctx
                .measure_text(&candidate)
                .map(|m| m.width() as f32)
                .unwrap_or(0.0);
            if !cur.is_empty() && w > mw + 0.5 {
                lines.push(std::mem::take(&mut cur));
                cur.push_str(word);
            } else {
                cur = candidate;
            }
        }
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn measure_on_canvas(
    ctx: &CanvasRenderingContext2d,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, 0.0);
    }
    ctx.set_font(&css_font(style));
    let lh = style.line_height.unwrap_or(style.size * 1.25);
    let lines = wrap_lines(ctx, text, max_width);
    let mut max_w = 0.0f32;
    for line in &lines {
        let base = ctx
            .measure_text(line)
            .map(|m| m.width() as f32)
            .unwrap_or(0.0);
        let extra = if style.letter_spacing != 0.0 && line.chars().count() > 1 {
            (line.chars().count() - 1) as f32 * style.letter_spacing
        } else {
            0.0
        };
        max_w = max_w.max(base + extra);
    }
    (max_w, lines.len() as f32 * lh)
}

/// Paints [`crate::ui::Tree`] primitives onto an HTML `<canvas>` 2D context.
pub struct Canvas2dPainter<'a> {
    ctx: &'a CanvasRenderingContext2d,
    alpha_stack: Vec<f64>,
}

impl<'a> Canvas2dPainter<'a> {
    /// Creates a painter targeting `ctx` (caller sets HiDPI transform beforehand).
    pub fn new(ctx: &'a CanvasRenderingContext2d) -> Self {
        Self {
            ctx,
            alpha_stack: vec![1.0],
        }
    }
}

impl Painter for Canvas2dPainter<'_> {
    fn rect(&mut self, r: Rect4, radius: f32, color: Color) {
        if r.w <= 0.0 || r.h <= 0.0 || color.a == 0 {
            return;
        }
        trace_rounded_rect(self.ctx, r, radius);
        self.ctx.set_fill_style_str(&css_color(color));
        self.ctx.fill();
    }

    fn stroke(&mut self, r: Rect4, radius: f32, width: f32, color: Color) {
        if r.w <= 0.0 || r.h <= 0.0 || width <= 0.0 || color.a == 0 {
            return;
        }
        trace_rounded_rect(self.ctx, r, radius);
        self.ctx.set_stroke_style_str(&css_color(color));
        self.ctx.set_line_width(f64::from(width));
        self.ctx.stroke();
    }

    fn text(&mut self, _layout: &Layout<()>, _x: f32, _y: f32, _color: Color) {
        // Handled natively via `text_run`.
    }

    fn text_run(&mut self, text: &str, style: &TextStyle, r: Rect4, color: Color) -> bool {
        if text.is_empty() || color.a == 0 {
            return true;
        }
        self.ctx.set_font(&css_font(style));
        self.ctx.set_fill_style_str(&css_color(color));
        self.ctx.set_text_baseline("top");
        let (align_str, anchor_x) = match style.align {
            TextAlign::Center => ("center", r.x + r.w * 0.5),
            TextAlign::Right => ("right", r.x + r.w),
            TextAlign::Auto | TextAlign::Left => ("left", r.x),
        };
        self.ctx.set_text_align(align_str);

        let lh = style.line_height.unwrap_or(style.size * 1.25);
        let top_pad = ((lh - style.size) * 0.5).max(0.0);
        let lines = wrap_lines(self.ctx, text, (r.w > 0.0).then_some(r.w));
        for (i, line) in lines.iter().enumerate() {
            let y = f64::from(r.y + top_pad + i as f32 * lh);
            let _ = self.ctx.fill_text(line, f64::from(anchor_x), y);
        }
        true
    }

    fn image(&mut self, image: &ImageData, r: Rect4) {
        if image.width == 0 || image.height == 0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let bytes = image.data.data();
        if let Ok(data) = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            Clamped(bytes),
            image.width,
            image.height,
        ) {
            let _ = self
                .ctx
                .put_image_data(&data, f64::from(r.x), f64::from(r.y));
        }
    }

    fn push(&mut self, clip: Rect4, radius: f32, opacity: f32) {
        self.ctx.save();
        if clip.w < 1.0e5 && clip.h < 1.0e5 {
            trace_rounded_rect(self.ctx, clip, radius);
            self.ctx.clip();
        }
        let prev = *self.alpha_stack.last().unwrap_or(&1.0);
        let next = (prev * f64::from(opacity)).clamp(0.0, 1.0);
        self.alpha_stack.push(next);
        self.ctx.set_global_alpha(next);
    }

    fn pop(&mut self) {
        self.ctx.restore();
        if self.alpha_stack.len() > 1 {
            self.alpha_stack.pop();
        }
    }

    fn shadow(&mut self, r: Rect4, radius: f32, blur: f32, color: Color) {
        if r.w <= 0.0 || r.h <= 0.0 || color.a == 0 {
            return;
        }
        // Canvas draws a shadow only under a shape: draw the shape far off
        // to the left and offset its shadow back under the box. Shadow
        // offsets ignore the transform, so they are in device pixels.
        let away = 1.0e4;
        let device = self.ctx.get_transform().map(|m| m.a()).unwrap_or(1.0);
        self.ctx.save();
        self.ctx.set_shadow_color(&css_color(color));
        self.ctx.set_shadow_blur(f64::from(blur) * device);
        self.ctx.set_shadow_offset_x(away * device);
        trace_rounded_rect(
            self.ctx,
            Rect4 {
                x: r.x - away as f32,
                ..r
            },
            radius,
        );
        self.ctx.set_fill_style_str("#000");
        self.ctx.fill();
        self.ctx.restore();
    }

    fn gradient(
        &mut self,
        r: Rect4,
        radius: f32,
        from: (f32, f32),
        to: (f32, f32),
        stops: &[Color],
    ) {
        if r.w <= 0.0 || r.h <= 0.0 || stops.is_empty() {
            return;
        }
        let g = self.ctx.create_linear_gradient(
            f64::from(from.0),
            f64::from(from.1),
            f64::from(to.0),
            f64::from(to.1),
        );
        let last = (stops.len() - 1).max(1) as f32;
        for (i, c) in stops.iter().enumerate() {
            let _ = g.add_color_stop(i as f32 / last, &css_color(*c));
        }
        trace_rounded_rect(self.ctx, r, radius);
        self.ctx.set_fill_style_canvas_gradient(&g);
        self.ctx.fill();
    }

    fn path(&mut self, path: &BezPath, fill: Option<Color>, stroke: Option<(f32, Color)>) {
        self.ctx.begin_path();
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => self.ctx.move_to(p.x, p.y),
                PathEl::LineTo(p) => self.ctx.line_to(p.x, p.y),
                PathEl::QuadTo(a, p) => self.ctx.quadratic_curve_to(a.x, a.y, p.x, p.y),
                PathEl::CurveTo(a, b, p) => self.ctx.bezier_curve_to(a.x, a.y, b.x, b.y, p.x, p.y),
                PathEl::ClosePath => self.ctx.close_path(),
            }
        }
        if let Some(c) = fill {
            self.ctx.set_fill_style_str(&css_color(c));
            self.ctx.fill();
        }
        if let Some((width, c)) = stroke {
            self.ctx.set_stroke_style_str(&css_color(c));
            self.ctx.set_line_width(f64::from(width));
            self.ctx.stroke();
        }
    }

    fn image_frame(&mut self, image: &ImageData, r: Rect4, frame: u32, frames: u32) {
        // put_image_data draws unscaled: the frame lands at its own size.
        let frames = frames.max(1);
        let height = image.height / frames;
        if image.width == 0 || height == 0 {
            return;
        }
        let top = height * frame.min(frames - 1);
        if let Ok(data) = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            Clamped(image.data.data()),
            image.width,
            image.height,
        ) {
            let _ = self
                .ctx
                .put_image_data_with_dirty_x_and_dirty_y_and_dirty_width_and_dirty_height(
                    &data,
                    f64::from(r.x),
                    f64::from(r.y) - f64::from(top),
                    0.0,
                    f64::from(top),
                    f64::from(image.width),
                    f64::from(height),
                );
        }
    }

    fn push_transform(&mut self, [a, b, c, d, e, f]: [f64; 6]) {
        self.ctx.save();
        let _ = self.ctx.transform(a, b, c, d, e, f);
    }

    fn pop_transform(&mut self) {
        self.ctx.restore();
    }
}

fn events_json(events: &[UiEvent]) -> String {
    serde_json::to_string(events).unwrap_or_else(|_| "[]".to_string())
}

/// A `@fantasycorp/superb` screen running in the browser via WASM + HTML `<canvas>`.
#[wasm_bindgen]
pub struct BrowserScreen {
    screen: Screen,
    size: (f32, f32, f64),
}

#[wasm_bindgen]
impl BrowserScreen {
    /// Creates an empty screen. Call [`BrowserScreen::attach`] with the canvas
    /// 2D context for exact browser font measurement before the first layout.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            screen: Screen::default(),
            size: (0.0, 0.0, 1.0),
        }
    }

    /// Attaches a canvas 2D context for exact browser text measurement.
    pub fn attach(&mut self, ctx: CanvasRenderingContext2d) {
        self.screen
            .text
            .set_measurer(move |text, style, max_w| measure_on_canvas(&ctx, text, style, max_w));
    }

    /// Applies a JSON array of reconciler [`crate::ui::Op`]s.
    pub fn commit(&mut self, ops_json: &str) -> Result<(), JsValue> {
        self.screen
            .commit(ops_json)
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Sets the logical viewport size and device pixel ratio
    /// (`window.devicePixelRatio`). Returns the events for the content as
    /// JSON: a `resize` when the size changed.
    pub fn resize(&mut self, width: f32, height: f32, dpr: f64) -> String {
        let dpr = dpr.max(1.0);
        self.size = (width, height, dpr);
        events_json(&self.screen.resize(width, height, dpr))
    }

    /// Feeds a high-rate frame (meters + playhead) without touching React.
    /// `meters_flat` is `[trackId, left, right, ...]`. Returns `true` while
    /// playback or meter falloff is still moving.
    pub fn high_rate(&mut self, playing: bool, beats: f64, meters_flat: &[f64], dt: f32) -> bool {
        let mut meters = Vec::with_capacity(meters_flat.len() / 3);
        for chunk in meters_flat.as_chunks::<3>().0 {
            meters.push((chunk[0] as u64, chunk[1] as f32, chunk[2] as f32));
        }
        self.screen.high_rate(
            &HighRate {
                playing,
                beats,
                meters,
                values: Vec::new(),
            },
            dt,
        )
    }

    /// Whether a commit, resize, scroll, or high-rate frame requires a paint.
    pub fn needs_redraw(&self) -> bool {
        self.screen.needs_redraw()
    }

    /// Number of painted frames.
    pub fn paints(&self) -> u32 {
        self.screen.paints() as u32
    }

    /// Currently focused node id, if any.
    pub fn focus(&self) -> Option<u32> {
        self.screen.focus()
    }

    /// Paints the current tree onto `ctx` at the configured logical size and DPR.
    pub fn paint(&mut self, ctx: &CanvasRenderingContext2d) {
        let (w, h, dpr) = self.size;
        let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        ctx.clear_rect(0.0, 0.0, f64::from(w), f64::from(h));
        let mut painter = Canvas2dPainter::new(ctx);
        self.screen.paint_with(&mut painter);
    }

    /// Updates the modifier keys attached to subsequent events.
    pub fn set_mods(&mut self, shift: bool, ctrl: bool, alt: bool, meta: bool) {
        self.screen.set_mods(Mods {
            shift,
            ctrl,
            alt,
            meta,
        });
    }

    /// Routes a pointer move (logical pixels) and returns JSON `UiEvent[]`.
    pub fn pointer_move(&mut self, x: f32, y: f32) -> String {
        events_json(&self.screen.pointer_move(x, y))
    }

    /// Routes a pointer down (`0` left, `1` middle, `2` right) and returns JSON `UiEvent[]`.
    pub fn pointer_down(&mut self, button: u8) -> String {
        events_json(&self.screen.pointer_down(button))
    }

    /// Routes a pointer up and returns JSON `UiEvent[]`.
    pub fn pointer_up(&mut self, button: u8) -> String {
        events_json(&self.screen.pointer_up(button))
    }

    /// Routes a pointer leave and returns JSON `UiEvent[]`.
    pub fn pointer_leave(&mut self) -> String {
        events_json(&self.screen.pointer_leave())
    }

    /// Routes a scroll wheel delta (logical pixels) and returns JSON `UiEvent[]`.
    pub fn wheel(&mut self, dx: f32, dy: f32) -> String {
        events_json(&self.screen.wheel(dx, dy))
    }

    /// Routes a key press/release and returns JSON `UiEvent[]`.
    pub fn key(&mut self, down: bool, key: &str, code: &str, repeat: bool) -> String {
        events_json(&self.screen.key(down, key, code, repeat))
    }

    /// Routes an IME compositionstart event.
    pub fn composition_start(&mut self) -> String {
        events_json(&self.screen.composition_start())
    }

    /// Routes an IME compositionupdate event.
    pub fn composition_update(&mut self, text: &str) -> String {
        events_json(&self.screen.composition_update(text))
    }

    /// Routes an IME compositionend event.
    pub fn composition_end(&mut self, text: &str) -> String {
        events_json(&self.screen.composition_end(text))
    }

    /// Routes a clipboard paste event.
    pub fn paste(&mut self, text: &str) -> String {
        events_json(&self.screen.paste(text))
    }
}

impl Default for BrowserScreen {
    fn default() -> Self {
        Self::new()
    }
}
