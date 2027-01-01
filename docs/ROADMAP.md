# ClipPress Roadmap

- **v0.0.1**: Core Fluent 2 (WinUI 3 / windows-reactor) crusher, FFmpeg GPU+CPU engine, Job Object, atomic cache writes, NTFS path sanitization, native CF_HDROP clipboard, native Windows 11 Click #1 right-click menu (`IExplorerCommand` COM DLL + Sparse MSIX + WinRT `PackageManager` toggle).
- **v0.0.2**: First-run verified (SHA-256) portable FFmpeg auto-download, polished error diagnostics (locked file, corrupt media, low disk), Open Folder fallback button.
- **v0.0.3**: Single-instance Named Pipe queue (multi-select right-click) + automatic cache janitor.
- **v0.0.4**: Automated Sparse MSIX build/signing helper and custom shell context-menu icon polish.
- **v0.0.5**: Win11 Settings window, presets (10 MB GitHub / 20 MB Discord / 50 MB Boost / Custom), adaptive 60->30fps drop, HDR-to-SDR tonemapping.
- **v0.0.6**: Split low-RAM (~5 MB idle) system tray daemon + recent clips history flyout.
- **v0.0.7**: Instant lossless remux (`.mkv`/`.mov` -> `.mp4`), 2-pass GIF loop mode, image/audio quick crush.
- **v0.0.8**: 5-second Clip Surgeon (fast trim overlay + live quality meter + OBS/ShadowPlay multi-track audio mixer & loudness norm).
- **v0.0.9**: ShareX / OBS / ShadowPlay folder watcher HUD toast + global "Crush Last Clip" hotkey.
- **v0.1.0**: Public Beta (GitHub Actions CI with SHA-pinned actions & SLSA provenance, SECURITY.md, issue templates, installer, auto-update check).
- **v0.2.0 to v0.9.0**: Pluggable uploaders (Catbox / Zipline / Cloudflare R2), direct-from-SSD P2P tunnel (Tailscale Funnel / Quick Tunnel), quick privacy blur/crop.
- **v1.0.0**: Stable release + free Microsoft Store publishing (official signing, zero SmartScreen warnings).