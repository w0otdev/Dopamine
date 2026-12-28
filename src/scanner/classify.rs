#[cfg(test)]
use super::paths::normalize_key;
use crate::model::Category;
#[cfg(test)]
use std::path::{Path, PathBuf};

const MIN_INSTALLER_BYTES: u64 = 1_048_576; // 1 MB
#[cfg(test)]
pub fn is_within_whitelisted_roots(path: &Path, roots: &[PathBuf]) -> bool {
    let p_key = normalize_key(path);
    roots.iter().any(|root| {
        let r_key = normalize_key(root);
        p_key == r_key || p_key.starts_with(&format!("{r_key}\\"))
    })
}

#[inline]
fn is_installer_ext_bytes(ext_lower: &[u8]) -> bool {
    matches!(
        ext_lower,
        b"exe" | b"msi" | b"msix" | b"msp" | b"iso" | b"appx" | b"appxbundle" | b"cab" | b"nupkg"
    )
}

#[inline]
pub(super) fn classify_extension_bytes(ext_lower: &[u8]) -> Category {
    match ext_lower {
        b"jpg" | b"jpeg" | b"png" | b"gif" | b"webp" | b"heic" | b"heif" | b"bmp" | b"tiff"
        | b"tif" | b"raw" | b"cr2" | b"nef" | b"arw" | b"dng" | b"svg" | b"avif" | b"ico"
        | b"mp4" | b"mov" | b"mkv" | b"avi" | b"wmv" | b"webm" | b"m4v" | b"flv" | b"mpg"
        | b"mpeg" | b"ts" | b"mp3" | b"wav" | b"flac" | b"aac" | b"m4a" | b"ogg" | b"opus"
        | b"wma" | b"aiff" | b"mid" | b"midi" => Category::Media,
        b"exe" | b"msi" | b"msix" | b"appx" | b"dll" | b"sys" | b"pak" | b"asar" | b"bin"
        | b"dat" | b"db" | b"sqlite" | b"sqlite3" | b"ldb" | b"vdf" | b"nupkg" | b"vhdx" => {
            Category::Apps
        }
        b"rs" | b"py" | b"js" | b"tsbuildinfo" | b"tsx" | b"jsx" | b"c" | b"cpp" | b"h"
        | b"hpp" | b"go" | b"java" | b"cs" | b"rlib" | b"rmeta" | b"pdb" | b"obj" | b"lib"
        | b"wasm" => Category::Developer,
        _ => Category::Documents,
    }
}

pub(crate) fn classify_path_category(path: &std::path::Path) -> Category {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return Category::Documents;
    };
    let bytes = ext.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 {
        return Category::Documents;
    }
    let mut lower = [0u8; 16];
    for (i, &b) in bytes.iter().enumerate() {
        lower[i] = b.to_ascii_lowercase();
    }
    classify_extension_bytes(&lower[..bytes.len()])
}

#[cfg(test)]
pub fn classify_extension(ext: &str) -> Category {
    let bytes = ext.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 {
        return Category::Documents;
    }
    let mut lower = [0u8; 16];
    for (i, &b) in bytes.iter().enumerate() {
        lower[i] = b.to_ascii_lowercase();
    }
    classify_extension_bytes(&lower[..bytes.len()])
}

