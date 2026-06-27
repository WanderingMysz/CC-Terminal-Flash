use std::io::{self, Write};

use base64::Engine;
use crossterm::cursor::MoveTo;
use crossterm::execute;
use tiny_skia::Pixmap;

/// Encodes and transmits frames using the Kitty terminal graphics protocol.
pub struct KittyEncoder;

impl KittyEncoder {
    pub fn new() -> Self {
        Self
    }

    /// Send a PNG-encoded frame to the terminal.
    ///
    /// - `col`, `row`: top-left cell coordinate of the display area
    /// - `cols`, `rows`: how many terminal cells the image should fill (Kitty scales to fit)
    pub fn send_frame(
        &self,
        out: &mut impl Write,
        png_bytes: &[u8],
        col: u16,
        row: u16,
        cols: u16,
        rows: u16,
    ) -> io::Result<()> {
        execute!(out, MoveTo(col, row))?;

        let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
        let b64_bytes = b64.as_bytes();
        let chunks: Vec<&[u8]> = b64_bytes.chunks(4096).collect();
        let n = chunks.len();

        for (i, chunk) in chunks.iter().enumerate() {
            let more = if i == n - 1 { 0u8 } else { 1u8 };
            let s = std::str::from_utf8(chunk).unwrap();
            if i == 0 {
                // a=T: transmit+display, f=100: PNG, q=2: suppress ACK,
                // c=<cols>,r=<rows>: scale image to span exactly these cells
                write!(
                    out,
                    "\x1b_Ga=T,f=100,q=2,c={},r={},m={};{}\x1b\\",
                    cols, rows, more, s
                )?;
            } else {
                write!(out, "\x1b_Gm={};{}\x1b\\", more, s)?;
            }
        }

        out.flush()
    }

    /// Delete all images placed via the Kitty protocol.
    pub fn clear_images(&self, out: &mut impl Write) -> io::Result<()> {
        write!(out, "\x1b_Ga=d,d=a\x1b\\")?;
        out.flush()
    }

    /// Encode the pixmap as PNG bytes.
    pub fn encode_png(pixmap: &Pixmap) -> io::Result<Vec<u8>> {
        pixmap
            .encode_png()
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("PNG encode: {e}")))
    }
}
