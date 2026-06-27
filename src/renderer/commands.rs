use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use ruffle_render::commands::{Command, CommandList, RenderBlendMode};
use ruffle_render::matrix::Matrix;
use ruffle_core::swf::BlendMode;
use tiny_skia::{
    BlendMode as SkiaBlend, FilterQuality, LinearGradient, Mask, MaskType, Paint, Pattern,
    Pixmap, PixmapPaint, Point, RadialGradient, SpreadMode, Transform,
};

use super::{TuiBitmapHandle, TuiShapeHandle};
use crate::renderer::shapes::{DrawMode, DrawStyle, PreparedDraw, PreparedShape, GRADIENT_SIZE};

// ─── Public entry point ───────────────────────────────────────────────────────

pub fn process_commands(
    commands: &CommandList,
    pixmap: &mut Pixmap,
    shapes: &HashMap<u64, Arc<PreparedShape>>,
    bitmaps: &HashMap<u64, Arc<Pixmap>>,
) {
    process_inner(&commands.commands, pixmap, shapes, bitmaps, Transform::identity(), None);
}

// ─── Inner dispatch ───────────────────────────────────────────────────────────

fn process_inner(
    commands: &[Command],
    pixmap: &mut Pixmap,
    shapes: &HashMap<u64, Arc<PreparedShape>>,
    bitmaps: &HashMap<u64, Arc<Pixmap>>,
    parent_ts: Transform,
    clip: Option<&Mask>,
) {
    let mut i = 0;
    while i < commands.len() {
        match &commands[i] {
            Command::PushMask => {
                // Flat mask sequence: PushMask … ActivateMask … DeactivateMask … PopMask
                // Commands between PushMask and ActivateMask form the mask geometry.
                // Commands between ActivateMask and DeactivateMask are drawn with the mask applied.
                // Commands between DeactivateMask and PopMask are stencil-restore draws (GPU only) — skip.
                if let Some((activate, deactivate, pop)) = find_mask_terminators(commands, i + 1) {
                    let mask_cmds = &commands[i + 1..activate];
                    let maskee_cmds = &commands[activate + 1..deactivate];

                    if let Some(mut mask_pix) = Pixmap::new(pixmap.width(), pixmap.height()) {
                        process_inner(mask_cmds, &mut mask_pix, shapes, bitmaps, parent_ts, None);
                        let skia_mask = Mask::from_pixmap(mask_pix.as_ref(), MaskType::Alpha);
                        process_inner(maskee_cmds, pixmap, shapes, bitmaps, parent_ts, Some(&skia_mask));
                    }
                    i = pop + 1;
                    continue;
                }
                i += 1;
            }

            // These are consumed in the PushMask branch above; reaching them standalone is a no-op.
            Command::ActivateMask | Command::DeactivateMask | Command::PopMask => {
                i += 1;
            }

            Command::RenderShape { shape, transform } => {
                let ts = flash_matrix_to_ts(&transform.matrix).post_concat(parent_ts);
                if let Some(key) =
                    <dyn Any>::downcast_ref::<TuiShapeHandle>(&*shape.0).map(|h| h.key)
                {
                    if let Some(prepared) = shapes.get(&key) {
                        draw_shape(
                            prepared,
                            pixmap,
                            bitmaps,
                            ts,
                            transform.color_transform.mult_rgba_normalized(),
                            transform.color_transform.add_rgba_normalized(),
                            clip,
                        );
                    }
                }
                i += 1;
            }

            Command::RenderBitmap { bitmap, transform, smoothing, .. } => {
                let ts = flash_matrix_to_ts(&transform.matrix).post_concat(parent_ts);
                if let Some(key) =
                    <dyn Any>::downcast_ref::<TuiBitmapHandle>(&*bitmap.0).map(|h| h.key)
                {
                    if let Some(pm) = bitmaps.get(&key) {
                        let paint = PixmapPaint {
                            quality: if *smoothing {
                                FilterQuality::Bilinear
                            } else {
                                FilterQuality::Nearest
                            },
                            ..Default::default()
                        };
                        pixmap.draw_pixmap(0, 0, (**pm).as_ref(), &paint, ts, clip);
                    }
                }
                i += 1;
            }

            Command::DrawRect { color, matrix } => {
                let ts = flash_matrix_to_ts(matrix).post_concat(parent_ts);
                if let Some(rect) = tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0) {
                    let path = tiny_skia::PathBuilder::from_rect(rect);
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
                    paint.anti_alias = true;
                    pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, ts, clip);
                }
                i += 1;
            }

            Command::DrawLine { color, matrix } => {
                let ts = flash_matrix_to_ts(matrix).post_concat(parent_ts);
                let mut pb = tiny_skia::PathBuilder::new();
                pb.move_to(0.0, 0.0);
                pb.line_to(1.0, 0.0);
                if let Some(path) = pb.finish() {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
                    paint.anti_alias = true;
                    pixmap.stroke_path(&path, &paint, &tiny_skia::Stroke::default(), ts, clip);
                }
                i += 1;
            }

            Command::DrawLineRect { color, matrix } => {
                let ts = flash_matrix_to_ts(matrix).post_concat(parent_ts);
                if let Some(rect) = tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0) {
                    let path = tiny_skia::PathBuilder::from_rect(rect);
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
                    paint.anti_alias = true;
                    pixmap.stroke_path(&path, &paint, &tiny_skia::Stroke::default(), ts, clip);
                }
                i += 1;
            }

            Command::RenderAlphaMask { maskee_commands, mask_commands } => {
                if let Some(mut mask_pix) = Pixmap::new(pixmap.width(), pixmap.height()) {
                    process_inner(&mask_commands.commands, &mut mask_pix, shapes, bitmaps, parent_ts, None);
                    let mask = Mask::from_pixmap(mask_pix.as_ref(), MaskType::Alpha);
                    process_inner(&maskee_commands.commands, pixmap, shapes, bitmaps, parent_ts, Some(&mask));
                }
                i += 1;
            }

            Command::Blend(inner, blend_mode) => {
                let skia_blend = flash_blend_to_skia(blend_mode);
                if skia_blend == SkiaBlend::SourceOver {
                    // Normal / unknown — no offscreen needed
                    process_inner(&inner.commands, pixmap, shapes, bitmaps, parent_ts, clip);
                } else {
                    // Render to offscreen, then composite with the target blend mode
                    if let Some(mut tmp) = Pixmap::new(pixmap.width(), pixmap.height()) {
                        process_inner(&inner.commands, &mut tmp, shapes, bitmaps, parent_ts, None);
                        let pmp = PixmapPaint { blend_mode: skia_blend, ..Default::default() };
                        pixmap.draw_pixmap(0, 0, tmp.as_ref(), &pmp, Transform::identity(), clip);
                    }
                }
                i += 1;
            }

            Command::RenderStage3D { .. } => {
                i += 1;
            }
        }
    }
}

