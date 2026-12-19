//! Only browser-owned, rebuildable stores qualify for the one-click action.
//! The general scanner also finds folders called Cache inside arbitrary apps.

use super::{is_file_in_use, is_reparse_or_cloud_only};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

const CHROMIUM_ROOTS: &[&str] = &[
    r"Google\Chrome\User Data",
    r"Microsoft\Edge\User Data",
    r"BraveSoftware\Brave-Browser\User Data",
    r"Vivaldi\User Data",
    r"imput\Helium\User Data",
    r"CocCoc\Browser\User Data",
];

fn local_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_dir() && !is_reparse_or_cloud_only(meta.file_attributes()))
}

/// Each entry is a data store inside the browser's cache folder. Keep the
/// parent and any unrelated siblings out of both the estimate and the job.
pub(super) fn stores(root: &Path, user: &Path) -> &'static [&'static str] {
    if !user.is_absolute() || root.to_str().is_none() {
        return &[];
    }
    let Ok(relative) = root.strip_prefix(user.join(r"AppData\Local")) else {
        return &[];
    };
    let Some(profile) = relative.parent() else {
        return &[];
    };
    let Some(browser) = profile.parent() else {
        return &[];
    };
    let name = profile.file_name().unwrap_or_default();
    let leaf = relative.file_name().unwrap_or_default();
    if browser.as_os_str().eq_ignore_ascii_case(r"Mozilla\Firefox\Profiles")
        && leaf.eq_ignore_ascii_case("cache2")
        && name.to_str().is_some_and(|s| s.contains('.') && !s.starts_with('.'))
    {
        return &["entries"];
    }

    let known_browser = CHROMIUM_ROOTS.iter().any(|path| browser.as_os_str().eq_ignore_ascii_case(*path));
    let known_profile = name.eq_ignore_ascii_case("Default")
        || name.to_str().and_then(|s| s.strip_prefix("Profile "))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if known_browser && known_profile {
        if leaf.eq_ignore_ascii_case("Cache") {
            return &["Cache_Data"];
        }
        if leaf.eq_ignore_ascii_case("Code Cache") {
            return &["js", "wasm"];
        }
    }
    &[]
}

pub(super) fn recognized_cache(store: &Path, user: &Path) -> bool {
    let Some(root) = store.parent() else { return false };
    let name = store.file_name().unwrap_or_default();
    stores(root, user).iter().any(|entry| name.eq_ignore_ascii_case(*entry))
}

pub(super) fn available(store: &Path, user: &Path) -> bool {
    let Some(root) = store.parent() else { return false };
    if !recognized_cache(store, user) || !local_directory(root) || !local_directory(store) {
        return false;
    }
    if store.file_name().is_some_and(|name| name.eq_ignore_ascii_case("entries")) {
        let Some(profile) = root.parent().and_then(Path::file_name) else { return false };
        let lock = user.join(r"AppData\Roaming\Mozilla\Firefox\Profiles").join(profile).join("parent.lock");
        return !is_file_in_use(&lock);
    }
    !is_file_in_use(&store.join(r"index-dir\the-real-index"))
}