#[inline]
pub(super) fn classify_file_u16(name: &[u16], len: u64, in_downloads: bool) -> (Category, bool) {
    let Some(dot) = name.iter().rposition(|&c| c == b'.' as u16) else {
        return (Category::Documents, false);
    };
    let ext = &name[dot + 1..];
    if ext.is_empty() || ext.len() > 16 {
        return (Category::Documents, false);
    }
    let mut lower = [0u8; 16];
    for (i, &w) in ext.iter().enumerate() {
        if w > 0x7F {
            return (Category::Documents, false);
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    let ext_slice = &lower[..ext.len()];
    if in_downloads && len >= MIN_INSTALLER_BYTES && is_installer_ext_bytes(ext_slice) {
        return (Category::Installers, true);
    }
    (classify_extension_bytes(ext_slice), false)
}

#[inline]
pub(super) fn is_dev_dir_name_u16(name: &[u16]) -> bool {
    if name.len() < 4 || name.len() > 12 {
        return false;
    }
    let mut lower = [0u8; 12];
    for (i, &w) in name.iter().enumerate() {
        if w > 0x7F {
            return false;
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    matches!(
        &lower[..name.len()],
        b"node_modules"
            | b"target"
            | b".git"
            | b".venv"
            | b"venv"
            | b"__pycache__"
            | b".next"
            | b".gradle"
    )
}

pub(super) const MARKER_CARGO_OR_POM: u8 = 1 << 0;
pub(super) const MARKER_PACKAGE_JSON: u8 = 1 << 1;
pub(super) const MARKER_GRADLE_OR_CMAKE: u8 = 1 << 2;
pub(super) const MARKER_PYTHON: u8 = 1 << 3;
pub(super) const MARKER_DOTNET: u8 = 1 << 4;
pub(super) const MARKER_ASAR: u8 = 1 << 5;

#[inline]
pub(super) fn ends_with_ignore_ascii_case_u16(name: &[u16], suffix_lower: &[u8]) -> bool {
    if name.len() < suffix_lower.len() {
        return false;
    }
    let tail = &name[name.len() - suffix_lower.len()..];
    for (&w, &sb) in tail.iter().zip(suffix_lower.iter()) {
        if w > 0x7F || (w as u8).to_ascii_lowercase() != sb {
            return false;
        }
    }
    true
}

#[inline]
pub(super) fn update_dir_markers_u16(name: &[u16], markers: &mut u8) {
    if ends_with_ignore_ascii_case_u16(name, b".asar") {
        *markers |= MARKER_ASAR;
    }
    if ends_with_ignore_ascii_case_u16(name, b".csproj")
        || ends_with_ignore_ascii_case_u16(name, b".fsproj")
        || ends_with_ignore_ascii_case_u16(name, b".sln")
    {
        *markers |= MARKER_DOTNET;
    }
    if name.len() < 6 || name.len() > 17 {
        return;
    }
    let mut lower = [0u8; 17];
    for (i, &w) in name.iter().enumerate() {
        if w > 0x7F {
            return;
        }
        lower[i] = (w as u8).to_ascii_lowercase();
    }
    match &lower[..name.len()] {
        b"cargo.toml" | b"pom.xml" => *markers |= MARKER_CARGO_OR_POM,
        b"package.json" => *markers |= MARKER_PACKAGE_JSON,
        b"build.gradle"
        | b"build.gradle.kts"
        | b"settings.gradle"
        | b"settings.gradle.kts"
        | b"cmakelists.txt" => *markers |= MARKER_GRADLE_OR_CMAKE,
        b"pyproject.toml" | b"requirements.txt" | b"setup.py" => *markers |= MARKER_PYTHON,
        _ => {}
    }
}

pub fn is_app_bundle_path(dir_path: &str) -> bool {
    let lower = dir_path.to_ascii_lowercase();
    lower.contains("\\resources\\app")
        || lower.contains(".asar.unpacked")
        || lower.contains("\\program files")
        || lower.contains("\\appdata\\")
        || lower.contains("\\.gemini\\")
        || lower.contains("\\.vscode")
        || lower.contains("\\.cursor\\")
        || lower.contains("\\.antigravity")
}

pub fn is_verified_build_subdir(name_lower: &str, markers: u8) -> bool {
    if (markers & MARKER_ASAR) != 0 {
        return false;
    }
    match name_lower {
        "target" => (markers & MARKER_CARGO_OR_POM) != 0,
        "node_modules" | ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".vite"
        | ".parcel-cache" | "dist" => (markers & MARKER_PACKAGE_JSON) != 0,
        ".gradle" | "build" => (markers & MARKER_GRADLE_OR_CMAKE) != 0,
        // Virtual environments are kept: they can hold packages that are hard to reinstall.
        "__pycache__" => true,
        "obj" => (markers & MARKER_DOTNET) != 0,
        _ => false,
    }
}
