use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, CloseHandle, E_FAIL, E_INVALIDARG, E_NOTIMPL,
    E_POINTER, ERROR_INSUFFICIENT_BUFFER, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY, PROCESS_INFORMATION, STARTUPINFOEXW, STARTUPINFOW,
    UpdateProcThreadAttribute,
};
use windows::Win32::UI::Shell::{
    ECF_DEFAULT, ECS_ENABLED, ECS_HIDDEN, IEnumExplorerCommand, IExplorerCommand,
    IExplorerCommand_Impl, IShellItemArray, SHStrDupW, SIGDN_FILESYSPATH,
};
use windows_core::{
    BOOL, Error, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement, w,
};

/// WinBase.h constant (`0x01`) for `PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY`:
/// launches the child process and its descendants outside the desktop app runtime environment.
const PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_ENABLE_PROCESS_TREE: u32 = 0x01;

/// Fixed CLSID for ClipPress Windows 11 Explorer command.
/// Must match `packaging/AppxManifest.xml` exactly:
/// `7C4A9E2B-3F81-4D62-9A15-6E8B2C4D10A7`.
pub const CLSID_CLIPPRESS_COMMAND: GUID = GUID::from_u128(0x7c4a9e2b_3f81_4d62_9a15_6e8b2c4d10a7);

/// Tracks live COM objects and `IClassFactory::LockServer` references for `DllCanUnloadNow`.
static ACTIVE_OBJECTS: AtomicUsize = AtomicUsize::new(0);

/// RAII guard that frees a COM task-memory wide string (`PWSTR`) on drop.
struct CoTaskMemStr(PWSTR);

impl Drop for CoTaskMemStr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by COM (`IShellItem::GetDisplayName`) via
            // `CoTaskMemAlloc` and has not been freed yet.
            unsafe {
                CoTaskMemFree(Some(self.0.0 as *const c_void));
            }
        }
    }
}

#[implement(IExplorerCommand)]
struct ClipPressCommand;

