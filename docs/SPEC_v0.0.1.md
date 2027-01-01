# ClipPress v0.0.1 Specification (MVP)

## Goal
A fast, secure, pure-Rust native Windows 11 (Fluent 2 / WinUI 3 via `windows-reactor`) utility that crushes videos to fit Discord's 20 MB limit and copies the result directly to the clipboard with zero idle RAM.

## In Scope (v0.0.1 ONLY)
1. **Two Launch Modes (single binary)**:
   - **File Mode** (`exe <video_path>`): Immediately opens a compact native Win11 Mica window showing:
     - Filename, original size (MB), and detected encoder badge (NVENC / AMF / QSV / CPU)
     - Live WinUI 3 `ProgressBar` + percentage + speed/time status
     - `Cancel` button (kills FFmpeg immediately via Job Object, deletes `.part.mp4`, closes cleanly)
     - Success state: `84.2 MB -> 18.6 MB (Copied to clipboard)` + subtle native chime + auto-close countdown (paused on user interaction)
     - Clear inline `InfoBar` error state if anything fails (never crashes silently)
   - **Setup/Launcher Mode** (no CLI args): Opens a minimal native Win11 Mica window with:
     - Current Windows 11 shell package status + one-click **Register / Unregister Right-Click Menu** button (registers the `ClipPress.Shell` Sparse MSIX package via WinRT `PackageManager` and cleans up any legacy HKCU key)
     - Detected FFmpeg status + **Pick a Video to Test...** button (via `windows-pickers`)
2. **Native Windows 11 Primary (Click #1) Shell Extension**:
   - Pure-Rust `clippress-shell` (`cdylib` -> `clippress_shell.dll`) implementing `IExplorerCommand` and `IClassFactory` via `windows-core` / `windows` 0.101.
   - Paired with `packaging/AppxManifest.xml` (Sparse MSIX, `AllowExternalContent=true`) registering `.mp4`, `.mkv`, `.mov`, `.webm`, `.avi`, and `.m4v` verbs in the primary Windows 11 File Explorer right-click menu.
   - Launches `clippress.exe` directly via `CreateProcessW` (zero shell invocation).
3. **Core Rust Media Engine**:
   - Auto-discovers `ffmpeg.exe` and `ffprobe.exe`: beside exe (`bin/`), then `PATH`, then Shutter Encoder, then ShareX.
   - Probes file via `ffprobe` (validates video stream, duration, codec).
   - **Fast-path**: If input is already <= 19.5 MB and H.264 `.mp4`, skip re-encode, copy directly to clipboard, and show `Already X MB (Copied as-is)`.
   - **Smart Bitrate & Scaling**: Target `18.8 MB` headroom; audio `96k` (`64k` if total < 600k); even dimensions always (`trunc(iw/2)*2`), smart 720p (<1300k) and 480p (<450k) cap; `yuv420p` + `+faststart`.
   - **GPU Auto-Detect & Fallback**: Detect NVIDIA (`h264_nvenc`), AMD (`h264_amf`), Intel (`h264_qsv`), fallback to CPU (`libx264`); auto-fallback to CPU on GPU encode failure.
   - **Overshoot Guard**: If output > 19.8 MB, tighten bitrate by 0.82x (max 2 retries).
   - **Live Progress**: Parse FFmpeg `-progress pipe:1` (`out_time_us`) incrementally without buffering entire output.
4. **Safety & Win32 Guarantees**:
   - All rules in `.agents/skills/win32-safety-guards/SKILL.md` strictly enforced.
   - Unit tests for bitrate math, scaling filter selection, NTFS filename sanitization, `-progress` line parsing, and overshoot retry math.

## Out of Scope for v0.0.1 (DO NOT BUILD YET)
- Auto-downloading FFmpeg (v0.0.2)
- Multi-file Named Pipe queue or cache janitor (v0.0.3)
- Automated MSIX build/signing helper & shell menu icon polish (v0.0.4)
- Settings page, custom target presets, HDR tonemapping, adaptive FPS (v0.0.5)
- Background system tray daemon or clip history (v0.0.6)
- Trimming, multi-track audio mixer, folder watcher, cloud uploaders (v0.0.7+)