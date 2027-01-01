use std::path::{Path, PathBuf};

const MAX_STEM_CHARS: usize = 64;

const RESERVED_WINDOWS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Sanitizes an arbitrary filename stem into a strictly safe NTFS filename component.
/// Blocks Alternate Data Streams (`:`), invalid NTFS characters, control characters,
/// Windows reserved device names, and trailing dots or spaces.
pub fn sanitize_stem(input: &str) -> String {
    // Strip any Alternate Data Stream suffix starting at ':' and outer whitespace.
    let before_ads = input.split(':').next().unwrap_or("").trim();

    let mut cleaned = String::with_capacity(before_ads.len().min(MAX_STEM_CHARS));
    for ch in before_ads.chars() {
        if cleaned.len() >= MAX_STEM_CHARS {
            break;
        }
        let is_invalid =
            matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || ch.is_control();
        if is_invalid {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }

    // Trim leading/trailing whitespace and trailing dots/spaces (forbidden by NTFS).
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).trim();

    if trimmed.is_empty() {
        return String::from("clip");
    }

    // Check reserved device name against the base before any dot (e.g. "CON.txt" -> "CON").
    let base = trimmed.split('.').next().unwrap_or(trimmed);
    let is_reserved = RESERVED_WINDOWS_NAMES
        .iter()
        .any(|reserved| base.eq_ignore_ascii_case(reserved));

    if is_reserved {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// Returns `%LOCALAPPDATA%\ClipPress\cache` and ensures the directory exists.
pub fn cache_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("ClipPress").join("cache");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("Failed to create cache directory: {err}"))?;
    Ok(dir)
}

/// Builds deterministic `.part.mp4` and final `.mp4` paths inside `cache_dir`.
pub fn build_output_paths(
    cache_dir: &Path,
    canonical_input: &Path,
    file_size_bytes: u64,
) -> (PathBuf, PathBuf) {
    let raw_stem = canonical_input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let stem = sanitize_stem(raw_stem);
    let hash = fnv1a_64(
        canonical_input.to_string_lossy().as_bytes(),
        file_size_bytes,
    );
    let base = format!("{stem}_{hash:016x}");
    (
        cache_dir.join(format!("{base}.part.mp4")),
        cache_dir.join(format!("{base}.mp4")),
    )
}

fn fnv1a_64(bytes: &[u8], salt: u64) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes.iter().chain(salt.to_le_bytes().iter()) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_alternate_data_streams() {
        assert_eq!(sanitize_stem("clip.mp4:Zone.Identifier"), "clip.mp4");
        assert_eq!(sanitize_stem(":hidden"), "clip");
    }

    #[test]
    fn blocks_windows_reserved_device_names() {
        assert_eq!(sanitize_stem("CON"), "_CON");
        assert_eq!(sanitize_stem("nul"), "_nul");
        assert_eq!(sanitize_stem("COM1.backup"), "_COM1.backup");
        assert_eq!(sanitize_stem("lpt9"), "_lpt9");
    }

    #[test]
    fn replaces_invalid_ntfs_chars_and_trims_trailing_dots() {
        assert_eq!(sanitize_stem("my<bad>file|name?...  "), "my_bad_file_name_");
        assert_eq!(sanitize_stem("clip... "), "clip");
        assert_eq!(sanitize_stem("   ...   "), "clip");
    }

    #[test]
    fn handles_control_chars_and_normal_names() {
        assert_eq!(sanitize_stem("hello\x00world\n"), "hello_world");
        assert_eq!(sanitize_stem("valorant_ace_2026"), "valorant_ace_2026");
    }
}
