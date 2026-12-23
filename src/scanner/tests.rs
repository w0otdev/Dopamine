use super::cache::{
    cache_display_label, classify_cache_category, discover_squirrel_nupkg_files,
    discover_uwp_package_caches, discover_windows_shell_caches, finalize_non_nested_roots,
    is_browser_cache_in_use,
};
use super::classify::{
    classify_extension, classify_file_u16, is_app_bundle_path, is_dev_dir_name_u16,
    is_verified_build_subdir, is_within_whitelisted_roots, MARKER_ASAR, MARKER_CARGO_OR_POM,
    MARKER_DOTNET, MARKER_GRADLE_OR_CMAKE, MARKER_PACKAGE_JSON, MARKER_PYTHON,
};
use super::cleanup::run_clear_selected_sync;
use super::deletion::{delete_path_checked, recycle_verified_duplicate};
use super::discovery::discover_dynamic_caches_under;
use super::duplicates::{find_duplicate_files, DUP_BUFFER_BYTES};
use super::paths::{
    build_extended_file_path, build_extended_search_pattern, contains_auth_or_session_path,
    is_path_admin_protected, is_reparse_or_cloud_only, normalize_key, normalize_str_key_into,
    parse_recycle_i_file, shorten_path_str, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN,
};
use super::scan::run_scan_sync;
use crate::model::{Category, CleanItem, CleanTarget};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[test]
fn non_ascii_paths_do_not_panic_and_keys_match() {
    let profile = Path::new(r"C:\Users\Việt");
    assert_eq!(shorten_path_str(r"C:\Users\Việt\a", Some(profile)), r"~\a");
    assert_eq!(
        shorten_path_str(r"D:\Phim Việt\x", Some(profile)),
        r"D:\Phim Việt\x"
    );
    let p = Path::new(r"C:\Users\Việt\App/Data\");
    let mut key = String::new();
    normalize_str_key_into(&p.to_string_lossy(), &mut key);
    assert_eq!(key, normalize_key(p));
}

#[test]
fn reparse_and_cloud_attributes_detected() {
    assert!(!is_reparse_or_cloud_only(0x20));
    assert!(is_reparse_or_cloud_only(FILE_ATTRIBUTE_REPARSE_POINT));
    assert!(is_reparse_or_cloud_only(
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    ));
    assert!(is_reparse_or_cloud_only(FILE_ATTRIBUTE_RECALL_ON_OPEN));
}

#[test]
fn zero_logout_denylist_protects_all_sessions_and_allows_caches() {
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Cookies"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Login Data"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Local Storage\leveldb"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\IndexedDB"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Roaming\Mozilla\Firefox\Profiles\abc\cookies.sqlite"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Roaming\Mozilla\Firefox\Profiles\abc\logins.json"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\DiscordPhoenix\accounts\token.json"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\ZaloPC\zalo.db"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Service Worker\ScriptCache"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Service Worker\CacheStorage"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Shared Dictionary\cache"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\WebStorage\104\CacheStorage"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Extensions\abc\cache"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\DNR Extension Rules"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Local Extension Settings\abc"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\component_crx_cache"
    )));
    assert!(contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\extensions_crx_cache"
    )));

    assert!(!contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\GPUCache"
    )));
    assert!(!contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data"
    )));
    assert!(!contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\imput\Helium\User Data\Default\Code Cache"
    )));
    assert!(!contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\ZaloPC\ImageCache"
    )));
    assert!(!contains_auth_or_session_path(Path::new(
        r"C:\Users\w\AppData\Local\Mozilla\Firefox\Profiles\abc\cache2"
    )));
}

