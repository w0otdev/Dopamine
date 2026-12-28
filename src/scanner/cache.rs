use super::browser;
use super::classify::ends_with_ignore_ascii_case_u16;
use super::discovery::{discover_dynamic_caches_under, Discovery, Listing};
use super::paths::{
    contains_auth_or_session_path, has_claimed_or_excluded, is_reparse_or_cloud_only, normalize_key,
};
use crate::model::Category;
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn is_universal_cache_dirname(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "cache"
            | "cache_data"
            | "code cache"
            | "gpucache"
            | "dawncache"
            | "dawngraphitecache"
            | "dawnwebgpucache"
            | "grshadercache"
            | "shadercache"
            | "cacheddata"
            | "cachedextensionvsixs"
            | "cache2"
            | "startupcache"
            | "jumplistcache"
            | "shader-cache"
            | "htmlcache"
            | "media cache"
            | "browsermetrics"
            | "imagecache"
            | "stickercache"
            | "mediacache"
            | "squirreltemp"
    )
}

pub(super) fn is_file_in_use(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_reparse_or_cloud_only(meta.file_attributes()) => {
            // An exclusive read detects an existing writer. An inaccessible
            // lock also means we cannot establish that the profile is idle.
            OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(path)
                .is_err()
        }
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn profile_locked(dir: &Path) -> bool {
    is_file_in_use(&dir.join("lockfile")) || is_file_in_use(&dir.join("parent.lock"))
}

fn cache_locked(cache_dir: &Path, ancestor_locked: impl FnMut(&Path) -> bool) -> bool {
    let leaf = cache_dir.file_name().unwrap_or_default();
    if [
        "reports",
        "browsermetrics",
        "crashes",
        "logs",
        "log",
        "temp",
    ]
    .iter()
    .any(|name| leaf.eq_ignore_ascii_case(name))
    {
        return false;
    }
    if cache_dir.ancestors().skip(1).take(4).any(ancestor_locked) {
        return true;
    }
    let busy = |base: &Path| {
        ["data_0", "index", "the-real-index", "LOCK"]
            .iter()
            .any(|name| is_file_in_use(&base.join(name)))
    };
    if busy(cache_dir) {
        return true;
    }
    // Most stores have no nested Cache_Data. Avoid four failed opens for
    // such stores and keep inaccessible or redirected folders out of scope.
    let data = cache_dir.join("Cache_Data");
    match fs::symlink_metadata(&data) {
        Ok(meta) => {
            !meta.is_dir() || is_reparse_or_cloud_only(meta.file_attributes()) || busy(&data)
        }
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

pub fn is_browser_cache_in_use(cache_dir: &Path) -> bool {
    cache_locked(cache_dir, profile_locked)
}

pub(super) fn finalize_non_nested_roots(
    mut candidates: Vec<PathBuf>,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    candidates.sort_unstable_by(|a, b| {
        a.as_os_str()
            .len()
            .cmp(&b.as_os_str().len())
            .then_with(|| a.cmp(b))
    });
    // Sibling stores share profile locks. Cache those reads only during
    // discovery. Every cleanup probes the live profile again.
    let mut profiles = HashMap::new();
    let mut claimed = HashSet::new();
    let mut out = Vec::new();
    for path in candidates {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let key = normalize_key(&path);
        if has_claimed_or_excluded(&key, &claimed) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir()
            && !is_reparse_or_cloud_only(meta.file_attributes())
            && !contains_auth_or_session_path(&path)
            && !cache_locked(&path, |dir| {
                if let Some(&busy) = profiles.get(dir) {
                    return busy;
                }
                let busy = profile_locked(dir);
                profiles.insert(dir.to_owned(), busy);
                busy
            })
        {
            claimed.insert(key);
            out.push(path);
        }
    }
    out
}

/// The Windows installation and the current account can live on different
/// volumes. Build system targets only for the actual Windows drive.
pub(super) fn system_cache_roots(
    windows: &Path,
    drive_root: &str,
    deep_mode: bool,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        windows.join("Temp"),
        windows.join("Logs"),
        windows.join("Panther"),
        windows.join("Minidump"),
        windows.join("LiveKernelReports"),
        windows.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache"),
        PathBuf::from(format!(r"{drive_root}ProgramData\Microsoft\Windows\WER\ReportArchive")),
        PathBuf::from(format!(r"{drive_root}ProgramData\Microsoft\Windows\WER\ReportQueue")),
        PathBuf::from(format!(r"{drive_root}ProgramData\Microsoft\Windows\WER\Temp")),
        PathBuf::from(format!(r"{drive_root}ProgramData\Microsoft\Windows\DeliveryOptimization\Cache")),
    ];
    for folder in ["Program Files", "Program Files (x86)"] {
        let base = Path::new(drive_root).join(folder);
        candidates.push(base.join(r"Google\GoogleUpdater\crx_cache"));
        candidates.push(base.join(r"Google\Update\Download"));
        candidates.push(base.join(r"Microsoft\EdgeUpdate\Download"));
    }
    if deep_mode {
        candidates.push(windows.join(r"ServiceProfiles\LocalService\AppData\Local\FontCache"));
        let nvidia = Path::new(drive_root).join(r"ProgramData\NVIDIA Corporation");
        candidates.push(nvidia.join("Downloader"));
        candidates.push(nvidia.join("NV_Cache"));
    }
    finalize_non_nested_roots(candidates, cancel)
}

pub(super) fn discover_safe_cache_roots(
    user_profile: &Path,
    local_appdata: &Path,
    appdata: &Path,
    deep_mode: bool,
    cancel: &AtomicBool,
) -> Discovery {
    let mut candidates = vec![
        local_appdata.join("Temp"),
        local_appdata.join("CrashDumps"),
        local_appdata.join("SquirrelTemp"),
        local_appdata.join("cache"),
        local_appdata.join("D3DSCache"),
        local_appdata.join("NVIDIA").join("DXCache"),
        local_appdata.join("NVIDIA").join("GLCache"),
        local_appdata.join("NVIDIA Corporation").join("NV_Cache"),
        local_appdata.join("AMD").join("DxCache"),
        local_appdata.join("AMD").join("GLCache"),
        local_appdata.join("Intel").join("ShaderCache"),
        local_appdata.join("Spotify").join("Data"),
        local_appdata.join("Spotify").join("Browser"),
        local_appdata.join("Steam").join("htmlcache"),
        local_appdata
            .join("Steam")
            .join("appcache")
            .join("httpcache"),
        local_appdata.join("DiscordPhoenix").join("crashes"),
        local_appdata.join("DiscordPhoenix").join("logs"),
        local_appdata
            .join("Microsoft")
            .join("Windows")
            .join("INetCache"),
        local_appdata
            .join("Microsoft")
            .join("Windows")
            .join("WER")
            .join("ReportArchive"),
        local_appdata
            .join("Microsoft")
            .join("Windows")
            .join("WER")
            .join("ReportQueue"),
        user_profile.join(".thumbnails"),
        local_appdata
            .join("Google")
            .join("GoogleUpdater")
            .join("crx_cache"),
        local_appdata.join("Google").join("Update").join("Download"),
        local_appdata
            .join("Microsoft")
            .join("EdgeUpdate")
            .join("Download"),
    ];

    for zalo_base in [
        local_appdata.join("ZaloPC"),
        appdata.join("ZaloData"),
        local_appdata.join("Zalo"),
    ] {
        for leaf in [
            "Cache",
            "GPUCache",
            "Code Cache",
            "DawnCache",
            "ImageCache",
            "StickerCache",
            "MediaCache",
            "Temp",
            "Log",
            "Logs",
        ] {
            candidates.push(zalo_base.join(leaf));
        }
    }

    if deep_mode {
        candidates.extend(deep_cache_candidates(local_appdata, appdata, cancel));
    }
    let mut discovered =
        discover_dynamic_caches_under(&[local_appdata, appdata], &candidates, cancel);
    if cancel.load(Ordering::Relaxed) {
        return Discovery::default();
    }
    candidates.append(&mut discovered.roots);
    for root in finalize_non_nested_roots(candidates, cancel) {
        if cancel.load(Ordering::Relaxed) {
            return Discovery::default();
        }
        let stores = browser::stores(&root, user_profile);
        if stores.is_empty() {
            discovered.roots.push(root);
            continue;
        }
        for name in stores {
            let store = root.join(name);
            if browser::available(&store, user_profile) && !is_browser_cache_in_use(&store) {
                discovered.roots.push(store);
            }
        }
    }
    discovered
}

pub(super) fn discover_uwp_package_caches(
    local_appdata: &Path,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    let packages = local_appdata.join("Packages");
    if !fs::symlink_metadata(&packages)
        .is_ok_and(|m| m.is_dir() && !is_reparse_or_cloud_only(m.file_attributes()))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&packages) else {
        return out;
    };
    for entry in entries.flatten() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if is_reparse_or_cloud_only(meta.file_attributes()) || !meta.is_dir() {
            continue;
        }
        let pkg = entry.path();
        for sub in [
            pkg.join("TempState"),
            pkg.join("AC").join("Temp"),
            pkg.join("AC").join("INetCache"),
        ] {
            if sub.is_dir() && !contains_auth_or_session_path(&sub) {
                out.push(sub);
            }
        }
    }
    out
}

