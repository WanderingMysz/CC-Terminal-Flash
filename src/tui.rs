use std::io::{self, Stdout};

use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Terminal;

/// Application display state used by the chrome renderer.
pub struct AppState {
    pub filename: String,
    pub frame_rate: f64,
    pub movie_size: (u32, u32),
    pub total_frames: u16,
    pub current_frame: u16,
    pub paused: bool,
    pub render_ms: u64,
}

/// Holds the ratatui terminal and manages raw-mode / alternate-screen lifecycle.
pub struct Tui {
    pub terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Tui {
    pub fn new() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend)?;
        Ok(Self { terminal })
    }

    /// Draw the chrome (status bar + keybindings) and return the rect of the
    /// flash display area (the "dead zone" where we inject Kitty images).
    pub fn draw_chrome(&mut self, state: &AppState) -> io::Result<Rect> {
        let mut flash_rect = Rect::default();

        self.terminal.draw(|frame| {
            let area = frame.area();
            let chunks = Layout::vertical([
                Constraint::Length(1), // status bar
                Constraint::Fill(1),   // flash area
                Constraint::Length(1), // keybindings
            ])
            .split(area);

            // Status bar
            let pause_indicator = if state.paused { "⏸ PAUSED" } else { "▶" };
            let (mw, mh) = state.movie_size;
            let frame_str = if state.total_frames > 1 {
                format!("{}/{}", state.current_frame, state.total_frames)
            } else {
                format!("{}", state.current_frame)
            };
            let status = format!(
                " {}  {}  {}x{}  {} fps  frame {}  ({}ms)",
                pause_indicator,
                state.filename,
                mw, mh,
                state.frame_rate as u32,
                frame_str,
                state.render_ms,
            );
            frame.render_widget(
                Paragraph::new(status)
                    .style(Style::default().bg(Color::DarkGray).fg(Color::White)),
                chunks[0],
            );

            // Flash area — leave blank; Kitty images are injected after draw()
            frame.render_widget(
                Block::default().style(Style::default().bg(Color::Black)),
                chunks[1],
            );
            flash_rect = chunks[1];

            // Keybindings bar
            let keys = " [Q] Quit  [Space] Pause/Resume  [R] Restart";
            frame.render_widget(
                Paragraph::new(keys)
                    .style(Style::default().bg(Color::DarkGray).fg(Color::Gray)),
                chunks[2],
            );
        })?;

        Ok(flash_rect)
    }

    /// Tear down raw mode and alternate screen.
    pub fn restore(&mut self) -> io::Result<()> {
        disable_raw_mode()?;
        execute!(
            self.terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableMouseCapture,
        )?;
        Ok(())
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
