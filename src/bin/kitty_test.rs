//! Standalone Kitty protocol sanity test.
//!
//! Draws a 200×200 red square and sends it to the terminal at cell (2, 2).
//! Run in a Kitty terminal to verify the protocol works before hooking up Ruffle.

use std::io::{self, Write};

use base64::Engine;
use tiny_skia::{Color, Pixmap};

fn main() -> io::Result<()> {
    let mut pixmap = Pixmap::new(200, 200).expect("pixmap");
    pixmap.fill(Color::from_rgba8(220, 50, 50, 255));

    let png = pixmap.encode_png().map_err(|e| {
        io::Error::new(io::ErrorKind::Other, format!("PNG encode: {e}"))
    })?;

    let mut out = io::stdout();

    // Move cursor to row 2, col 2
    write!(out, "\x1b[3;3H")?;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let b64_bytes = b64.as_bytes();
    let chunks: Vec<&[u8]> = b64_bytes.chunks(4096).collect();
    let n = chunks.len();

    for (i, chunk) in chunks.iter().enumerate() {
        let more = if i == n - 1 { 0u8 } else { 1u8 };
        let s = std::str::from_utf8(chunk).unwrap();
        if i == 0 {
            write!(out, "\x1b_Ga=T,f=100,q=2,m={};{}\x1b\\", more, s)?;
        } else {
            write!(out, "\x1b_Gm={};{}\x1b\\", more, s)?;
        }
    }

    out.flush()?;

    // Move cursor below the image area
    write!(out, "\x1b[14;1H")?;
    writeln!(out, "Kitty test sent. You should see a red square above.")?;

    out.flush()
}