pub fn discover_windows_shell_caches(local_appdata: &Path) -> Vec<(PathBuf, u64)> {
    let explorer = local_appdata
        .join("Microsoft")
        .join("Windows")
        .join("Explorer");
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&explorer) else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if is_reparse_or_cloud_only(meta.file_attributes()) || !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !lower.ends_with(".db")
            || !(lower.starts_with("thumbcache_") || lower.starts_with("iconcache_"))
        {
            continue;
        }
        let fp = entry.path();
        if !contains_auth_or_session_path(&fp) {
            out.push((fp, meta.len()));
        }
    }
    out
}

fn deep_cache_candidates(
    local_appdata: &Path,
    appdata: &Path,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        local_appdata.join("AMD").join("DxcCache"),
        local_appdata.join("AMD").join("VkCache"),
        appdata
            .join("Adobe")
            .join("Common")
            .join("Media Cache Files"),
        appdata.join("Adobe").join("Common").join("Media Cache"),
        appdata.join("Adobe").join("Common").join("Peak Files"),
        local_appdata
            .join("Adobe")
            .join("Common")
            .join("Media Cache Files"),
        local_appdata
            .join("Adobe")
            .join("Common")
            .join("Media Cache"),
        local_appdata
            .join("Adobe")
            .join("Common")
            .join("Peak Files"),
        local_appdata
            .join("Riot Games")
            .join("Riot Client")
            .join("Logs"),
    ];

    let epic_saved = local_appdata.join("EpicGamesLauncher").join("Saved");
    if epic_saved.is_dir() {
        candidates.push(epic_saved.join("Logs"));
        if let Ok(entries) = fs::read_dir(&epic_saved) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir()
                    && entry
                        .file_name()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .starts_with("webcache")
                {
                    candidates.push(p);
                }
            }
        }
    }

    candidates.extend(discover_uwp_package_caches(local_appdata, cancel));
    candidates
}