/// Find (activate_idx, deactivate_idx, pop_idx) for the flat mask triple starting at `start`.
/// All indices are absolute positions in `commands`.
fn find_mask_terminators(commands: &[Command], start: usize) -> Option<(usize, usize, usize)> {
    let activate = commands[start..].iter().position(|c| matches!(c, Command::ActivateMask))? + start;
    let deactivate = commands[activate + 1..].iter().position(|c| matches!(c, Command::DeactivateMask))? + activate + 1;
    let pop = commands[deactivate + 1..].iter().position(|c| matches!(c, Command::PopMask))? + deactivate + 1;
    Some((activate, deactivate, pop))
}

// ─── Shape drawing ────────────────────────────────────────────────────────────

fn draw_shape(
    prepared: &PreparedShape,
    pixmap: &mut Pixmap,
    bitmaps: &HashMap<u64, Arc<Pixmap>>,
    ts: Transform,
    [rm, gm, bm, am]: [f32; 4],
    [ra, ga, ba, aa]: [f32; 4],
    clip: Option<&Mask>,
) {

    let is_identity = (rm - 1.0).abs() < 1e-4
        && (gm - 1.0).abs() < 1e-4
        && (bm - 1.0).abs() < 1e-4
        && (am - 1.0).abs() < 1e-4
        && ra.abs() < 1e-4
        && ga.abs() < 1e-4
        && ba.abs() < 1e-4
        && aa.abs() < 1e-4;

    let is_alpha_only = !is_identity
        && (rm - 1.0).abs() < 1e-4
        && (gm - 1.0).abs() < 1e-4
        && (bm - 1.0).abs() < 1e-4
        && ra.abs() < 1e-4
        && ga.abs() < 1e-4
        && ba.abs() < 1e-4
        && aa.abs() < 1e-4;

    for draw in &prepared.draws {
        if is_identity {
            draw_single(draw, pixmap, bitmaps, ts, clip, 1.0);
        } else if is_alpha_only {
            draw_single(draw, pixmap, bitmaps, ts, clip, am);
        } else {
            draw_single_full_ct(draw, pixmap, bitmaps, ts, clip, rm, gm, bm, am, ra, ga, ba, aa);
        }
    }
}

