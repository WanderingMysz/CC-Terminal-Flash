use std::any::Any;

use ruffle_render::backend::RenderBackend;
use ruffle_render::bitmap::BitmapSource;
use ruffle_render::shape_utils::{DistilledShape, DrawCommand, DrawPath, FillRule};
use ruffle_core::swf::{self, FillStyle, LineStyle};
use tiny_skia::{Color, FillRule as SkiaFill, GradientStop, PathBuilder, SpreadMode, Stroke, Transform};

use super::TuiBitmapHandle;

/// Flash gradient space half-width in pixels (16384 twips / 20 twips-per-pixel).
pub const GRADIENT_SIZE: f32 = 819.2;

/// A pre-converted Flash shape ready for tiny-skia rendering.
pub struct PreparedShape {
    pub draws: Vec<PreparedDraw>,
}

pub struct PreparedDraw {
    pub path: tiny_skia::Path,
    pub style: DrawStyle,
    pub mode: DrawMode,
}

pub enum DrawMode {
    Fill(SkiaFill),
    Stroke(Stroke),
}

pub enum DrawStyle {
    SolidColor(Color),
    LinearGradientFill {
        stops: Vec<GradientStop>,
        spread: SpreadMode,
        transform: Transform,
    },
    RadialGradientFill {
        stops: Vec<GradientStop>,
        spread: SpreadMode,
        transform: Transform,
        /// Focal point X offset in gradient space (0 = pure radial, non-zero = focal/conical).
        focal: f32,
    },
    BitmapFill {
        bitmap_key: u64,
        matrix: Transform,
        is_smoothed: bool,
        is_repeating: bool,
    },
    Fallback(Color),
}

pub fn prepare_shape(
    shape: &DistilledShape<'_>,
    bitmap_source: &dyn BitmapSource,
    renderer: &mut dyn RenderBackend,
) -> PreparedShape {
    let mut draws = Vec::new();

    for path in &shape.paths {
        match path {
            DrawPath::Fill {
                style,
                commands,
                winding_rule,
            } => {
                if let Some(path) = build_path(commands) {
                    let skia_fill = match winding_rule {
                        FillRule::EvenOdd => SkiaFill::EvenOdd,
                        FillRule::NonZero => SkiaFill::Winding,
                    };
                    let draw_style =
                        fill_style_to_draw_style(style, bitmap_source, renderer);
                    draws.push(PreparedDraw {
                        path,
                        style: draw_style,
                        mode: DrawMode::Fill(skia_fill),
                    });
                }
            }
            DrawPath::Stroke {
                style,
                commands,
                is_closed,
            } => {
                if let Some(mut pb) = build_path_builder(commands) {
                    if *is_closed {
                        pb.close();
                    }
                    if let Some(path) = pb.finish() {
                        draws.push(PreparedDraw {
                            path,
                            style: DrawStyle::SolidColor(line_color(style)),
                            mode: DrawMode::Stroke(stroke_from_style(style)),
                        });
                    }
                }
            }
        }
    }

    PreparedShape { draws }
}

fn build_path(commands: &[DrawCommand]) -> Option<tiny_skia::Path> {
    let pb = build_path_builder(commands)?;
    pb.finish()
}

fn build_path_builder(commands: &[DrawCommand]) -> Option<PathBuilder> {
    if commands.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    for cmd in commands {
        match cmd {
            DrawCommand::MoveTo(p) => {
                pb.move_to(p.x.to_pixels() as f32, p.y.to_pixels() as f32);
            }
            DrawCommand::LineTo(p) => {
                pb.line_to(p.x.to_pixels() as f32, p.y.to_pixels() as f32);
            }
            DrawCommand::QuadraticCurveTo { control, anchor } => {
                pb.quad_to(
                    control.x.to_pixels() as f32,
                    control.y.to_pixels() as f32,
                    anchor.x.to_pixels() as f32,
                    anchor.y.to_pixels() as f32,
                );
            }
            DrawCommand::CubicCurveTo {
                control_a,
                control_b,
                anchor,
            } => {
                pb.cubic_to(
                    control_a.x.to_pixels() as f32,
                    control_a.y.to_pixels() as f32,
                    control_b.x.to_pixels() as f32,
                    control_b.y.to_pixels() as f32,
                    anchor.x.to_pixels() as f32,
                    anchor.y.to_pixels() as f32,
                );
            }
        }
    }
    Some(pb)
}