fn deep_dev_cache_candidates(user_profile: &Path, local_appdata: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![
        local_appdata.join("Android").join("Sdk").join(".temp"),
        user_profile.join(".android").join("cache"),
        user_profile.join(".android").join("build-cache"),
        local_appdata.join("Docker").join("log"),
        user_profile.join(".docker").join("buildx"),
        local_appdata.join("pip").join("http"),
        local_appdata.join("pip").join("wheels"),
    ];

    let jetbrains = local_appdata.join("JetBrains");
    if let Ok(entries) = fs::read_dir(&jetbrains) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                candidates.push(p.join("caches"));
                candidates.push(p.join("log"));
            }
        }
    }

    let vs_root = local_appdata.join("Microsoft").join("VisualStudio");
    if let Ok(entries) = fs::read_dir(&vs_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                candidates.push(p.join("ComponentModelCache"));
            }
        }
    }

    candidates
}

pub(super) fn discover_squirrel_nupkg_files(
    local_appdata: &Path,
    listings: &HashMap<String, Listing>,
    cancel: &AtomicBool,
) -> Vec<(String, PathBuf, u64)> {
    let mut out = Vec::new();
    let Ok(app_dirs) = fs::read_dir(local_appdata) else {
        return out;
    };
    for entry in app_dirs.flatten() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() || is_reparse_or_cloud_only(meta.file_attributes()) {
            continue;
        }
        // Skip a failed metadata lookup per application with no package store.
        // Positive hits and unlisted folders still get the live safety checks.
        let app = entry.path();
        if let Some(listing) = app.to_str().and_then(|path| listings.get(path)) {
            if !listing.children().any(|name| {
                name.len() == b"packages".len()
                    && ends_with_ignore_ascii_case_u16(name, b"packages")
            }) {
                continue;
            }
        }
        let packages_dir = app.join("packages");
        if !fs::symlink_metadata(&packages_dir)
            .is_ok_and(|m| m.is_dir() && !is_reparse_or_cloud_only(m.file_attributes()))
        {
            continue;
        }
        let app_name = entry.file_name().to_string_lossy().into_owned();
        let Ok(pkg_entries) = fs::read_dir(&packages_dir) else {
            continue;
        };
        for f in pkg_entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return out;
            }
            let Ok(meta) = f.metadata() else {
                continue;
            };
            if is_reparse_or_cloud_only(meta.file_attributes())
                || !meta.is_file()
                || meta.len() == 0
            {
                continue;
            }
            let fp = f.path();
            let is_nupkg = fp
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("nupkg"))
                .unwrap_or(false);
            if is_nupkg && !contains_auth_or_session_path(&fp) {
                out.push((app_name.clone(), fp, meta.len()));
            }
        }
    }
    out
}