/// Draw one `PreparedDraw` with an optional global opacity multiplier.
/// `opacity` is applied on top of whatever alpha the style already has.
fn draw_single(
    draw: &PreparedDraw,
    pixmap: &mut Pixmap,
    bitmaps: &HashMap<u64, Arc<Pixmap>>,
    ts: Transform,
    clip: Option<&Mask>,
    opacity: f32,
) {
    let mut paint = build_paint(draw, bitmaps);
    if (opacity - 1.0).abs() > 1e-4 {
        paint.shader.apply_opacity(opacity);
    }
    render_draw(draw, pixmap, &paint, ts, clip);
}

/// Draw one `PreparedDraw` applying a full colour transform per-component.
/// For solid fills the colour is recomputed directly; for gradients/bitmaps
/// we render to an offscreen pixmap and apply the CT per-pixel before blitting.
fn draw_single_full_ct(
    draw: &PreparedDraw,
    pixmap: &mut Pixmap,
    bitmaps: &HashMap<u64, Arc<Pixmap>>,
    ts: Transform,
    clip: Option<&Mask>,
    rm: f32, gm: f32, bm: f32, am: f32,
    ra: f32, ga: f32, ba: f32, aa: f32,
) {
    match &draw.style {
        DrawStyle::SolidColor(c) | DrawStyle::Fallback(c) => {
            let r = (c.red() * rm + ra).clamp(0.0, 1.0);
            let g = (c.green() * gm + ga).clamp(0.0, 1.0);
            let b = (c.blue() * bm + ba).clamp(0.0, 1.0);
            let a = (c.alpha() * am + aa).clamp(0.0, 1.0);
            if let Some(color) = tiny_skia::Color::from_rgba(r, g, b, a) {
                let mut paint = Paint::default();
                paint.anti_alias = true;
                paint.set_color(color);
                render_draw(draw, pixmap, &paint, ts, clip);
            }
        }

        // For gradient/bitmap fills with a full CT, render to an offscreen
        // pixmap first, then apply the CT per-pixel, and finally blit.
        _ => {
            if let Some(mut tmp) = Pixmap::new(pixmap.width(), pixmap.height()) {
                let paint = build_paint(draw, bitmaps);
                render_draw(draw, &mut tmp, &paint, ts, None);
                apply_color_transform(&mut tmp, rm, gm, bm, am, ra, ga, ba, aa);
                let pmp = PixmapPaint::default();
                pixmap.draw_pixmap(0, 0, tmp.as_ref(), &pmp, Transform::identity(), clip);
            }
        }
    }
}

fn render_draw(
    draw: &PreparedDraw,
    pixmap: &mut Pixmap,
    paint: &Paint<'_>,
    ts: Transform,
    clip: Option<&Mask>,
) {
    match &draw.mode {
        DrawMode::Fill(fill_rule) => {
            pixmap.fill_path(&draw.path, paint, *fill_rule, ts, clip);
        }
        DrawMode::Stroke(stroke) => {
            pixmap.stroke_path(&draw.path, paint, stroke, ts, clip);
        }
    }
}

