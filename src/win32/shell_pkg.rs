use std::path::Path;

use windows::Foundation::Uri;
use windows::Management::Deployment::{AddPackageOptions, DeploymentResult, PackageManager};
use windows_core::HSTRING;
use windows_registry::CURRENT_USER;

const PACKAGE_NAME: &str = "ClipPress.Shell";
const MSIX_FILE_NAME: &str = "ClipPress.msix";
const LEGACY_SHELL_KEY_PATH: &str =
    r"Software\Classes\SystemFileAssociations\video\shell\ClipPress";

/// Returns `true` if the `ClipPress.Shell` Sparse MSIX package is installed for the current user.
pub fn is_registered() -> bool {
    let Ok(pm) = PackageManager::new() else {
        return false;
    };
    find_installed_package_full_names(&pm)
        .map(|names| !names.is_empty())
        .unwrap_or(false)
}

/// Registers the native Windows 11 Sparse MSIX shell package beside `clippress.exe`
/// and removes any leftover legacy HKCU context-menu registry key.
pub fn register() -> Result<(), String> {
    cleanup_legacy_registry();

    let exe =
        std::env::current_exe().map_err(|err| format!("Failed to locate clippress.exe: {err}"))?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| "Failed to resolve clippress.exe parent directory.".to_string())?;
    let msix_path = exe_dir.join(MSIX_FILE_NAME);

    if !msix_path.is_file() {
        return Err(format!(
            "Signed {MSIX_FILE_NAME} was not found beside clippress.exe ({}). Build and sign packaging/AppxManifest.xml into {MSIX_FILE_NAME} in that folder, then try again.",
            msix_path.display()
        ));
    }

    let msix_uri = path_to_file_uri(&msix_path)?;
    let external_uri = path_to_file_uri(exe_dir)?;

    let pm = PackageManager::new()
        .map_err(|err| format!("Failed to initialize Windows PackageManager: {err}"))?;
    let options = AddPackageOptions::new()
        .map_err(|err| format!("Failed to create AddPackageOptions: {err}"))?;
    options
        .SetExternalLocationUri(&external_uri)
        .map_err(|err| format!("Failed to set ExternalLocationUri: {err}"))?;
    options
        .SetForceUpdateFromAnyVersion(true)
        .map_err(|err| format!("Failed to set ForceUpdateFromAnyVersion: {err}"))?;

    let op = pm
        .AddPackageByUriAsync(&msix_uri, &options)
        .map_err(|err| format!("Failed to start MSIX registration: {err}"))?;
    let result = op
        .join()
        .map_err(|err| format!("MSIX registration failed: {err}"))?;

    check_deployment_result(&result, "MSIX registration")
}

/// Removes the `ClipPress.Shell` Sparse MSIX package for the current user and cleans up
/// any leftover legacy HKCU context-menu registry key.
pub fn unregister() -> Result<(), String> {
    cleanup_legacy_registry();

    let pm = PackageManager::new()
        .map_err(|err| format!("Failed to initialize Windows PackageManager: {err}"))?;
    let full_names = find_installed_package_full_names(&pm)?;

    for full_name in full_names {
        let op = pm
            .RemovePackageAsync(&full_name)
            .map_err(|err| format!("Failed to start MSIX removal: {err}"))?;
        let result = op
            .join()
            .map_err(|err| format!("MSIX removal failed: {err}"))?;
        check_deployment_result(&result, "MSIX removal")?;
    }

    Ok(())
}

fn cleanup_legacy_registry() {
    if CURRENT_USER.open(LEGACY_SHELL_KEY_PATH).is_ok() {
        let _ = CURRENT_USER.remove_tree(LEGACY_SHELL_KEY_PATH);
    }
}

fn find_installed_package_full_names(pm: &PackageManager) -> Result<Vec<HSTRING>, String> {
    let packages = pm
        .FindPackagesByUserSecurityId(&HSTRING::new())
        .map_err(|err| format!("Failed to query installed packages: {err}"))?;

    let mut found = Vec::new();
    for package in packages {
        let Ok(id) = package.Id() else {
            continue;
        };
        let Ok(name) = id.Name() else {
            continue;
        };
        if name == PACKAGE_NAME
            && let Ok(full_name) = id.FullName()
        {
            found.push(full_name);
        }
    }
    Ok(found)
}

fn check_deployment_result(result: &DeploymentResult, action: &str) -> Result<(), String> {
    if let Ok(hr) = result.ExtendedErrorCode()
        && hr.is_err()
    {
        let detail = result
            .ErrorText()
            .map(|text| text.to_string_lossy())
            .unwrap_or_default();
        if detail.trim().is_empty() {
            return Err(format!("{action} failed ({hr})."));
        }
        return Err(format!("{action} failed: {}", detail.trim()));
    }
    Ok(())
}

fn path_to_file_uri(path: &Path) -> Result<Uri, String> {
    let uri_string = path_to_file_uri_string(path);
    Uri::CreateUri(&HSTRING::from(uri_string))
        .map_err(|err| format!("Failed to construct file URI for {}: {err}", path.display()))
}

fn path_to_file_uri_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let forward = stripped.replace('\\', "/");
    let mut encoded = String::with_capacity(forward.len() + 8);
    encoded.push_str("file:///");
    for byte in forward.bytes() {
        match byte {
            b'%' => encoded.push_str("%25"),
            b' ' => encoded.push_str("%20"),
            b'#' => encoded.push_str("%23"),
            b'?' => encoded.push_str("%3F"),
            _ => encoded.push(byte as char),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_windows_path_to_file_uri() {
        let path = Path::new(r"C:\Program Files\ClipPress\ClipPress.msix");
        assert_eq!(
            path_to_file_uri_string(path),
            "file:///C:/Program%20Files/ClipPress/ClipPress.msix"
        );
    }

    #[test]
    fn strips_verbatim_prefix_for_file_uri() {
        let path = Path::new(r"\\?\D:\Build #1\ClipPress");
        assert_eq!(
            path_to_file_uri_string(path),
            "file:///D:/Build%20%231/ClipPress"
        );
    }
}
