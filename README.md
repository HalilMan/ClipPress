# ClipPress

Fast, pure-Rust native Windows 11 (Fluent 2 / WinUI 3 via `windows-reactor`) utility that crushes videos to fit under Discord's 20 MB limit and copies the finished `.mp4` straight to your clipboard.

## Highlights (v0.0.1 Early Alpha)
- **Native Windows 11 Fluent 2 UI**: Built in pure Rust with `windows-reactor` (Mica backdrop, system theme and accent color, zero WebView2 or Electron overhead).
- **Native Windows 11 Primary Right-Click Menu**: Pure-Rust `IExplorerCommand` COM shell extension (`clippress_shell.dll`) + Sparse MSIX package (`packaging/AppxManifest.xml`).
- **Smart GPU + CPU Compression**: Auto-detects NVIDIA (`h264_nvenc`), AMD (`h264_amf`), and Intel (`h264_qsv`) with automatic CPU (`libx264`) fallback, even-dimension scaling, `yuv420p` + `+faststart`, and an overshoot retry guard.
- **Fast-Path & Safety First**: Copies H.264 `.mp4` files <= 19.5 MB instantly, never overwrites originals (atomic `.part.mp4` cache writes), kills `ffmpeg` cleanly on cancel/crash via Win32 Job Objects, and copies directly via native `CF_HDROP`.

## Requirements (v0.0.1)
- Windows 11 (x64) with Windows App Runtime 2.6.4+
- `ffmpeg` and `ffprobe` on `PATH` (or installed via Shutter Encoder / ShareX; automatic verified download is planned for `v0.0.2`)

## Building from Source
Requires Rust 1.95+ (Edition 2024):

    cargo build --workspace --release

See `docs/ROADMAP.md` for upcoming `0.0.x` milestones toward `v1.0.0`.