/// Build a `Paint` from a `PreparedDraw` style. Bitmap fills borrow from `bitmaps`.
fn build_paint<'a>(
    draw: &PreparedDraw,
    bitmaps: &'a HashMap<u64, Arc<Pixmap>>,
) -> Paint<'a> {
    let mut paint = Paint::default();
    paint.anti_alias = true;

    match &draw.style {
        DrawStyle::SolidColor(color) | DrawStyle::Fallback(color) => {
            paint.set_color(*color);
        }

        DrawStyle::LinearGradientFill { stops, spread, transform } => {
            let shader = LinearGradient::new(
                Point::from_xy(-GRADIENT_SIZE, 0.0),
                Point::from_xy(GRADIENT_SIZE, 0.0),
                stops.clone(),
                *spread,
                *transform,
            );
            match shader {
                Some(s) => paint.shader = s,
                None => paint.set_color(tiny_skia::Color::BLACK),
            }
        }

        DrawStyle::RadialGradientFill { stops, spread, transform, focal } => {
            let center = Point::from_xy(0.0, 0.0);
            let focal_pt = Point::from_xy(*focal, 0.0);
            let shader = RadialGradient::new(
                focal_pt,
                center,
                GRADIENT_SIZE,
                stops.clone(),
                *spread,
                *transform,
            );
            match shader {
                Some(s) => paint.shader = s,
                None => paint.set_color(tiny_skia::Color::BLACK),
            }
        }

        DrawStyle::BitmapFill { bitmap_key, matrix, is_smoothed, is_repeating } => {
            if let Some(bm) = bitmaps.get(bitmap_key) {
                paint.shader = Pattern::new(
                    (**bm).as_ref(),
                    if *is_repeating { SpreadMode::Repeat } else { SpreadMode::Pad },
                    if *is_smoothed { FilterQuality::Bilinear } else { FilterQuality::Nearest },
                    1.0,
                    *matrix,
                );
            } else {
                paint.set_color(tiny_skia::Color::BLACK);
            }
        }
    }

    paint
}

// ─── Colour transform per-pixel ───────────────────────────────────────────────

fn apply_color_transform(
    pixmap: &mut Pixmap,
    rm: f32, gm: f32, bm: f32, am: f32,
    ra: f32, ga: f32, ba: f32, aa: f32,
) {
    for px in pixmap.pixels_mut() {
        let a = px.alpha();
        if a == 0 {
            continue;
        }
        // Un-premultiply to straight-alpha in [0,1]
        // px.red() is premultiplied: straight = px.red() * 255 / alpha
        // dividing by af (0-255) gives straight/255 directly since
        // premul = straight * alpha/255  =>  premul/alpha = straight/255
        let af = a as f32;
        let r = px.red() as f32 / af;   // straight red in [0,1]
        let g = px.green() as f32 / af;
        let b = px.blue() as f32 / af;

        // ra/ga/ba/aa come from add_rgba_normalized() which maps [-255,255] → [-1,1]
        let new_a = ((af / 255.0) * am + aa).clamp(0.0, 1.0);
        let new_r = (r * rm + ra).clamp(0.0, 1.0);
        let new_g = (g * gm + ga).clamp(0.0, 1.0);
        let new_b = (b * bm + ba).clamp(0.0, 1.0);

        // Re-premultiply
        let na = (new_a * 255.0) as u8;
        let nr = (new_r * new_a * 255.0) as u8;
        let ng = (new_g * new_a * 255.0) as u8;
        let nb = (new_b * new_a * 255.0) as u8;

        *px = tiny_skia::PremultipliedColorU8::from_rgba(nr, ng, nb, na)
            .unwrap_or(tiny_skia::PremultipliedColorU8::TRANSPARENT);
    }
}

fn flash_blend_to_skia(mode: &RenderBlendMode) -> SkiaBlend {
    let RenderBlendMode::Builtin(bm) = mode else { return SkiaBlend::SourceOver; };
    match bm {
        BlendMode::Normal | BlendMode::Layer => SkiaBlend::SourceOver,
        BlendMode::Multiply  => SkiaBlend::Multiply,
        BlendMode::Screen    => SkiaBlend::Screen,
        BlendMode::Lighten   => SkiaBlend::Lighten,
        BlendMode::Darken    => SkiaBlend::Darken,
        BlendMode::Difference => SkiaBlend::Difference,
        BlendMode::Add       => SkiaBlend::Plus,
        BlendMode::Overlay   => SkiaBlend::Overlay,
        BlendMode::HardLight => SkiaBlend::HardLight,
        // Subtract, Invert, Alpha, Erase have no direct tiny-skia equivalent
        _ => SkiaBlend::SourceOver,
    }
}

// ─── Matrix helpers ───────────────────────────────────────────────────────────

pub fn flash_matrix_to_ts(m: &Matrix) -> Transform {
    Transform::from_row(
        m.a,
        m.b,
        m.c,
        m.d,
        m.tx.to_pixels() as f32,
        m.ty.to_pixels() as f32,
    )
}
