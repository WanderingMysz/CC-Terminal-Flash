# Wally TUI

A terminal Flash (SWF) player powered by [Ruffle](https://ruffle.rs/) and the [Kitty terminal graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/).

![flash-tui playing a fills-and-lines SWF](sample/test.png)

## Intent and AI Acknowledgment

The intent of this project is to gain experience with agentic coding tools while developing something I found interesting. I care about media and script preservation. Flash, being a legacy medium, fits the bill. A means of playing it from the terminal seemed a natural fit once I learned of Kitty's Terminal Graphics Protocol. 

Prompting, design decisions, architecture, and implementation sequencing were all done by me. The code itself was implemented and refined by Claude Code under my direction. I then reviewed the changes and ensured that everything worked before committing.

## Requirements

| Requirement | Notes |
|---|---|
| **Kitty-compatible terminal** | Kitty, WezTerm, Ghostty, or any terminal with the Kitty graphics protocol |
| **Rust toolchain** | 1.75+ (edition 2021) |

No Flash plugin or browser needed.

## Build & install

```sh
# Build
cargo build --release

# Run directly
./target/release/flash-tui file.swf

# Or install into ~/.cargo/bin so it's on your PATH
cargo install --path .
```

## Usage

```sh
flash-tui <file.swf>
```

The viewport is sized automatically to fill your terminal. Use `--width` / `--height` to override the render resolution in pixels:

```sh
flash-tui --width 800 --height 600 file.swf
```

### Controls

| Key | Action |
|---|---|
| `Q` / `Esc` | Quit |
| `Space` | Pause / Resume |
| `R` | Restart from frame 1 |
| Arrow keys, Enter, F1–F12, … | Forwarded to the Flash movie |
| Mouse move / click / scroll | Forwarded to the Flash movie |

## How it works

```
SWF file
  │
  ▼
ruffle_core::Player  (ActionScript VM, display list, event model)
  │  RenderBackend trait
  ▼
TuiRenderBackend  (tiny-skia software rasterizer)
  │  Arc<Mutex<Option<Pixmap>>>  frame channel
  ▼
kitty.rs  →  PNG encode → base64 → APC escape sequences → stdout
  │
  ▼
ratatui chrome  (status bar + keybindings, surrounding the Kitty image)
```

Each frame:
1. Ruffle ticks the ActionScript VM and walks the display list.
2. `TuiRenderBackend` converts shapes, gradients, bitmaps, and masks into a `tiny_skia::Pixmap`.
3. The pixmap is PNG-encoded and sent to the terminal as a Kitty graphics command with `c=<cols>,r=<rows>` so it scales to exactly fill the flash area.
4. ratatui redraws the one-line status bar (filename, dimensions, FPS, frame count) and keybindings bar.

Input events from crossterm are translated to Ruffle `PlayerEvent`s and dispatched immediately — before any rendering work — so controls feel instant.

## Renderer features

- Solid fills and strokes
- Linear, radial, and focal gradients
- Bitmap fills (smoothed and tiled)
- Color transforms (multiply + add per channel)
- Alpha masking (`RenderAlphaMask` and flat `PushMask/ActivateMask` sequences)
- Blend modes: Normal, Multiply, Screen, Lighten, Darken, Difference, Add, Overlay, HardLight
- Viewport auto-resize on terminal resize

## Limitations

- **No audio** — a null audio backend is used; sound effects and music are silent.
- **No Flash filters** — drop shadow, blur, glow, bevel, etc. are not rendered.
- **No HTTP loads** — external assets must be on the local filesystem relative to the SWF.
- **No Stage3D / PixelBender** — GPU-accelerated and shader paths return an error.
- **Kitty terminal required** — other terminals will not display the image.

## Project structure

```
src/
├── main.rs            CLI args, terminal size detection, bootstrap
├── app.rs             Main loop: input → chrome → tick → render → Kitty
├── player.rs          Ruffle PlayerBuilder wrapper
├── renderer/
│   ├── mod.rs         TuiRenderBackend (RenderBackend impl)
│   ├── shapes.rs      DistilledShape → PreparedShape (tiny-skia paths + styles)
│   └── commands.rs    CommandList → Pixmap (fills, masks, blends, colour transforms)
├── kitty.rs           Kitty protocol encoder
├── tui.rs             ratatui chrome layout
├── backends/
│   └── storage.rs     In-memory SharedObject storage
└── error.rs           Unified error type
```

## License

This project is unlicensed / personal use. Ruffle is licensed under MIT or Apache 2.0.
