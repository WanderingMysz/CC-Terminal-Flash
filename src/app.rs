use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind,
};
use ratatui::layout::Rect;
use ruffle_core::backend::navigator::NullExecutor;
use ruffle_core::events::{
    KeyDescriptor, KeyLocation, LogicalKey, MouseButton as RuffleMouseButton, NamedKey,
    PhysicalKey, PlayerEvent,
};
use ruffle_core::{FloatDuration, Player};
use ruffle_render::backend::ViewportDimensions;
use tiny_skia::Pixmap;

use crate::kitty::KittyEncoder;
use crate::tui::{AppState, Tui};

pub fn run(
    player: Arc<Mutex<Player>>,
    _executor: NullExecutor,
    frame_channel: Arc<Mutex<Option<Pixmap>>>,
    filename: String,
    movie_size: (u32, u32),
    total_frames: u16,
) -> io::Result<()> {
    let mut tui = Tui::new()?;
    let kitty = KittyEncoder::new();

    let frame_rate = player.lock().unwrap().frame_rate();
    let frame_duration = Duration::from_secs_f64(1.0 / frame_rate.max(1.0));

    let mut state = AppState {
        filename,
        frame_rate,
        movie_size,
        total_frames,
        current_frame: 0,
        paused: false,
        render_ms: 0,
    };

    // Initialise just before the frame deadline so the first tick fires immediately.
    let mut last_frame_at = Instant::now() - frame_duration;
    let mut last_flash_rect = Rect::default();

    'main: loop {
        // ── Input (blocking until frame deadline or event) ────────────────────
        // By putting this first, quit/pause/etc. are acted on before any heavy
        // work (tick, render, PNG encode, Kitty send) which could add latency.
        let until_next = frame_duration.saturating_sub(last_frame_at.elapsed());
        if event::poll(until_next)? {
            // Drain all queued events without further blocking.
            loop {
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        match key.code {
                            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => {
                                break 'main;
                            }
                            KeyCode::Char(' ') => {
                                state.paused = !state.paused;
                                if !state.paused {
                                    last_frame_at = Instant::now() - frame_duration;
                                }
                            }
                            KeyCode::Char('r') | KeyCode::Char('R') => {
                                let mut p = player.lock().unwrap();
                                let items = p.prepare_context_menu();
                                if let Some(idx) =
                                    items.iter().position(|i| i.caption == "Rewind")
                                {
                                    p.run_context_menu_callback(idx);
                                }
                                state.current_frame = 1;
                                last_frame_at = Instant::now() - frame_duration;
                            }
                            other => {
                                if let Some(ev) = crossterm_key_to_player_event(&other, true) {
                                    player.lock().unwrap().handle_event(ev);
                                }
                            }
                        }
                    }

                    Event::Key(key) if key.kind == KeyEventKind::Release => {
                        if let Some(ev) = crossterm_key_to_player_event(&key.code, false) {
                            player.lock().unwrap().handle_event(ev);
                        }
                    }

                    Event::Mouse(mouse) => {
                        let (cell_w, cell_h) = cell_pixel_size();
                        let px_x = (mouse.column as i32 - last_flash_rect.x as i32) as f64
                            * cell_w as f64;
                        let px_y = (mouse.row as i32 - last_flash_rect.y as i32) as f64
                            * cell_h as f64;
                        let player_event = match mouse.kind {
                            MouseEventKind::Moved => {
                                Some(PlayerEvent::MouseMove { x: px_x, y: px_y })
                            }
                            MouseEventKind::Down(btn) => Some(PlayerEvent::MouseDown {
                                x: px_x,
                                y: px_y,
                                button: map_mouse_button(btn),
                                index: None,
                            }),
                            MouseEventKind::Up(btn) => Some(PlayerEvent::MouseUp {
                                x: px_x,
                                y: px_y,
                                button: map_mouse_button(btn),
                            }),
                            MouseEventKind::ScrollDown => Some(PlayerEvent::MouseWheel {
                                delta: ruffle_core::events::MouseWheelDelta::Lines(-1.0),
                            }),
                            MouseEventKind::ScrollUp => Some(PlayerEvent::MouseWheel {
                                delta: ruffle_core::events::MouseWheelDelta::Lines(1.0),
                            }),
                            _ => None,
                        };
                        if let Some(ev) = player_event {
                            player.lock().unwrap().handle_event(ev);
                        }
                    }

                    Event::Resize(_, _) => {
                        last_flash_rect = Rect::default();
                    }

                    _ => {}
                }

                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }

        // ── Draw TUI chrome ───────────────────────────────────────────────────
        let flash_rect = tui.draw_chrome(&state)?;

        // ── Sync player viewport when flash area changes ──────────────────────
        if flash_rect.width != last_flash_rect.width
            || flash_rect.height != last_flash_rect.height
        {
            let (cell_w, cell_h) = cell_pixel_size();
            let px_w = (flash_rect.width as u32 * cell_w as u32).max(1);
            let px_h = (flash_rect.height as u32 * cell_h as u32).max(1);
            player.lock().unwrap().set_viewport_dimensions(ViewportDimensions {
                width: px_w,
                height: px_h,
                scale_factor: 1.0,
            });
            last_flash_rect = flash_rect;
        }

        // ── Advance and render when the frame deadline has passed ─────────────
        if !state.paused && last_frame_at.elapsed() >= frame_duration {
            let dt = last_frame_at.elapsed();
            last_frame_at = Instant::now();

            {
                let mut p = player.lock().unwrap();
                p.tick(FloatDuration::from_std(dt));
                p.render();
            }

            let render_start = Instant::now();
            if let Some(pixmap) = frame_channel.lock().unwrap().take() {
                match KittyEncoder::encode_png(&pixmap) {
                    Ok(png) => {
                        if let Err(e) = kitty.send_frame(
                            &mut io::stdout(),
                            &png,
                            flash_rect.x,
                            flash_rect.y,
                            flash_rect.width,
                            flash_rect.height,
                        ) {
                            eprintln!("Kitty send error: {e}");
                        }
                        state.render_ms = render_start.elapsed().as_millis() as u64;
                        state.current_frame = player
                            .lock()
                            .unwrap()
                            .current_frame()
                            .unwrap_or(state.current_frame);
                    }
                    Err(e) => eprintln!("PNG encode error: {e}"),
                }
            }
        }
    }

    // ── Cleanup ───────────────────────────────────────────────────────────────
    kitty.clear_images(&mut io::stdout())?;
    tui.restore()?;

    Ok(())
}