fn fill_style_to_draw_style(
    style: &FillStyle,
    bitmap_source: &dyn BitmapSource,
    renderer: &mut dyn RenderBackend,
) -> DrawStyle {
    match style {
        FillStyle::Color(c) => DrawStyle::SolidColor(swf_color(c)),

        FillStyle::LinearGradient(g) => {
            let stops = gradient_stops(&g.records);
            if stops.is_empty() {
                return DrawStyle::Fallback(Color::BLACK);
            }
            DrawStyle::LinearGradientFill {
                stops,
                spread: gradient_spread(g.spread),
                transform: swf_matrix_to_transform(&g.matrix),
            }
        }

        FillStyle::RadialGradient(g) => {
            let stops = gradient_stops(&g.records);
            if stops.is_empty() {
                return DrawStyle::Fallback(Color::BLACK);
            }
            DrawStyle::RadialGradientFill {
                stops,
                spread: gradient_spread(g.spread),
                transform: swf_matrix_to_transform(&g.matrix),
                focal: 0.0,
            }
        }

        FillStyle::FocalGradient { gradient, focal_point } => {
            let stops = gradient_stops(&gradient.records);
            if stops.is_empty() {
                return DrawStyle::Fallback(Color::BLACK);
            }
            DrawStyle::RadialGradientFill {
                stops,
                spread: gradient_spread(gradient.spread),
                transform: swf_matrix_to_transform(&gradient.matrix),
                focal: focal_point.to_f32() * GRADIENT_SIZE,
            }
        }

        FillStyle::Bitmap {
            id,
            matrix,
            is_smoothed,
            is_repeating,
        } => {
            if let Some(handle) = bitmap_source.bitmap_handle(*id, renderer) {
                if let Some(key) =
                    <dyn Any>::downcast_ref::<TuiBitmapHandle>(&*handle.0).map(|h| h.key)
                {
                    return DrawStyle::BitmapFill {
                        bitmap_key: key,
                        matrix: swf_matrix_to_transform(matrix),
                        is_smoothed: *is_smoothed,
                        is_repeating: *is_repeating,
                    };
                }
            }
            DrawStyle::Fallback(Color::BLACK)
        }
    }
}

fn gradient_stops(records: &[swf::GradientRecord]) -> Vec<GradientStop> {
    records
        .iter()
        .map(|r| GradientStop::new(r.ratio as f32 / 255.0, swf_color(&r.color)))
        .collect()
}

fn gradient_spread(spread: swf::GradientSpread) -> SpreadMode {
    match spread {
        swf::GradientSpread::Pad => SpreadMode::Pad,
        swf::GradientSpread::Reflect => SpreadMode::Reflect,
        swf::GradientSpread::Repeat => SpreadMode::Repeat,
    }
}

pub fn swf_color(c: &swf::Color) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

pub fn swf_matrix_to_transform(m: &swf::Matrix) -> Transform {
    Transform::from_row(
        m.a.to_f32(),
        m.b.to_f32(),
        m.c.to_f32(),
        m.d.to_f32(),
        m.tx.to_pixels() as f32,
        m.ty.to_pixels() as f32,
    )
}

fn stroke_from_style(style: &LineStyle) -> Stroke {
    Stroke {
        width: (style.width().to_pixels() as f32).max(0.5),
        ..Default::default()
    }
}

fn line_color(style: &LineStyle) -> Color {
    match style.fill_style() {
        swf::FillStyle::Color(c) => swf_color(c),
        _ => Color::BLACK,
    }
}

