use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use ruffle_render::backend::{
    BitmapCacheEntry, Context3D, Context3DProfile, PixelBenderOutput, PixelBenderTarget,
    RenderBackend, ShapeHandle, ShapeHandleImpl, ViewportDimensions,
};
use ruffle_render::bitmap::{
    Bitmap, BitmapHandle, BitmapHandleImpl, BitmapSource, PixelRegion, RgbaBufRead, SyncHandle,
};
use ruffle_render::commands::CommandList;
use ruffle_render::error::Error;
use ruffle_render::pixel_bender::{PixelBenderShader, PixelBenderShaderHandle};
use ruffle_render::pixel_bender_support::PixelBenderShaderArgument;
use ruffle_render::quality::StageQuality;
use ruffle_render::shape_utils::DistilledShape;
use ruffle_core::swf::Color;
use tiny_skia::Pixmap;

pub mod commands;
pub mod shapes;

// ─── Handle wrappers ──────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub(crate) struct TuiShapeHandle {
    pub key: u64,
}
impl ShapeHandleImpl for TuiShapeHandle {}

#[derive(Clone, Debug)]
pub(crate) struct TuiBitmapHandle {
    pub key: u64,
}
impl BitmapHandleImpl for TuiBitmapHandle {}

// ─── Renderer ─────────────────────────────────────────────────────────────────

/// Software renderer: draws Flash frames into a `tiny_skia::Pixmap` and
/// publishes each completed frame via `frame_channel`.
pub struct TuiRenderBackend {
    dimensions: ViewportDimensions,
    pixmap: Pixmap,
    shapes: HashMap<u64, Arc<shapes::PreparedShape>>,
    bitmaps: HashMap<u64, Arc<Pixmap>>,
    shape_counter: u64,
    bitmap_counter: u64,
    pub frame_channel: Arc<Mutex<Option<Pixmap>>>,
}

impl TuiRenderBackend {
    pub fn new(width: u32, height: u32) -> Self {
        let pixmap = Pixmap::new(width.max(1), height.max(1))
            .expect("failed to create initial pixmap");
        Self {
            dimensions: ViewportDimensions {
                width,
                height,
                scale_factor: 1.0,
            },
            pixmap,
            shapes: HashMap::new(),
            bitmaps: HashMap::new(),
            shape_counter: 0,
            bitmap_counter: 0,
            frame_channel: Arc::new(Mutex::new(None)),
        }
    }

    pub fn frame_channel(&self) -> Arc<Mutex<Option<Pixmap>>> {
        Arc::clone(&self.frame_channel)
    }

    fn resize_pixmap_if_needed(&mut self, width: u32, height: u32) {
        if self.pixmap.width() != width || self.pixmap.height() != height {
            if let Some(pm) = Pixmap::new(width.max(1), height.max(1)) {
                self.pixmap = pm;
            }
        }
    }
}

impl RenderBackend for TuiRenderBackend {
    fn viewport_dimensions(&self) -> ViewportDimensions {
        self.dimensions
    }

    fn set_viewport_dimensions(&mut self, dimensions: ViewportDimensions) {
        self.dimensions = dimensions;
        self.resize_pixmap_if_needed(dimensions.width, dimensions.height);
    }

    fn register_shape(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
    ) -> ShapeHandle {
        let key = self.shape_counter;
        self.shape_counter += 1;

        let prepared = shapes::prepare_shape(&shape, bitmap_source, self);
        self.shapes.insert(key, Arc::new(prepared));

        ShapeHandle(Arc::new(TuiShapeHandle { key }))
    }

    fn render_offscreen(
        &mut self,
        _handle: BitmapHandle,
        _commands: CommandList,
        _quality: StageQuality,
        _bounds: PixelRegion,
    ) -> Option<Box<dyn SyncHandle>> {
        None
    }

    fn submit_frame(
        &mut self,
        clear: Color,
        commands: CommandList,
        _cache_entries: Vec<BitmapCacheEntry>,
    ) {
        let clear_color = tiny_skia::Color::from_rgba8(clear.r, clear.g, clear.b, clear.a);
        self.pixmap.fill(clear_color);

        commands::process_commands(
            &commands,
            &mut self.pixmap,
            &self.shapes,
            &self.bitmaps,
        );

        *self.frame_channel.lock().unwrap() = Some(self.pixmap.clone());
    }