/// Returns approximate (cell_width_px, cell_height_px) from the terminal.
fn cell_pixel_size() -> (u16, u16) {
    match crossterm::terminal::window_size() {
        Ok(ws) if ws.columns > 0 && ws.rows > 0 => (
            (ws.width / ws.columns).max(1),
            (ws.height / ws.rows).max(1),
        ),
        _ => (10, 20),
    }
}

/// Converts a crossterm `KeyCode` into a Ruffle `PlayerEvent::KeyDown` or `KeyUp`.
fn crossterm_key_to_player_event(code: &KeyCode, is_down: bool) -> Option<PlayerEvent> {
    let key = match code {
        KeyCode::Char(c) => KeyDescriptor {
            physical_key: PhysicalKey::Unknown,
            logical_key: LogicalKey::Character(*c),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Enter => KeyDescriptor {
            physical_key: PhysicalKey::Enter,
            logical_key: LogicalKey::Named(NamedKey::Enter),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Backspace => KeyDescriptor {
            physical_key: PhysicalKey::Backspace,
            logical_key: LogicalKey::Named(NamedKey::Backspace),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Tab => KeyDescriptor {
            physical_key: PhysicalKey::Tab,
            logical_key: LogicalKey::Named(NamedKey::Tab),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Delete => KeyDescriptor {
            physical_key: PhysicalKey::Delete,
            logical_key: LogicalKey::Named(NamedKey::Delete),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Insert => KeyDescriptor {
            physical_key: PhysicalKey::Insert,
            logical_key: LogicalKey::Named(NamedKey::Insert),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Home => KeyDescriptor {
            physical_key: PhysicalKey::Home,
            logical_key: LogicalKey::Named(NamedKey::Home),
            key_location: KeyLocation::Standard,
        },
        KeyCode::End => KeyDescriptor {
            physical_key: PhysicalKey::End,
            logical_key: LogicalKey::Named(NamedKey::End),
            key_location: KeyLocation::Standard,
        },
        KeyCode::PageUp => KeyDescriptor {
            physical_key: PhysicalKey::PageUp,
            logical_key: LogicalKey::Named(NamedKey::PageUp),
            key_location: KeyLocation::Standard,
        },
        KeyCode::PageDown => KeyDescriptor {
            physical_key: PhysicalKey::PageDown,
            logical_key: LogicalKey::Named(NamedKey::PageDown),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Up => KeyDescriptor {
            physical_key: PhysicalKey::ArrowUp,
            logical_key: LogicalKey::Named(NamedKey::ArrowUp),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Down => KeyDescriptor {
            physical_key: PhysicalKey::ArrowDown,
            logical_key: LogicalKey::Named(NamedKey::ArrowDown),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Left => KeyDescriptor {
            physical_key: PhysicalKey::ArrowLeft,
            logical_key: LogicalKey::Named(NamedKey::ArrowLeft),
            key_location: KeyLocation::Standard,
        },
        KeyCode::Right => KeyDescriptor {
            physical_key: PhysicalKey::ArrowRight,
            logical_key: LogicalKey::Named(NamedKey::ArrowRight),
            key_location: KeyLocation::Standard,
        },
        KeyCode::F(n) => {
            let named = match n {
                1 => NamedKey::F1,   2 => NamedKey::F2,   3 => NamedKey::F3,
                4 => NamedKey::F4,   5 => NamedKey::F5,   6 => NamedKey::F6,
                7 => NamedKey::F7,   8 => NamedKey::F8,   9 => NamedKey::F9,
                10 => NamedKey::F10, 11 => NamedKey::F11, 12 => NamedKey::F12,
                _ => return None,
            };
            KeyDescriptor {
                physical_key: PhysicalKey::Unknown,
                logical_key: LogicalKey::Named(named),
                key_location: KeyLocation::Standard,
            }
        }
        _ => return None,
    };

    Some(if is_down {
        PlayerEvent::KeyDown { key }
    } else {
        PlayerEvent::KeyUp { key }
    })
}

fn map_mouse_button(btn: MouseButton) -> RuffleMouseButton {
    match btn {
        MouseButton::Left => RuffleMouseButton::Left,
        MouseButton::Right => RuffleMouseButton::Right,
        MouseButton::Middle => RuffleMouseButton::Middle,
    }
}