pub(super) fn discover_clearable_dev_cache_roots(
    user_profile: &Path,
    local_appdata: &Path,
    appdata: &Path,
    deep_mode: bool,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    let mut candidates = vec![
        local_appdata.join("Mozilla").join("sccache"),
        user_profile.join(".cargo").join("registry").join("cache"),
        user_profile.join(".cargo").join("registry").join("src"),
        user_profile.join(".cargo").join("git").join("checkouts"),
        user_profile.join(".rustup").join("downloads"),
        user_profile.join(".rustup").join("tmp"),
        user_profile.join(".gradle").join("caches"),
        user_profile.join(".gradle").join("wrapper").join("dists"),
        user_profile.join(".gradle").join("daemon"),
        user_profile.join(".nuget").join("packages"),
        user_profile.join(".npm").join("_cacache"),
        user_profile.join(".conda").join("pkgs"),
        user_profile
            .join("go")
            .join("pkg")
            .join("mod")
            .join("cache"),
        local_appdata.join("pip").join("Cache"),
        local_appdata.join("uv").join("cache"),
        local_appdata.join("npm-cache"),
        appdata.join("npm-cache"),
        local_appdata.join("Yarn").join("Cache"),
        local_appdata.join("pnpm").join("store"),
        local_appdata.join("pnpm-cache"),
        local_appdata.join("NuGet").join("v3-cache"),
        local_appdata.join("go-build"),
        local_appdata.join("bun").join("install").join("cache"),
        user_profile.join(".bun").join("install").join("cache"),
        local_appdata.join("ms-playwright"),
        local_appdata.join("electron").join("Cache"),
        local_appdata.join("electron-builder").join("Cache"),
        local_appdata.join("node-gyp").join("Cache"),
        local_appdata.join("pypoetry").join("Cache"),
        local_appdata.join("ruff").join("cache"),
        local_appdata.join("deno").join("deps"),
        local_appdata.join("deno").join("gen"),
        // Safe AI & model caches (never chats, brain artifacts, auth, or user models)
        user_profile.join(".cache").join("huggingface"),
        user_profile.join(".cache").join("torch"),
        user_profile.join(".cache").join("whisper"),
        user_profile.join(".cache").join("ms-playwright"),
        local_appdata.join("huggingface").join("hub"),
        local_appdata.join("torch"),
        local_appdata.join("Ollama").join("updates"),
        user_profile.join(".gemini").join("cache"),
        user_profile.join(".gemini").join("logs"),
        user_profile.join(".codex").join("cache"),
        user_profile.join(".codex").join(".tmp"),
        user_profile.join(".codex").join("tmp"),
        user_profile.join(".claude").join("debug"),
        user_profile.join(".claude").join("cache"),
    ];
    if deep_mode {
        candidates.extend(deep_dev_cache_candidates(user_profile, local_appdata));
    }
    finalize_non_nested_roots(candidates, cancel)
}

pub fn classify_cache_category(path: &Path, is_dev_cache: bool) -> Category {
    if is_dev_cache {
        return Category::Developer;
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("-updater")
        || lower.contains("googleupdater")
        || lower.contains("\\google\\update\\download")
        || lower.contains("edgeupdate")
        || lower.contains("squirreltemp")
        || lower.contains("softwaredistribution")
        || lower.contains("deliveryoptimization")
        || lower.contains("\\nvidia corporation\\downloader")
        || lower.contains("\\$windows.~bt")
        || lower.contains("\\$windows.~ws")
    {
        return Category::Installers;
    }
    if lower.contains("\\code\\")
        || lower.contains("\\cursor\\")
        || lower.contains("\\antigravity")
        || lower.contains("\\codex")
        || lower.ends_with("\\.cache")
        || lower.ends_with("\\appdata\\local\\cache")
    {
        return Category::Developer;
    }
    if [
        "\\google\\chrome",
        "\\microsoft\\edge",
        "\\bravesoftware",
        "\\opera",
        "\\vivaldi",
        "\\helium",
        "\\imput\\",
        "\\mozilla\\firefox",
        "\\zen\\",
        "\\floorp",
        "\\waterfox",
        "\\coccoc",
        "\\arc\\",
        "\\zalo",
        "\\discord",
        "\\telegram",
        "\\ayugram",
        "\\messenger",
        "\\slack",
        "\\whatsapp",
        "\\teams",
        "\\steam\\htmlcache",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Category::SocialBrowser;
    }
    if [
        "\\spotify\\",
        "\\.thumbnails",
        "\\adobe",
        "\\capcut",
        "\\obs",
        "\\davinci",
        "\\blender",
        "\\steam\\appcache\\httpcache",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Category::Media;
    }
    Category::Caches
}

pub(super) fn is_social_or_browser_app_dirname(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "google"
            | "chrome"
            | "imput"
            | "helium"
            | "mozilla"
            | "firefox"
            | "bravesoftware"
            | "brave-browser"
            | "opera software"
            | "vivaldi"
            | "waterfox"
            | "floorp"
            | "zalopc"
            | "zalodata"
            | "zalo"
            | "discord"
            | "discordphoenix"
            | "telegram desktop"
            | "ayugram"
            | "whatsapp"
            | "messenger"
            | "teams"
            | "slack"
            | "coccoc"
            | "arc"
            | "zen"
            | "edge"
    )
}

