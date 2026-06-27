use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use flash_tui::{app, player};

#[derive(Parser, Debug)]
#[command(name = "flash-tui", about = "Play Flash SWF files in your terminal")]
struct Args {
    /// Path to the SWF file to play
    swf: PathBuf,

    /// Override the render width in pixels (default: auto from terminal size)
    #[arg(long)]
    width: Option<u32>,

    /// Override the render height in pixels (default: auto from terminal size)
    #[arg(long)]
    height: Option<u32>,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("flash_tui=info".parse()?),
        )
        .with_target(false)
        .init();

    let args = Args::parse();

    let filename = args
        .swf
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| args.swf.display().to_string());

    // Compute initial viewport: explicit flags > auto from terminal size > SWF native
    let viewport = match (args.width, args.height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => terminal_flash_pixel_size(),
    };

    let built = player::build_player(&args.swf, viewport)?;

    app::run(built.player, built.executor, built.frame_channel, filename, built.movie_size, built.total_frames)?;

    Ok(())
}

/// Estimate pixel dimensions for the flash area based on the terminal size.
/// Subtracts 2 rows for TUI chrome (status bar + keybindings).
fn terminal_flash_pixel_size() -> Option<(u32, u32)> {
    let ws = crossterm::terminal::window_size().ok()?;
    if ws.columns == 0 || ws.rows == 0 || ws.width == 0 || ws.height == 0 {
        return None;
    }
    let cell_w = ws.width / ws.columns;
    let cell_h = ws.height / ws.rows;
    let flash_cols = ws.columns;
    let flash_rows = ws.rows.saturating_sub(2);
    Some((
        (flash_cols as u32 * cell_w as u32).max(1),
        (flash_rows as u32 * cell_h as u32).max(1),
    ))
}
