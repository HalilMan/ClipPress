pub mod clipboard;
pub mod job;
pub mod shell_pkg;
pub mod sound;

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

/// Returns the number of free bytes available to the calling user on the volume containing `dir`.
pub fn available_disk_bytes(dir: &Path) -> io::Result<u64> {
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_bytes_available: u64 = 0;

    // SAFETY: `wide` is a valid null-terminated UTF-16 path and `free_bytes_available` is a
    // valid writable pointer; optional output pointers may be null per Win32 documentation.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_bytes_available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };

    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free_bytes_available)
}