pub(super) fn cache_display_label(path: &Path, local_appdata: &Path, appdata: &Path) -> String {
    let lower_full = path.to_string_lossy().to_ascii_lowercase();
    if lower_full.contains("googleupdater") || lower_full.contains("\\google\\update\\") {
        return "GoogleUpdater".to_string();
    }
    if lower_full.contains("edgeupdate") {
        return "EdgeUpdate".to_string();
    }
    if lower_full.contains("deliveryoptimization") || lower_full.contains("softwaredistribution") {
        return "Windows Update".to_string();
    }
    if lower_full.contains("\\windows\\logs") {
        return "Windows Logs".to_string();
    }
    if lower_full.contains("\\windows\\prefetch") {
        return "Prefetch".to_string();
    }
    if lower_full.contains("\\windows\\panther") {
        return "Setup Logs".to_string();
    }
    if lower_full.contains("\\windows\\minidump")
        || lower_full.contains("livekernelreports")
        || lower_full.contains("\\wer\\")
        || lower_full.ends_with("\\crashdumps")
    {
        return "Crash Dumps".to_string();
    }
    if lower_full.contains("\\nvidia corporation\\downloader") {
        return "NVIDIA Drivers".to_string();
    }
    if lower_full.contains("\\$windows.~bt") || lower_full.contains("\\$windows.~ws") {
        return "Windows Upgrade".to_string();
    }
    if lower_full.contains("\\fontcache") {
        return "Font Cache".to_string();
    }
    if lower_full.contains("\\packages\\") {
        return "Store Apps".to_string();
    }
    if lower_full.contains("\\adobe\\common\\") {
        return "Adobe Media Cache".to_string();
    }
    if lower_full.contains("\\epicgameslauncher\\") {
        return "Epic Games".to_string();
    }
    if lower_full.contains("\\riot games\\") {
        return "Riot Client".to_string();
    }

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    if is_universal_cache_dirname(&lower)
        || matches!(
            lower.as_str(),
            "data" | "browser" | "reports" | "crashes" | "logs" | "log" | "download"
        )
    {
        for base in [local_appdata, appdata] {
            if let Ok(rel) = path.strip_prefix(base) {
                let mut comps = rel.components();
                if let Some(first) = comps.next() {
                    let app_name = first.as_os_str().to_string_lossy().into_owned();
                    if !app_name.is_empty() {
                        let first_lower = app_name.to_ascii_lowercase();
                        if matches!(
                            first_lower.as_str(),
                            "google" | "mozilla" | "bravesoftware" | "microsoft" | "imput"
                        ) {
                            if let Some(second) = comps.next() {
                                let sub = second.as_os_str().to_string_lossy().into_owned();
                                let sub_lower = sub.to_ascii_lowercase();
                                if !sub.is_empty() && !is_universal_cache_dirname(&sub_lower) {
                                    return if sub_lower == "brave-browser" {
                                        "Brave".to_string()
                                    } else {
                                        sub
                                    };
                                }
                            }
                        }
                        return if app_name.eq_ignore_ascii_case("imput") {
                            "Helium".to_string()
                        } else {
                            app_name
                        };
                    }
                }
            }
        }
        if lower == "download" {
            return "Windows Update".to_string();
        }
        if let Some(parent) = path.parent().and_then(|p| p.file_name()) {
            return parent.to_string_lossy().into_owned();
        }
    }
    name
}