#[test]
fn locked_browser_profile_cache_is_skipped_on_scan_and_delete() {
    let base = std::env::temp_dir().join(format!("dopamine_lock_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let user_data = base.join("User Data");
    let cache_dir = user_data.join("Default").join("Cache");
    let cache_data = cache_dir.join("Cache_Data");
    fs::create_dir_all(&cache_data).unwrap();
    let cached_entry = cache_data.join("f_000001");
    fs::write(&cached_entry, b"cached_http_payload").unwrap();

    let lockfile = user_data.join("lockfile");
    let lock_handle = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&lockfile)
        .unwrap();

    assert!(is_browser_cache_in_use(&cache_dir));

    let items = vec![CleanItem {
        id: "dir:locked".to_string(),
        category: Category::SocialBrowser,
        bytes: 19,
        requires_admin: false,
        target: CleanTarget::CacheDir(cache_dir.clone()),
    }];
    let cancel = Arc::new(AtomicBool::new(false));
    let summary = run_clear_selected_sync(
        items.clone(),
        "C:\\".to_string(),
        cancel.clone(),
        |_, _, _, _| {},
    );
    assert_eq!(summary.bytes_freed, 0);
    assert!(
        cached_entry.is_file(),
        "locked live browser cache must stay untouched"
    );

    drop(lock_handle);
    assert!(!is_browser_cache_in_use(&cache_dir));

    let summary2 = run_clear_selected_sync(items, "C:\\".to_string(), cancel, |_, _, _, _| {});
    assert!(summary2.bytes_freed >= 19);
    assert!(
        !cached_entry.exists(),
        "closed browser cache should be cleaned cleanly"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn duplicate_detector_keeps_oldest_and_flags_only_extra_copies() {
    let base = std::env::temp_dir().join(format!("dopamine_dup_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let f1 = base.join("orig.bin");
    let f2 = base.join("copy.bin");
    let f3 = base.join("diff.bin");

    let mut payload = vec![0xABu8; 1_100_000];
    fs::write(&f1, &payload).unwrap();
    std::thread::sleep(Duration::from_millis(25));
    fs::write(&f2, &payload).unwrap();
    payload[500_000] = 0xCD;
    fs::write(&f3, &payload).unwrap();

    let candidates = vec![
        (
            1_100_000,
            f1.to_string_lossy().into_owned(),
            Category::Documents,
        ),
        (
            1_100_000,
            f2.to_string_lossy().into_owned(),
            Category::Documents,
        ),
        (
            1_100_000,
            f3.to_string_lossy().into_owned(),
            Category::Documents,
        ),
    ];
    let dups = find_duplicate_files(candidates, &AtomicBool::new(false));
    assert_eq!(dups.len(), 1);
    assert_eq!(dups[0].category, Category::Documents);
    assert!(
        matches!(&dups[0].target, CleanTarget::Duplicate { path, original, .. } if path.ends_with("copy.bin") && original.ends_with("orig.bin"))
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn whitelist_prefix_check_is_strict() {
    let roots = vec![PathBuf::from(r"C:\Users\w00t\AppData\Local\Temp")];
    assert!(is_within_whitelisted_roots(
        Path::new(r"C:\Users\w00t\AppData\Local\Temp\foo.tmp"),
        &roots
    ));
    assert!(!is_within_whitelisted_roots(
        Path::new(r"C:\Users\w00t\AppData\Local\Temp2\foo.tmp"),
        &roots
    ));
    assert!(!is_within_whitelisted_roots(
        Path::new(r"C:\Users\w00t\Documents\secret.docx"),
        &roots
    ));
}

#[test]
fn parse_recycle_i_v2_extracts_filename() {
    let mut buf = vec![0u8; 28];
    buf[0..8].copy_from_slice(&2u64.to_le_bytes());
    let name: Vec<u16> = r"C:\Users\w00t\Videos\Screen recording.mp4"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    for w in name {
        buf.extend_from_slice(&w.to_le_bytes());
    }
    assert_eq!(
        parse_recycle_i_file(&buf).as_deref(),
        Some("Screen recording.mp4")
    );
}

#[test]
fn extension_classification_maps_expected_categories() {
    assert_eq!(classify_extension("png"), Category::Media);
    assert_eq!(classify_extension("MKV"), Category::Media);
    assert_eq!(classify_extension("flac"), Category::Media);
    assert_eq!(classify_extension("rs"), Category::Developer);
    assert_eq!(classify_extension("pdf"), Category::Documents);
    assert_eq!(classify_extension("pak"), Category::Apps);
    assert_eq!(classify_extension("asar"), Category::Apps);
    assert_eq!(classify_extension("sqlite"), Category::Apps);
    assert_eq!(classify_extension("ldb"), Category::Apps);
}

#[test]
fn dynamic_cache_discovery_finds_nested_app_caches() {
    let base = std::env::temp_dir().join(format!("dopamine_cache_test_{}", std::process::id()));
    let gpu = base
        .join("Helium")
        .join("User Data")
        .join("Default")
        .join("GPUCache");
    let cdata = base.join("SomeApp").join("Cache").join("Cache_Data");
    let ff = base.join("Fox").join("Profiles").join("abc").join("cache2");
    fs::create_dir_all(&gpu).unwrap();
    fs::create_dir_all(&cdata).unwrap();
    fs::create_dir_all(&ff).unwrap();
    let app = base.join("SomeApp");
    fs::write(app.join("data.bin"), b"12345").unwrap();
    fs::write(app.join("empty"), []).unwrap();
    fs::create_dir_all(app.join("Local Storage")).unwrap();

    let cancel = AtomicBool::new(false);
    let found = discover_dynamic_caches_under(&[&base], &[], &cancel);
    let listing = &found.listings[app.to_str().unwrap()];
    assert_eq!((listing.files, listing.bytes), (2, 5));
    let children: HashSet<_> = listing.children().map(String::from_utf16_lossy).collect();
    assert_eq!(
        children,
        HashSet::from(["Cache".to_owned(), "Local Storage".to_owned()])
    );
    assert!(!found
        .listings
        .contains_key(app.join("Local Storage").to_str().unwrap()));
    let norm: Vec<PathBuf> = finalize_non_nested_roots(found.roots, &cancel);
    assert!(norm.contains(&gpu));
    assert!(norm.contains(&ff));
    assert!(norm.contains(&base.join("SomeApp").join("Cache")));
    assert!(!norm.contains(&cdata));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn utf16_classifiers_match_zero_alloc() {
    let img: Vec<u16> = "vacation.JPEG".encode_utf16().collect();
    let dev_dir: Vec<u16> = "node_modules".encode_utf16().collect();
    let normal_dir: Vec<u16> = "Projects".encode_utf16().collect();
    assert_eq!(classify_file_u16(&img, 1024, false).0, Category::Media);
    assert_eq!(
        classify_file_u16(
            &"setup.exe".encode_utf16().collect::<Vec<u16>>(),
            2_000_000,
            true
        ),
        (Category::Installers, true)
    );
    assert!(is_dev_dir_name_u16(&dev_dir));
    assert!(!is_dev_dir_name_u16(&normal_dir));
}

#[test]
fn extended_search_pattern_formats_cleanly() {
    let mut buf = Vec::new();
    build_extended_search_pattern(r"C:\Program Files\", &mut buf);
    assert_eq!(
        String::from_utf16_lossy(&buf[..buf.len() - 1]),
        r"\\?\C:\Program Files\*"
    );
    build_extended_search_pattern(r"C:\", &mut buf);
    assert_eq!(String::from_utf16_lossy(&buf[..buf.len() - 1]), r"\\?\C:\*");
}

#[test]
fn parallel_delete_respects_zero_logout_and_cleans_fast() {
    let base = std::env::temp_dir().join(format!("dopamine_pdel_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    for d in 0..40 {
        let sub = base.join(format!("sub_{d:02}"));
        fs::create_dir_all(&sub).unwrap();
        for f in 0..50 {
            fs::write(sub.join(format!("f_{f:02}.tmp")), b"cache_bytes_1234").unwrap();
        }
    }

    let ro_file = base.join("readonly_cache.tmp");
    fs::write(&ro_file, b"readonly").unwrap();
    let mut perms = fs::metadata(&ro_file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro_file, perms).unwrap();

    let decoy_cookies = base.join("Cookies");
    let decoy_login = base.join("Login Data");
    fs::write(&decoy_cookies, b"session_cookie").unwrap();
    fs::write(&decoy_login, b"saved_password").unwrap();

    let items = vec![CleanItem {
        id: "test:cache".to_string(),
        category: Category::SocialBrowser,
        bytes: 2001 * 16,
        requires_admin: false,
        target: CleanTarget::CacheDir(base.clone()),
    }];

    let cancel = Arc::new(AtomicBool::new(false));
    let summary = run_clear_selected_sync(items, "C:\\".to_string(), cancel, |_, _, _, _| {});

    assert!(base.is_dir(), "root cache dir must remain");
    assert!(decoy_cookies.is_file(), "Cookies must NOT be deleted");
    assert!(decoy_login.is_file(), "Login Data must NOT be deleted");
    assert!(!ro_file.exists(), "read-only cache file must be deleted");
    for d in 0..40 {
        assert!(
            !base.join(format!("sub_{d:02}")).exists(),
            "empty subdir sub_{d:02} must be pruned"
        );
    }
    assert!(summary.bytes_freed >= 2000 * 16);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cache_category_routes_updaters_and_windows_logs_correctly() {
    assert_eq!(
        classify_cache_category(
            Path::new(r"C:\Program Files (x86)\Google\GoogleUpdater\crx_cache"),
            false
        ),
        Category::Installers
    );
    assert_eq!(
        classify_cache_category(
            Path::new(r"C:\Program Files (x86)\Microsoft\EdgeUpdate\Download"),
            false
        ),
        Category::Installers
    );
    assert_eq!(
        classify_cache_category(
            Path::new(r"C:\ProgramData\Microsoft\Windows\DeliveryOptimization\Cache"),
            false
        ),
        Category::Installers
    );
    assert_eq!(
        classify_cache_category(Path::new(r"C:\Windows\Logs"), false),
        Category::Caches
    );
    assert_eq!(
        classify_cache_category(Path::new(r"C:\Windows\Prefetch"), false),
        Category::Caches
    );
    assert_eq!(
        classify_cache_category(Path::new(r"C:\Windows\Minidump"), false),
        Category::Caches
    );
    assert_eq!(
        classify_cache_category(
            Path::new(r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive"),
            false
        ),
        Category::Caches
    );
}

#[test]
fn build_subdir_verification_requires_manifests_and_blocks_app_bundles() {
    assert!(is_verified_build_subdir("target", MARKER_CARGO_OR_POM));
    assert!(!is_verified_build_subdir("target", MARKER_PACKAGE_JSON));
    assert!(is_verified_build_subdir(
        "node_modules",
        MARKER_PACKAGE_JSON
    ));
    assert!(is_verified_build_subdir(".next", MARKER_PACKAGE_JSON));
    assert!(!is_verified_build_subdir("node_modules", 0));
    assert!(!is_verified_build_subdir(
        "node_modules",
        MARKER_PACKAGE_JSON | MARKER_ASAR
    ));
    assert!(is_verified_build_subdir(".gradle", MARKER_GRADLE_OR_CMAKE));
    assert!(!is_verified_build_subdir(".venv", MARKER_PYTHON));
    assert!(is_verified_build_subdir("obj", MARKER_DOTNET));
    assert!(is_app_bundle_path(r"D:\Antigravity IDE\resources\app"));
    assert!(is_app_bundle_path(
        r"D:\CrosshairX\resources\app.asar.unpacked"
    ));
    assert!(!is_app_bundle_path(r"D:\CodeShii\Dopamine"));
}

#[test]
fn squirrel_discovery_finds_only_nupkg_files() {
    let base = std::env::temp_dir().join(format!("dopamine_squir_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let pkgs = base.join("GitHubDesktop").join("packages");
    fs::create_dir_all(&pkgs).unwrap();
    let nupkg = pkgs.join("GitHubDesktop-4.0.0-full.nupkg");
    let releases = pkgs.join("RELEASES");
    fs::write(&nupkg, b"zip_payload_nupkg").unwrap();
    fs::write(&releases, b"SHA1 GitHubDesktop-4.0.0-full.nupkg 17").unwrap();

    let cancel = AtomicBool::new(false);
    let discovery = discover_dynamic_caches_under(&[&base], &[], &cancel);
    let found = discover_squirrel_nupkg_files(&base, &discovery.listings, &cancel);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "GitHubDesktop");
    assert_eq!(found[0].1, nupkg);
    assert!(releases.is_file());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn build_dir_clear_removes_root_directory_and_respects_zero_logout() {
    let base = std::env::temp_dir().join(format!("dopamine_builddir_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let build = base.join("target");
    let sub = build.join("debug");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("app.rlib"), b"compiled_artifact").unwrap();

    let items = vec![CleanItem {
        id: "build:test".to_string(),
        category: Category::Developer,
        bytes: 17,
        requires_admin: false,
        target: CleanTarget::BuildDir(build.clone()),
    }];

    let cancel = Arc::new(AtomicBool::new(false));
    let summary = run_clear_selected_sync(items, "C:\\".to_string(), cancel, |_, _, _, _| {});
    assert!(
        !build.exists(),
        "BuildDir root must be removed once emptied"
    );
    assert_eq!(summary.bytes_freed, 17);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn admin_protected_path_classification() {
    assert!(is_path_admin_protected(Path::new(r"C:\Windows\Temp")));
    assert!(is_path_admin_protected(Path::new(
        r"C:\ProgramData\NVIDIA Corporation\Downloader"
    )));
    assert!(is_path_admin_protected(Path::new(r"C:\$WINDOWS.~BT")));
    assert!(is_path_admin_protected(Path::new(r"C:\Windows\MEMORY.DMP")));
    assert!(!is_path_admin_protected(Path::new(
        r"C:\Users\w00t\AppData\Local\Temp"
    )));
    assert!(!is_path_admin_protected(Path::new(r"D:\Code\target")));
}

#[test]
fn uwp_and_shell_cache_discovery_respects_safety() {
    let base = std::env::temp_dir().join(format!("dopamine_uwp_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);

    let pkg = base.join("Packages").join("Contoso.App_123");
    let temp_state = pkg.join("TempState");
    let ac_inet = pkg.join("AC").join("INetCache");
    let ac_cookies = pkg.join("AC").join("INetCookies");
    let local_cache = pkg.join("LocalCache");
    fs::create_dir_all(&temp_state).unwrap();
    fs::create_dir_all(&ac_inet).unwrap();
    fs::create_dir_all(&ac_cookies).unwrap();
    fs::create_dir_all(&local_cache).unwrap();

    let uwp = discover_uwp_package_caches(&base, &AtomicBool::new(false));
    assert!(uwp.contains(&temp_state));
    assert!(uwp.contains(&ac_inet));
    assert!(!uwp.contains(&ac_cookies));
    assert!(!uwp.contains(&local_cache));

    let explorer = base.join("Microsoft").join("Windows").join("Explorer");
    fs::create_dir_all(&explorer).unwrap();
    let thumb = explorer.join("thumbcache_256.db");
    let icon = explorer.join("iconcache_32.db");
    let other = explorer.join("other.dat");
    fs::write(&thumb, b"thumb_bytes").unwrap();
    fs::write(&icon, b"icon_bytes").unwrap();
    fs::write(&other, b"keep_bytes").unwrap();

    let shell = discover_windows_shell_caches(&base);
    let paths: Vec<PathBuf> = shell.into_iter().map(|(p, _)| p).collect();
    assert!(paths.contains(&thumb));
    assert!(paths.contains(&icon));
    assert!(!paths.contains(&other));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn deep_cache_classification_routes_drivers_upgrade_and_adobe() {
    let local = Path::new(r"C:\Users\w\AppData\Local");
    let roaming = Path::new(r"C:\Users\w\AppData\Roaming");

    let nv_dl = Path::new(r"C:\ProgramData\NVIDIA Corporation\Downloader");
    assert_eq!(classify_cache_category(nv_dl, false), Category::Installers);
    assert_eq!(cache_display_label(nv_dl, local, roaming), "NVIDIA Drivers");

    let win_bt = Path::new(r"C:\$WINDOWS.~BT");
    assert_eq!(classify_cache_category(win_bt, false), Category::Installers);
    assert_eq!(
        cache_display_label(win_bt, local, roaming),
        "Windows Upgrade"
    );

    let adobe = Path::new(r"C:\Users\w\AppData\Roaming\Adobe\Common\Media Cache Files");
    assert_eq!(classify_cache_category(adobe, false), Category::Media);
    assert_eq!(
        cache_display_label(adobe, local, roaming),
        "Adobe Media Cache"
    );

    let font_cache = Path::new(r"C:\Windows\ServiceProfiles\LocalService\AppData\Local\FontCache");
    assert_eq!(classify_cache_category(font_cache, false), Category::Caches);
    assert_eq!(
        cache_display_label(font_cache, local, roaming),
        "Font Cache"
    );

    let uwp_tmp = Path::new(r"C:\Users\w\AppData\Local\Packages\App_1\TempState");
    assert_eq!(classify_cache_category(uwp_tmp, false), Category::Caches);
    assert_eq!(cache_display_label(uwp_tmp, local, roaming), "Store Apps");
}

#[test]
#[ignore]
fn bench_real_scan_speed() {
    let t0 = Instant::now();
    let cancel = Arc::new(AtomicBool::new(false));
    let snap = run_scan_sync(
        "C:\\".to_string(),
        false,
        cancel,
        |_, _, _, _| {},
        |_, _, _| {},
    )
    .expect("scan should complete");
    let elapsed = t0.elapsed();
    let total_files: u64 = snap.categories.iter().map(|c| c.file_count).sum();
    let total_gb = snap.used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    println!(
        "Parallel FindFirstFileExW scan finished in {:.2}ms | {} files | {:.2} GB used",
        elapsed.as_secs_f64() * 1000.0,
        total_files,
        total_gb
    );
    for cat in Category::ALL {
        let st = &snap.categories[cat.index()];
        let top: Vec<String> = st
            .top_folders
            .iter()
            .take(3)
            .map(|(n, b)| format!("{n}={:.2}G", *b as f64 / (1024.0 * 1024.0 * 1024.0)))
            .collect();
        println!(
            "  {:<16} {:>7.2} GB  clear={:>6.2} GB  ({:>6} files)  top: [{}]",
            cat.label(),
            st.bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            st.clearable_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            st.file_count,
            top.join(", ")
        );
    }
    assert!(snap.total_bytes > 0);
}

#[test]
fn checked_delete_refuses_paths_redirected_through_a_junction() {
    let base = std::env::temp_dir().join(format!("dopamine_junction_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let real = base.join("real");
    fs::create_dir_all(&real).unwrap();
    let victim = real.join("victim.txt");
    fs::write(&victim, b"keep").unwrap();
    let link = base.join("link");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&real)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());

    let mut wide = Vec::new();
    build_extended_file_path(&link.join("victim.txt").to_string_lossy(), &mut wide);
    assert!(
        !delete_path_checked(&wide, false),
        "delete through a junction must be refused"
    );
    assert!(victim.is_file());

    build_extended_file_path(&victim.to_string_lossy(), &mut wide);
    assert!(delete_path_checked(&wide, false));
    assert!(!victim.exists());

    let _ = fs::remove_dir(&link);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn duplicate_is_kept_when_original_is_gone_or_changed() {
    let base = std::env::temp_dir().join(format!("dopamine_dupverify_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let original = base.join("orig.bin");
    let copy = base.join("copy.bin");
    fs::write(&copy, b"same bytes").unwrap();

    let mut buf = vec![0; DUP_BUFFER_BYTES];
    let cancel = AtomicBool::new(false);
    let meta = copy.metadata().unwrap();
    let mut recycle = |kept: &Path| {
        recycle_verified_duplicate(
            &copy,
            kept,
            meta.len(),
            meta.last_write_time(),
            &mut buf,
            &cancel,
        )
    };
    assert!(!recycle(&original), "missing original");
    fs::write(&original, b"diff bytes").unwrap();
    assert!(!recycle(&original), "changed original");
    assert!(!recycle(&copy), "same path");
    assert!(copy.is_file());

    let _ = fs::remove_dir_all(&base);
}