    fn create_empty_texture(
        &mut self,
        width: NonZeroU32,
        height: NonZeroU32,
    ) -> Result<BitmapHandle, Error> {
        let key = self.bitmap_counter;
        self.bitmap_counter += 1;

        let pm = Pixmap::new(width.get(), height.get())
            .ok_or_else(|| Error::Unimplemented("create_empty_texture: zero size".into()))?;
        self.bitmaps.insert(key, Arc::new(pm));

        Ok(BitmapHandle(Arc::new(TuiBitmapHandle { key })))
    }

    fn register_bitmap(&mut self, bitmap: Bitmap<'_>) -> Result<BitmapHandle, Error> {
        let key = self.bitmap_counter;
        self.bitmap_counter += 1;

        let pm = bitmap_to_pixmap(bitmap)?;
        self.bitmaps.insert(key, Arc::new(pm));

        Ok(BitmapHandle(Arc::new(TuiBitmapHandle { key })))
    }

    fn update_texture(
        &mut self,
        handle: &BitmapHandle,
        bitmap: Bitmap<'_>,
        region: PixelRegion,
    ) -> Result<(), Error> {
        let key = <dyn Any>::downcast_ref::<TuiBitmapHandle>(&*handle.0)
            .ok_or_else(|| Error::Unimplemented("update_texture: wrong handle type".into()))?
            .key;

        let new_pm = bitmap_to_pixmap(bitmap)?;

        if let Some(existing) = self.bitmaps.get_mut(&key) {
            let mut updated = (**existing).clone();
            copy_pixmap_region(&new_pm, &mut updated, &region);
            *existing = Arc::new(updated);
        }

        Ok(())
    }

    fn create_context3d(
        &mut self,
        _profile: Context3DProfile,
    ) -> Result<Box<dyn Context3D>, Error> {
        Err(Error::Unimplemented("Context3D (Stage3D)".into()))
    }

    fn debug_info(&self) -> Cow<'static, str> {
        Cow::Borrowed("Renderer: flash-tui (tiny-skia)")
    }

    fn name(&self) -> &'static str {
        "flash-tui"
    }

    fn set_quality(&mut self, _quality: StageQuality) {}

    fn compile_pixelbender_shader(
        &mut self,
        _shader: PixelBenderShader,
    ) -> Result<PixelBenderShaderHandle, Error> {
        Err(Error::Unimplemented("PixelBender shaders".into()))
    }

    fn run_pixelbender_shader(
        &mut self,
        _shader: PixelBenderShaderHandle,
        _arguments: &[PixelBenderShaderArgument],
        _target: &PixelBenderTarget,
    ) -> Result<PixelBenderOutput, Error> {
        Err(Error::Unimplemented("PixelBender shaders".into()))
    }

    fn resolve_sync_handle(
        &mut self,
        _handle: Box<dyn SyncHandle>,
        _with_rgba: RgbaBufRead,
    ) -> Result<(), Error> {
        Err(Error::Unimplemented("SyncHandle resolution".into()))
    }
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

pub fn bitmap_to_pixmap(bitmap: Bitmap<'_>) -> Result<Pixmap, Error> {
    let bitmap = bitmap.to_rgba();
    let w = bitmap.width();
    let h = bitmap.height();
    let data = bitmap.data().to_vec();

    // tiny-skia stores premultiplied alpha. Flash bitmaps come in as straight alpha.
    let premul: Vec<u8> = data
        .chunks_exact(4)
        .flat_map(|c| {
            let a = c[3] as u32;
            [
                ((c[0] as u32 * a + 127) / 255) as u8,
                ((c[1] as u32 * a + 127) / 255) as u8,
                ((c[2] as u32 * a + 127) / 255) as u8,
                c[3],
            ]
        })
        .collect();

    Pixmap::from_vec(
        premul,
        tiny_skia::IntSize::from_wh(w, h)
            .ok_or_else(|| Error::Unimplemented("bitmap_to_pixmap: invalid size".into()))?,
    )
    .ok_or_else(|| Error::Unimplemented("bitmap_to_pixmap: from_vec failed".into()))
}

pub fn copy_pixmap_region(src: &Pixmap, dst: &mut Pixmap, region: &PixelRegion) {
    let x_min = region.x_min;
    let y_min = region.y_min;
    let x_max = region.x_max.min(dst.width());
    let y_max = region.y_max.min(dst.height());

    let dst_width = dst.width();
    for y in y_min..y_max {
        for x in x_min..x_max {
            let sx = x - x_min;
            let sy = y - y_min;
            if let Some(px) = src.pixel(sx, sy) {
                dst.pixels_mut()[(y * dst_width + x) as usize] = px;
            }
        }
    }
}