impl ClipPressCommand {
    fn new() -> Self {
        ACTIVE_OBJECTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for ClipPressCommand {
    fn drop(&mut self) {
        decrement_active_objects();
    }
}

impl IExplorerCommand_Impl for ClipPressCommand_Impl {
    fn GetTitle(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        // SAFETY: `w!(...)` produces a valid null-terminated UTF-16 string literal;
        // `SHStrDupW` allocates a CoTaskMem copy that Explorer frees with `CoTaskMemFree`.
        unsafe { SHStrDupW(w!("Crush for Discord (ClipPress)")) }
    }

    fn GetIcon(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(Error::from(E_NOTIMPL))
    }

    fn GetToolTip(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(Error::from(E_NOTIMPL))
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(CLSID_CLIPPRESS_COMMAND)
    }

    fn GetState(&self, psiitemarray: Ref<IShellItemArray>, _foktobeslow: BOOL) -> Result<u32> {
        let count = match psiitemarray.ok() {
            Ok(array) => {
                // SAFETY: `array` is a valid `IShellItemArray` interface reference provided by Explorer.
                unsafe { array.GetCount() }.unwrap_or(0)
            }
            Err(_) => 0,
        };

        if count > 0 {
            Ok(ECS_ENABLED.0 as u32)
        } else {
            Ok(ECS_HIDDEN.0 as u32)
        }
    }

    fn Invoke(&self, psiitemarray: Ref<IShellItemArray>, _pbc: Ref<IBindCtx>) -> Result<()> {
        let array = psiitemarray.ok()?;
        // SAFETY: `array` is a valid `IShellItemArray` interface reference from Explorer.
        let count = unsafe { array.GetCount()? };
        if count == 0 {
            return Ok(());
        }

        // SAFETY: `0 < count`, so `GetItemAt(0)` returns the first selected `IShellItem`.
        let item = unsafe { array.GetItemAt(0)? };
        // SAFETY: `GetDisplayName(SIGDN_FILESYSPATH)` returns a CoTaskMem-allocated UTF-16 path.
        let raw_path = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
        let path_guard = CoTaskMemStr(raw_path);

        // SAFETY: `path_guard.0` is a non-null, null-terminated UTF-16 string valid for its lifetime.
        let wide_slice = unsafe { path_guard.0.as_wide() };
        let target_path = PathBuf::from(OsString::from_wide(wide_slice));

        let exe_path = resolve_clippress_exe()?;
        spawn_clippress(&exe_path, &target_path)
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        Err(Error::from(E_NOTIMPL))
    }
}

#[implement(IClassFactory)]
struct ClipPressClassFactory;

impl ClipPressClassFactory {
    fn new() -> Self {
        ACTIVE_OBJECTS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for ClipPressClassFactory {
    fn drop(&mut self) {
        decrement_active_objects();
    }
}

impl IClassFactory_Impl for ClipPressClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> Result<()> {
        if ppvobject.is_null() {
            return Err(Error::from(E_POINTER));
        }
        // SAFETY: `ppvobject` was checked for non-null and is an output pointer per COM contract.
        unsafe {
            *ppvobject = ptr::null_mut();
        }
        if riid.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        if punkouter.is_some() {
            return Err(Error::from(CLASS_E_NOAGGREGATION));
        }

        let command: IExplorerCommand = ClipPressCommand::new().into();
        // SAFETY: `riid` and `ppvobject` are valid pointers verified non-null above.
        unsafe { command.query(riid, ppvobject).ok() }
    }

    fn LockServer(&self, flock: BOOL) -> Result<()> {
        if flock.as_bool() {
            ACTIVE_OBJECTS.fetch_add(1, Ordering::AcqRel);
        } else {
            decrement_active_objects();
        }
        Ok(())
    }
}

fn decrement_active_objects() {
    let _ = ACTIVE_OBJECTS.try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_sub(1));
}

/// Resolves `clippress.exe` in the exact directory containing `clippress_shell.dll`.
fn resolve_clippress_exe() -> Result<PathBuf> {
    let mut module = HMODULE::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let addr = PCWSTR(resolve_clippress_exe as *const () as *const u16);

    // SAFETY: `GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS` interprets `addr` as a code address inside
    // this DLL module; `UNCHANGED_REFCOUNT` avoids incrementing the module refcount.
    unsafe {
        GetModuleHandleExW(flags, addr, &mut module)?;
    }

    let mut capacity: usize = 260;
    let dll_path = loop {
        let mut buf = vec![0u16; capacity];
        // SAFETY: `module` is a valid HMODULE for this DLL and `buf` is writable for `capacity` u16s.
        let len = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
        if len == 0 {
            return Err(Error::from_thread());
        }
        if len < buf.len() {
            break PathBuf::from(OsString::from_wide(&buf[..len]));
        }
        if capacity >= 32_768 {
            return Err(Error::from(E_FAIL));
        }
        capacity *= 2;
    };

    let dir = dll_path.parent().ok_or_else(|| Error::from(E_FAIL))?;
    Ok(dir.join("clippress.exe"))
}

/// Builds a properly quoted UTF-16 command line (`"exe" "target"`) for `CreateProcessW`.
fn build_command_line_wide(exe_path: &Path, target_path: &Path) -> Vec<u16> {
    let mut cmd = OsString::new();
    push_quoted_arg(&mut cmd, exe_path.as_os_str());
    cmd.push(" ");
    push_quoted_arg(&mut cmd, target_path.as_os_str());
    cmd.encode_wide().chain(std::iter::once(0)).collect()
}

fn push_quoted_arg(out: &mut OsString, arg: &OsStr) {
    let wide: Vec<u16> = arg.encode_wide().collect();
    let mut result: Vec<u16> = Vec::with_capacity(wide.len() + 2);
    result.push(b'"' as u16);

    let mut backslashes = 0usize;
    for &ch in &wide {
        if ch == b'\\' as u16 {
            backslashes += 1;
        } else if ch == b'"' as u16 {
            for _ in 0..(backslashes * 2 + 1) {
                result.push(b'\\' as u16);
            }
            result.push(b'"' as u16);
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                result.push(b'\\' as u16);
            }
            backslashes = 0;
            result.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        result.push(b'\\' as u16);
    }
    result.push(b'"' as u16);

    out.push(OsString::from_wide(&result));
}

/// RAII wrapper for a Win32 `PROC_THREAD_ATTRIBUTE_LIST` that frees it via
/// `DeleteProcThreadAttributeList` on drop.
struct ProcThreadAttributeList {
    _buf: Vec<usize>,
    raw: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl ProcThreadAttributeList {
    fn new(attribute_count: u32) -> Result<Self> {
        let mut byte_size: usize = 0;
        // SAFETY: Passing `None` queries the required buffer size in `byte_size`.
        let query_res = unsafe {
            InitializeProcThreadAttributeList(None, attribute_count, Some(0), &mut byte_size)
        };
        if let Err(err) = query_res
            && err.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult()
        {
            return Err(err);
        }
        if byte_size == 0 {
            return Err(Error::from(E_FAIL));
        }

        let words = byte_size.div_ceil(std::mem::size_of::<usize>());
        let mut buf = vec![0usize; words];
        let raw = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast::<c_void>());

        // SAFETY: `raw` points to a properly aligned writable buffer of at least `byte_size` bytes.
        unsafe {
            InitializeProcThreadAttributeList(Some(raw), attribute_count, Some(0), &mut byte_size)?;
        }

        Ok(Self { _buf: buf, raw })
    }

    fn set_desktop_app_policy(&mut self, policy: &mut u32) -> Result<()> {
        // SAFETY: `self.raw` is an initialized attribute list with capacity for this attribute;
        // `policy` is a valid `u32` whose storage outlives `CreateProcessW` in the caller.
        unsafe {
            UpdateProcThreadAttribute(
                self.raw,
                0,
                PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY as usize,
                Some((policy as *mut u32).cast::<c_void>()),
                std::mem::size_of::<u32>(),
                None,
                None,
            )
        }
    }

    fn as_raw(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.raw
    }
}

impl Drop for ProcThreadAttributeList {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was successfully initialized by `InitializeProcThreadAttributeList`
        // and has not been deleted yet; `self._buf` stays alive until after this call.
        unsafe {
            DeleteProcThreadAttributeList(self.raw);
        }
    }
}

/// Spawns `clippress.exe` directly via `CreateProcessW` without invoking any shell.
/// Breaks away from the Sparse MSIX Package Identity so `windows-reactor` runs unpackaged
/// and dynamically bootstraps `Microsoft.WindowsAppRuntime.2`, and hides any console window.
fn spawn_clippress(exe_path: &Path, target_path: &Path) -> Result<()> {
    let app_wide: Vec<u16> = exe_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut cmd_wide = build_command_line_wide(exe_path, target_path);

    let mut policy: u32 = PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_ENABLE_PROCESS_TREE;
    let mut attr_list = ProcThreadAttributeList::new(1)?;
    attr_list.set_desktop_app_policy(&mut policy)?;

    let startup_ex = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOEXW>() as u32,
            ..Default::default()
        },
        lpAttributeList: attr_list.as_raw(),
    };
    let mut proc_info = PROCESS_INFORMATION::default();
    let creation_flags =
        CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT;

    // SAFETY: `app_wide` is null-terminated UTF-16, `cmd_wide` is a mutable null-terminated UTF-16
    // buffer as required by `CreateProcessW`, `startup_ex` is `#[repr(C)]` starting with
    // `StartupInfo` (with `cb == size_of::<STARTUPINFOEXW>()` and `EXTENDED_STARTUPINFO_PRESENT`),
    // and both `attr_list` and `policy` remain alive for the entire `CreateProcessW` call.
    unsafe {
        CreateProcessW(
            PCWSTR(app_wide.as_ptr()),
            Some(PWSTR(cmd_wide.as_mut_ptr())),
            None,
            None,
            false,
            creation_flags,
            None,
            None,
            &startup_ex.StartupInfo,
            &mut proc_info,
        )?;
    }

    drop(attr_list);

    // SAFETY: `CreateProcessW` succeeded and populated `hThread` and `hProcess`; closing both
    // detaches the child process cleanly without leaking handles.
    unsafe {
        if !proc_info.hThread.is_invalid() {
            let _ = CloseHandle(proc_info.hThread);
        }
        if !proc_info.hProcess.is_invalid() {
            let _ = CloseHandle(proc_info.hProcess);
        }
    }

    Ok(())
}

