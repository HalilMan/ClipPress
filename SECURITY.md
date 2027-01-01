# Security Policy

## Reporting a Vulnerability
Please report security issues privately using GitHub's **Private vulnerability reporting** feature under the **Security** tab of this repository rather than opening a public issue.

## Design Guarantees
- ClipPress never invokes shell wrappers (`cmd.exe` or `powershell.exe`) when running external media tools.
- Input paths are canonicalized/normalized before being passed to `ffmpeg` and `ffprobe` to prevent CLI flag injection.
- Cache output filenames enforce strict Windows NTFS sanitization (blocking Alternate Data Streams, reserved device names, invalid characters, and trailing dots).
- Source media files are never modified or overwritten; all encodes write atomically to `%LOCALAPPDATA%\ClipPress\cache\`.