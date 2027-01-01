use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, POINT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows_sys::Win32::UI::Shell::DROPFILES;

const CF_HDROP: u32 = 15;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> io::Result<Self> {
        for attempt in 0..5 {
            // SAFETY: Passing a null HWND associates the open clipboard with the current task.
            let ok = unsafe { OpenClipboard(std::ptr::null_mut()) };
            if ok != 0 {
                return Ok(Self);
            }
            if attempt < 4 {
                thread::sleep(Duration::from_millis(20));
            }
        }
        Err(io::Error::last_os_error())
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: `ClipboardGuard` is only constructed after `OpenClipboard` succeeded.
        unsafe {
            CloseClipboard();
        }
    }
}

/// Normalizes Windows verbatim (`\\?\`) paths returned by `std::fs::canonicalize()` into standard
/// absolute paths so FFmpeg, ffprobe, and Explorer/Discord `CF_HDROP` accept them while preserving
/// full absolute paths (preventing `-` CLI flag injection).
///
/// - `\\?\C:\path\to\file.mp4` -> `C:\path\to\file.mp4`
/// - `\\?\UNC\server\share\file.mp4` -> `\\server\share\file.mp4`
/// - Other paths (already normal, or non-drive verbatim paths like `\\?\Volume{...}`) are kept as-is.
pub fn normalize_verbatim_path(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };

    if raw.len() > 8 && raw.as_bytes()[..8].eq_ignore_ascii_case(br"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{}", &raw[8..]));
    }

    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
        {
            return PathBuf::from(rest);
        }
    }

    path.to_path_buf()
}

/// Encodes a normalized file path as a UTF-16 double-null-terminated buffer for `CF_HDROP`.
fn display_path_for_hdrop(path: &Path) -> Vec<u16> {
    let normalized = normalize_verbatim_path(path);
    normalized
        .as_os_str()
        .encode_wide()
        .chain([0u16, 0u16])
        .collect()
}

/// Copies a single file path to the Windows clipboard as a `CF_HDROP` UTF-16 double-null list.
/// Callers must verify the file exists and meets size limits before calling.
pub fn copy_file_to_clipboard(path: &Path) -> io::Result<()> {
    let wide_path = display_path_for_hdrop(path);
    let header_size = size_of::<DROPFILES>();
    let path_bytes = wide_path.len() * size_of::<u16>();
    let total_bytes = header_size + path_bytes;

    // SAFETY: Allocating `total_bytes` of moveable zero-initialized global memory for CF_HDROP.
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes) };
    if hmem.is_null() {
        return Err(io::Error::last_os_error());
    }

    // SAFETY: `hmem` is a valid non-null handle returned by `GlobalAlloc`.
    let ptr = unsafe { GlobalLock(hmem) } as *mut u8;
    if ptr.is_null() {
        let err = io::Error::last_os_error();
        // SAFETY: `hmem` was not handed to the clipboard yet, so we must free it on failure.
        unsafe {
            GlobalFree(hmem);
        }
        return Err(err);
    }

    let dropfiles = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };

    // SAFETY: `ptr` points to `total_bytes` of writable memory (`header_size + path_bytes`).
    // Both copies stay strictly within the allocated buffer and do not overlap.
    unsafe {
        std::ptr::copy_nonoverlapping((&raw const dropfiles).cast::<u8>(), ptr, header_size);
        std::ptr::copy_nonoverlapping(
            wide_path.as_ptr().cast::<u8>(),
            ptr.add(header_size),
            path_bytes,
        );
        GlobalUnlock(hmem);
    }

    let _guard = match ClipboardGuard::open() {
        Ok(guard) => guard,
        Err(err) => {
            // SAFETY: Clipboard was not opened, so `hmem` is still owned by us and must be freed.
            unsafe {
                GlobalFree(hmem);
            }
            return Err(err);
        }
    };

    // SAFETY: Clipboard is currently open via `_guard`.
    if unsafe { EmptyClipboard() } == 0 {
        let err = io::Error::last_os_error();
        // SAFETY: `SetClipboardData` was not called, so `hmem` is still owned by us.
        unsafe {
            GlobalFree(hmem);
        }
        return Err(err);
    }

    // SAFETY: Clipboard is open and empty; on success, Windows takes ownership of `hmem`.
    let set_result = unsafe { SetClipboardData(CF_HDROP, hmem) };
    if set_result.is_null() {
        let err = io::Error::last_os_error();
        // SAFETY: `SetClipboardData` failed, so we retain ownership of `hmem` and must free it.
        unsafe {
            GlobalFree(hmem);
        }
        return Err(err);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_verbatim_local_drive_path() {
        let input = Path::new(r"\\?\C:\Users\Alice\Videos\clip.mp4");
        assert_eq!(
            normalize_verbatim_path(input),
            PathBuf::from(r"C:\Users\Alice\Videos\clip.mp4")
        );
    }

    #[test]
    fn preserves_leading_dash_filename_as_absolute_path() {
        let input = Path::new(r"\\?\D:\clips\-flag-injection.mp4");
        let normalized = normalize_verbatim_path(input);
        assert_eq!(normalized, PathBuf::from(r"D:\clips\-flag-injection.mp4"));
        assert!(!normalized.to_string_lossy().starts_with('-'));
    }

    #[test]
    fn normalizes_verbatim_unc_path() {
        let input = Path::new(r"\\?\UNC\fileserver\clips\demo.mp4");
        assert_eq!(
            normalize_verbatim_path(input),
            PathBuf::from(r"\\fileserver\clips\demo.mp4")
        );

        let lowercase = Path::new(r"\\?\unc\fileserver\clips\demo.mp4");
        assert_eq!(
            normalize_verbatim_path(lowercase),
            PathBuf::from(r"\\fileserver\clips\demo.mp4")
        );
    }

    #[test]
    fn leaves_standard_and_non_drive_verbatim_paths_unchanged() {
        let standard = Path::new(r"C:\clips\demo.mp4");
        assert_eq!(normalize_verbatim_path(standard), standard);

        let unc = Path::new(r"\\fileserver\clips\demo.mp4");
        assert_eq!(normalize_verbatim_path(unc), unc);

        let volume = Path::new(r"\\?\Volume{12345678-1234-1234-1234-1234567890ab}\clip.mp4");
        assert_eq!(normalize_verbatim_path(volume), volume);
    }

    #[test]
    fn hdrop_encoding_strips_verbatim_prefix_and_double_null_terminates() {
        let wide = display_path_for_hdrop(Path::new(r"\\?\C:\clips\demo.mp4"));
        assert!(wide.ends_with(&[0, 0]));
        let decoded = String::from_utf16_lossy(&wide[..wide.len() - 2]);
        assert_eq!(decoded, r"C:\clips\demo.mp4");
    }
}