/// COM in-process server entry point returning the `IClassFactory` for `CLSID_CLIPPRESS_COMMAND`.
///
/// # Safety
/// Must be called by the COM runtime with valid `rclsid`, `riid`, and `ppv` pointers.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    // SAFETY: `ppv` was verified non-null and must be zeroed on entry per COM convention.
    unsafe {
        *ppv = ptr::null_mut();
    }
    if rclsid.is_null() || riid.is_null() {
        return E_INVALIDARG;
    }

    // SAFETY: `rclsid` was verified non-null above.
    let clsid = unsafe { *rclsid };
    if clsid != CLSID_CLIPPRESS_COMMAND {
        return CLASS_E_CLASSNOTAVAILABLE;
    }

    let factory: IClassFactory = ClipPressClassFactory::new().into();
    // SAFETY: `riid` and `ppv` were verified non-null above.
    unsafe { factory.query(riid, ppv) }
}

/// COM in-process server unload check.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if ACTIVE_OBJECTS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clsid_matches_manifest_guid() {
        assert_eq!(
            format!("{CLSID_CLIPPRESS_COMMAND:?}"),
            "7C4A9E2B-3F81-4D62-9A15-6E8B2C4D10A7"
        );
    }

    #[test]
    fn command_line_quotes_paths_with_spaces_and_quotes() {
        let exe = Path::new(r"C:\Program Files\ClipPress\clippress.exe");
        let video = Path::new(r#"D:\My Clips\cool "clip".mp4"#);
        let wide = build_command_line_wide(exe, video);
        assert_eq!(wide.last(), Some(&0));
        let rendered = OsString::from_wide(&wide[..wide.len() - 1])
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            rendered,
            r#""C:\Program Files\ClipPress\clippress.exe" "D:\My Clips\cool \"clip\".mp4""#
        );
    }

    #[test]
    fn command_line_preserves_spaces_apostrophes_and_french_accents() {
        let exe = Path::new(
            r"C:\Users\roblo\Documents\PROJEKT CODE\ClipPress\target\debug\clippress.exe",
        );
        let video = Path::new(r"C:\Users\roblo\Videos\Enregistrements d'écran\ma vidéo 2026.mp4");
        let wide = build_command_line_wide(exe, video);
        assert_eq!(wide.last(), Some(&0));
        let rendered = OsString::from_wide(&wide[..wide.len() - 1])
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            rendered,
            r#""C:\Users\roblo\Documents\PROJEKT CODE\ClipPress\target\debug\clippress.exe" "C:\Users\roblo\Videos\Enregistrements d'écran\ma vidéo 2026.mp4""#
        );
    }
}
