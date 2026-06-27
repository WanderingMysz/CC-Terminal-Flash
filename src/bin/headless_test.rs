use std::time::Duration;

use flash_tui::player;
use ruffle_core::FloatDuration;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let swf_path = args.get(1).map(|s| s.as_str()).unwrap_or(
        "/home/myszko/.cargo/git/checkouts/ruffle-b1b568dcb5621339/f2d2d4d/tests/tests/swfs/visual/drawing_api/fills_and_lines/test.swf"
    );

    eprintln!("Loading SWF: {swf_path}");

    let built = match player::build_player(
        std::path::Path::new(swf_path),
        Some((550, 400)),
    ) {
        Ok(b) => b,
        Err(e) => { eprintln!("build_player error: {e}"); return; }
    };

    let frame_rate = built.player.lock().unwrap().frame_rate();
    eprintln!("Frame rate: {frame_rate} fps");

    let frame_duration = Duration::from_secs_f64(1.0 / frame_rate.max(1.0));

    // Tick multiple times to let ActionScript run
    for i in 0..5 {
        {
            let mut p = built.player.lock().unwrap();
            p.tick(FloatDuration::from_std(frame_duration));
            p.render();
        }
        eprintln!("After tick {i}:");
        let has = built.frame_channel.lock().unwrap().is_some();
        eprintln!("  has_frame={has}");
        // consume so next iteration detects fresh frame
        built.frame_channel.lock().unwrap().take();
    }

    // Final tick for pixel sampling
    {
        let mut p = built.player.lock().unwrap();
        p.tick(FloatDuration::from_std(frame_duration));
        p.render();
    }

    eprintln!("After final tick+render:");
    let has_frame = built.frame_channel.lock().unwrap().is_some();
    eprintln!("  frame_channel has pixmap: {has_frame}");

    if !has_frame {
        eprintln!("  -> submit_frame was NOT called (no pixmap in channel)");
    } else {
        eprintln!("  -> submit_frame WAS called");
        if let Some(pixmap) = built.frame_channel.lock().unwrap().take() {
            let w = pixmap.width();
            let h = pixmap.height();
            eprintln!("  pixmap size: {w}x{h}");
            for (label, x, y) in [
                ("top-left", 10u32, 10u32),
                ("center", w/2, h/2),
                ("q1", w/4, h/4),
                ("q3", 3*w/4, 3*h/4),
            ] {
                if let Some(px) = pixmap.pixel(x, y) {
                    let a = px.alpha();
                    let r = if a > 0 { (px.red() as u32 * 255 / a as u32) as u8 } else { 0 };
                    let g = if a > 0 { (px.green() as u32 * 255 / a as u32) as u8 } else { 0 };
                    let b = if a > 0 { (px.blue() as u32 * 255 / a as u32) as u8 } else { 0 };
                    eprintln!("  pixel[{label} {x},{y}]: r={r} g={g} b={b} a={a}");
                }
            }
            // Save to file for visual inspection
            if let Ok(png) = flash_tui::kitty::KittyEncoder::encode_png(&pixmap) {
                let out = "/tmp/flash_frame.png";
                std::fs::write(out, &png).ok();
                eprintln!("  saved frame to {out}");
            }
        }
    }
}
