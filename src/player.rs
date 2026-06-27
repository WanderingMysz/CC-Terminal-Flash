use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use ruffle_core::backend::audio::NullAudioBackend;
use ruffle_core::backend::log::NullLogBackend;
use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::backend::ui::NullUiBackend;
use ruffle_core::tag_utils::SwfMovie;
use ruffle_core::{Player, PlayerBuilder};
use tiny_skia::Pixmap;

use crate::backends::MemoryStorageBackend;
use crate::renderer::TuiRenderBackend;

pub struct BuiltPlayer {
    pub player: Arc<Mutex<Player>>,
    pub executor: NullExecutor,
    /// Shared channel: the renderer writes a cloned Pixmap here after each
    /// `submit_frame`, and the main loop reads + sends it via Kitty.
    pub frame_channel: Arc<Mutex<Option<Pixmap>>>,
    /// The SWF's declared stage size in pixels.
    pub movie_size: (u32, u32),
    /// Total frame count declared in the SWF header.
    pub total_frames: u16,
}

/// Build and return a Ruffle `Player` ready to play `swf_path`.
///
/// `viewport_size` overrides the initial renderer dimensions; pass `None` to
/// use the SWF's declared stage size.
pub fn build_player(swf_path: &Path, viewport_size: Option<(u32, u32)>) -> Result<BuiltPlayer> {
    let swf_bytes = std::fs::read(swf_path)
        .with_context(|| format!("Cannot read SWF: {}", swf_path.display()))?;

    let canonical = swf_path
        .canonicalize()
        .unwrap_or_else(|_| swf_path.to_path_buf());
    let url = format!("file://{}", canonical.display());

    let movie = SwfMovie::from_data(&swf_bytes, url, None)
        .map_err(|e| anyhow::anyhow!("SWF parse error: {e}"))?;

    let movie_w = movie.width().to_pixels() as u32;
    let movie_h = movie.height().to_pixels() as u32;
    let movie_size = (movie_w.max(1), movie_h.max(1));
    let total_frames = movie.num_frames();

    let (vp_w, vp_h) = viewport_size.unwrap_or(movie_size);

    let renderer = TuiRenderBackend::new(vp_w.max(1), vp_h.max(1));
    let frame_channel = renderer.frame_channel();

    let executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(
        canonical.parent().unwrap_or(Path::new(".")),
        &executor,
    )?;

    let player = PlayerBuilder::new()
        .with_renderer(renderer)
        .with_audio(NullAudioBackend::new())
        .with_log(NullLogBackend::new())
        .with_navigator(navigator)
        .with_storage(Box::new(MemoryStorageBackend::new()))
        .with_ui(NullUiBackend::new())
        .with_movie(movie)
        .with_autoplay(true)
        .build();

    Ok(BuiltPlayer {
        player,
        executor,
        frame_channel,
        movie_size,
        total_frames,
    })
}
