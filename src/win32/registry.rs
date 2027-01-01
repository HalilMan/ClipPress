use windows_registry::CURRENT_USER;

const SHELL_KEY_PATH: &str = r"Software\Classes\SystemFileAssociations\video\shell\ClipPress";
const COMMAND_KEY_PATH: &str =
    r"Software\Classes\SystemFileAssociations\video\shell\ClipPress\command";

/// Returns `true` if the per-user HKCU video context menu entry is registered.
pub fn is_context_menu_registered() -> bool {
    CURRENT_USER.open(SHELL_KEY_PATH).is_ok()
}

/// Registers the per-user right-click context menu for video files (no Admin required).
pub fn register_context_menu() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Failed to locate executable path: {err}"))?;
    let exe_str = exe.to_string_lossy();

    let shell_key = CURRENT_USER
        .create(SHELL_KEY_PATH)
        .map_err(|err| format!("Failed to create registry key: {err}"))?;
    shell_key
        .set_string("", "Crush for Discord (ClipPress)")
        .map_err(|err| format!("Failed to set menu label: {err}"))?;
    shell_key
        .set_string("Icon", format!("\"{exe_str}\",0"))
        .map_err(|err| format!("Failed to set menu icon: {err}"))?;

    let command_key = CURRENT_USER
        .create(COMMAND_KEY_PATH)
        .map_err(|err| format!("Failed to create command registry key: {err}"))?;
    command_key
        .set_string("", format!("\"{exe_str}\" \"%1\""))
        .map_err(|err| format!("Failed to set menu command: {err}"))?;

    Ok(())
}

/// Removes the per-user right-click context menu for video files.
pub fn unregister_context_menu() -> Result<(), String> {
    if !is_context_menu_registered() {
        return Ok(());
    }
    CURRENT_USER
        .remove_tree(SHELL_KEY_PATH)
        .map_err(|err| format!("Failed to remove registry key: {err}"))
}
