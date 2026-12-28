use super::modals::{decode_text_preview, ModalAction, TEXT_PREVIEW_LIMIT};
use super::safety::{
    classify_safety, delete_targets, CleanIndex, DeleteMode, DeleteTarget, Safety,
};
use super::view::format_filetime;
use super::*;
use crate::app::{motion, CARD_H, CARD_W, FOOTER_BG};
use crate::model::{CategoryRoot, CleanItem, CleanTarget};
use egui::{vec2, Event, Modifiers, PointerButton, Pos2, RawInput};
use std::time::Duration;

struct TempFixture(PathBuf);

impl TempFixture {
    fn new(tag: &str) -> Self {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("explorer-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn test_clean_index(
    user_profile: &str,
    windows_dir: &str,
    clean_dirs: Vec<(&str, Category, u64)>,
) -> CleanIndex {
    let mut snapshot = DiskSnapshot {
        drive_root: "C:\\".to_string(),
        total_bytes: 512 * 1024 * 1024 * 1024,
        used_bytes: 200 * 1024 * 1024 * 1024,
        free_bytes: 312 * 1024 * 1024 * 1024,
        ..Default::default()
    };
    for (i, (dir, cat, bytes)) in clean_dirs.into_iter().enumerate() {
        snapshot.clean_items.push(CleanItem {
            id: format!("dir:{i}"),
            category: cat,
            bytes,
            requires_admin: false,
            target: CleanTarget::CacheDir(PathBuf::from(dir)),
        });
    }
    snapshot.retain_targets(|_, _| true);
    let mut clean = CleanIndex::from_snapshot(&snapshot);
    clean.user_profile = Some(user_profile.to_ascii_lowercase());
    clean.local_appdata = Some(format!("{}\\appdata\\local", user_profile.to_ascii_lowercase()));
    clean.appdata = Some(format!(
        "{}\\appdata\\roaming",
        user_profile.to_ascii_lowercase()
    ));
    clean.windows_dir = windows_dir.to_ascii_lowercase();
    clean
}

#[test]
fn safety_protects_windows_browsers_and_auth_while_flagging_caches_and_caution() {
    let up = r"C:\Users\alice";
    let chrome_cache = r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Cache";
    let win_temp = r"C:\Windows\Temp";
    let clean = test_clean_index(
        up,
        r"C:\Windows",
        vec![
            (chrome_cache, Category::SocialBrowser, 900_000_000),
            (win_temp, Category::Caches, 200_000_000),
        ],
    );

    assert!(classify_safety(Path::new(r"C:\Windows\System32\ntoskrnl.exe"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\Program Files\App\app.exe"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\pagefile.sys"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome"), true, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data"), true, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Login Data"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Cookies"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"C:\Users\alice\.ssh\id_ed25519"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"D:\Notes\vault.kdbx"), false, false, &clean).is_protected());
    assert!(classify_safety(Path::new(r"D:\Junction"), true, true, &clean).is_protected());

    assert_eq!(
        classify_safety(Path::new(r"C:\Windows\Temp\old.tmp"), false, false, &clean),
        Safety::Cleanable
    );
    assert_eq!(
        classify_safety(
            Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Cache\data_1"),
            false,
            false,
            &clean
        ),
        Safety::Cleanable
    );
    assert_eq!(
        classify_safety(
            Path::new(r"C:\Users\alice\AppData\Roaming\DemoApp\settings.json"),
            false,
            false,
            &clean
        ),
        Safety::Caution
    );
    assert_eq!(
        classify_safety(Path::new(r"D:\Notes\todo.txt"), false, false, &clean),
        Safety::Normal
    );
}

#[test]
fn clean_index_rolls_up_nested_cleanable_bytes_for_parent_folders() {
    let clean = test_clean_index(
        r"C:\Users\alice",
        r"C:\Windows",
        vec![
            (
                r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Cache\Cache_Data",
                Category::SocialBrowser,
                700_000_000,
            ),
            (
                r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Code Cache",
                Category::SocialBrowser,
                300_000_000,
            ),
        ],
    );
    assert_eq!(
        clean.cleanable_for(
            Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome"),
            true,
            Some(5_000_000_000)
        ),
        (1_000_000_000, false)
    );
    assert_eq!(
        clean.cleanable_for(
            Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default"),
            true,
            Some(4_000_000_000)
        ),
        (1_000_000_000, false)
    );
    assert_eq!(
        clean.cleanable_for(
            Path::new(r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Code Cache\js.bin"),
            false,
            Some(42_000)
        ),
        (42_000, true)
    );
}

#[test]
fn sort_filter_and_multiselect_skip_protected_items() {
    let ctx = egui::Context::default();
    let snapshot = DiskSnapshot::default();
    let mut page = Page::new(Scope::Drives, &["C:\\".into()], &snapshot, &ctx);
    page.entries = vec![
        Entry {
            name: "alpha.txt".into(),
            subtitle: r"D:\Demo\alpha.txt".into(),
            path: PathBuf::from(r"D:\Demo\alpha.txt"),
            kind: EntryKind::File,
            size: Some(200),
            size_note: None,
            cleanable_bytes: 0,
            modified: 100,
            type_label: "TXT text".into(),
            date_label: "2026-01-01 00:00".into(),
            safety: Safety::Normal,
            icon_cat: Category::Documents,
            search_key: "alpha.txt".into(),
            in_trash: false,
            companion_meta: None,
            children: Vec::new(),
        },
        Entry {
            name: "Login Data".into(),
            subtitle: r"D:\Demo\Login Data".into(),
            path: PathBuf::from(r"D:\Demo\Login Data"),
            kind: EntryKind::File,
            size: Some(500),
            size_note: None,
            cleanable_bytes: 0,
            modified: 300,
            type_label: "File".into(),
            date_label: "2026-01-03 00:00".into(),
            safety: Safety::Protected("Protected"),
            icon_cat: Category::SystemData,
            search_key: "login data".into(),
            in_trash: false,
            companion_meta: None,
            children: Vec::new(),
        },
        Entry {
            name: "cache_01.bin".into(),
            subtitle: r"D:\Demo\cache_01.bin".into(),
            path: PathBuf::from(r"D:\Demo\cache_01.bin"),
            kind: EntryKind::File,
            size: Some(1_000),
            size_note: None,
            cleanable_bytes: 1_000,
            modified: 200,
            type_label: "BIN file".into(),
            date_label: "2026-01-02 00:00".into(),
            safety: Safety::Cleanable,
            icon_cat: Category::Caches,
            search_key: "cache_01.bin".into(),
            in_trash: false,
            companion_meta: None,
            children: Vec::new(),
        },
        Entry {
            name: "Subfolder".into(),
            subtitle: r"D:\Demo\Subfolder".into(),
            path: PathBuf::from(r"D:\Demo\Subfolder"),
            kind: EntryKind::Dir,
            size: Some(50),
            size_note: None,
            cleanable_bytes: 50,
            modified: 400,
            type_label: "Folder".into(),
            date_label: "2026-01-04 00:00".into(),
            safety: Safety::Cleanable,
            icon_cat: Category::Caches,
            search_key: "subfolder".into(),
            in_trash: false,
            companion_meta: None,
            children: Vec::new(),
        },
    ];
    page.rebuild_visible(true);
    // Default Size desc: cache_01 (1000), Login Data (500), alpha (200), Subfolder (50)
    assert_eq!(page.visible, [2, 1, 0, 3]);

    // Shift+Click range from index 0 to index 2 must skip protected index 1!
    page.toggle_select_vis(0, false);
    page.toggle_select_vis(2, true);
    assert!(page.selected.contains(Path::new(r"D:\Demo\cache_01.bin")));
    assert!(page.selected.contains(Path::new(r"D:\Demo\alpha.txt")));
    assert!(!page.selected.contains(Path::new(r"D:\Demo\Login Data")));

    // Select all selects only the 3 non-protected items.
    page.toggle_select_all();
    assert_eq!(page.selected.len(), 3);
    assert!(!page.selected.contains(Path::new(r"D:\Demo\Login Data")));

    // Sort by Name (groups folders first, then A-Z)
    page.set_sort(SortCol::Name);
    assert_eq!(page.visible, [3, 0, 2, 1]);

    // Sort by Type (groups folders first, then BIN, File, TXT)
    page.set_sort(SortCol::Type);
    assert_eq!(page.visible, [3, 2, 1, 0]);

    // Sort by Date desc (folders first, then Login Data 300, cache_01 200, alpha 100)
    page.set_sort(SortCol::Date);
    assert_eq!(page.visible, [3, 1, 2, 0]);

    // Cleanable filter retains only cache_01 and Subfolder
    page.only_cleanable = true;
    page.rebuild_visible(true);
    assert_eq!(page.visible, [3, 2]);
}

#[test]
fn text_preview_and_filetime_formatting_handle_utf8_utf16_and_binary() {
    let utf8 = b"hello world\nline 2";
    assert_eq!(
        decode_text_preview(utf8, utf8.len() as u64),
        Some(("hello world\nline 2".to_string(), false))
    );
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in "Hi".encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(
        decode_text_preview(&utf16, (TEXT_PREVIEW_LIMIT + 100) as u64),
        Some(("Hi".to_string(), true))
    );
    assert_eq!(decode_text_preview(&[0x00, 0x01, 0x02, 0x03], 4), None);

    assert_eq!(format_filetime(0), "—");
    // 2026-06-15 12:00:00 UTC (exact format YYYY-MM-DD HH:MM regardless of local timezone offset)
    let unix_secs: u64 = 1_781_524_800;
    let filetime = unix_secs * 10_000_000 + 116_444_736_000_000_000;
    let formatted = format_filetime(filetime);
    assert_eq!(formatted.len(), 16);
    assert!(formatted.starts_with("2026-06-15 ") || formatted.starts_with("2026-06-1"));
    assert_eq!(&formatted[4..5], "-");
    assert_eq!(&formatted[7..8], "-");
    assert_eq!(&formatted[13..14], ":");
}

#[test]
fn safe_delete_removes_selected_files_and_preserves_protected_descendants() {
    let fixture = TempFixture::new("safe-del");
    let cache_dir = fixture.path().join("Cache");
    let kept_dir = fixture.path().join("MixedFolder");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&kept_dir).unwrap();

    let cache_file = cache_dir.join("blob.dat");
    let mixed_ok = kept_dir.join("temp.log");
    let mixed_protected = kept_dir.join("Login Data");
    fs::write(&cache_file, [7u8; 256]).unwrap();
    fs::write(&mixed_ok, b"ok to remove").unwrap();
    fs::write(&mixed_protected, b"keep passwords").unwrap();

    let clean = test_clean_index(
        r"C:\Users\alice",
        r"C:\Windows",
        vec![(cache_dir.to_str().unwrap(), Category::SocialBrowser, 256)],
    );
    let targets = vec![
        DeleteTarget {
            path: cache_file.clone(),
            is_dir: false,
            size: 256,
            written: fs::symlink_metadata(&cache_file).unwrap().last_write_time(),
            safety: Safety::Cleanable,
            in_trash: false,
            companion_meta: None,
        },
        DeleteTarget {
            path: kept_dir.clone(),
            is_dir: true,
            size: 26,
            written: 0,
            safety: Safety::Normal,
            in_trash: false,
            companion_meta: None,
        },
    ];
    let report = delete_targets(
        &targets,
        DeleteMode::Permanent,
        &clean,
        &AtomicBool::new(false),
        |_| {},
    );

    assert!(!cache_file.exists());
    assert!(!mixed_ok.exists());
    assert!(mixed_protected.exists(), "Protected file must never be deleted");
    assert!(kept_dir.exists(), "Parent of protected file must remain");
    assert_eq!(report.removed_items, 2);
    assert_eq!(report.skipped_protected, 1);
    assert!(report.bytes_freed >= 256);
}

struct Harness {
    ctx: egui::Context,
    page: Page,
    snapshot: DiskSnapshot,
    time: f64,
    output: egui::FullOutput,
    actions: Vec<ModalAction>,
    back: bool,
}

impl Harness {
    fn new(snapshot: DiskSnapshot, scope: Scope) -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app_fonts());
        let page = Page::new(scope, &["C:\\".into()], &snapshot, &ctx);
        let mut h = Self {
            ctx,
            page,
            snapshot,
            time: 0.0,
            output: Default::default(),
            actions: Vec::new(),
            back: false,
        };
        h.settle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(CARD_W, CARD_H));
        let input = RawInput {
            screen_rect: Some(screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(input, |ctx| {
            motion::begin_frame(self.time);
            self.page.poll(ctx, &self.snapshot);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    let footer = screen.with_min_y(CARD_H - 64.0);
                    ui.painter().rect_filled(screen, 16.0, Color32::BLACK);
                    ui.painter().rect_filled(footer, 0.0, FOOTER_BG);
                    if self.page.show(ui, screen, footer, true) {
                        self.back = true;
                    }
                });
            if let Some(action) = self.page.decision(ctx) {
                self.actions.push(action);
            }
        });
        self.output = output;
    }

    fn settle(&mut self) {
        for _ in 0..32 {
            self.frame(vec![]);
        }
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::default(),
            }]);
        }
        self.settle();
    }

    fn text_pos(&self, label: &str) -> Pos2 {
        self.output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    if text.galley.text() == label {
                        return Some(text.pos + text.galley.size() * 0.5);
                    }
                }
                None
            })
            .unwrap_or_else(|| {
                let labels: Vec<String> = self
                    .output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some(format!("{}@{:?}", t.galley.text(), t.pos)),
                        _ => None,
                    })
                    .collect();
                panic!(
                    "Missing text label: {label} (loc={:?}, entries={}, labels={labels:?})",
                    self.page.location,
                    self.page.entries.len()
                )
            })
    }
}

#[test]
fn headless_ui_workflow_category_to_folder_select_confirm_and_escape() {
    let fixture = TempFixture::new("ui-workflow");
    let chrome = fixture.path().join("Chrome");
    let cache = chrome.join("Cache");
    fs::create_dir_all(&cache).unwrap();
    let f1 = cache.join("f_0001.bin");
    let f2 = cache.join("f_0002.bin");
    fs::write(&f1, [1u8; 4096]).unwrap();
    fs::write(&f2, [2u8; 2048]).unwrap();

    let mut snapshot = DiskSnapshot {
        drive_root: "C:\\".to_string(),
        ..Default::default()
    };
    snapshot.categories[Category::SocialBrowser.index()].bytes = 6144;
    snapshot.category_roots[Category::SocialBrowser.index()].push(CategoryRoot {
        label: "Chrome".into(),
        path: chrome.clone(),
        bytes: 6144,
        cleanable_bytes: 6144,
        is_dir: true,
    });
    snapshot.clean_items.push(CleanItem {
        id: "cache:chrome".into(),
        category: Category::SocialBrowser,
        bytes: 6144,
        requires_admin: false,
        target: CleanTarget::CacheDir(cache.clone()),
    });
    snapshot.retain_targets(|_, _| true);

    // 1. Open Social & Browser -> click Chrome -> click Cache
    let mut h = Harness::new(snapshot, Scope::Category(Category::SocialBrowser));
    h.click(h.text_pos("Chrome"));
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        h.frame(vec![]);
        if !h.page.entries.is_empty() {
            break;
        }
    }
    h.settle();
    h.click(h.text_pos("Cache"));
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        h.frame(vec![]);
        if h.page.entries.len() == 2 {
            break;
        }
    }
    h.settle();
    assert_eq!(h.page.entries.len(), 2);

    // 2. Select first file -> click Delete (1) -> Cancel, then Delete (1) -> Delete permanently
    h.click(h.text_pos("f_0001.bin"));
    assert_eq!(h.page.selected.len(), 1);
    h.click(h.text_pos("Delete (1)"));
    assert!(h.page.modal());
    h.click(h.text_pos("Cancel"));
    assert!(!h.page.modal());
    assert!(h.actions.is_empty());

    h.click(h.text_pos("Delete (1)"));
    assert!(h.page.modal());
    h.click(h.text_pos("Delete permanently"));
    assert!(!h.page.modal());
    assert!(matches!(
        &h.actions[..],
        [ModalAction::Delete { targets, mode: DeleteMode::Permanent }]
            if targets.len() == 1 && targets[0].path == f1
    ));

    // 3. Back steps up Cache -> Chrome -> Social & Browser -> Storage
    assert!(!h.page.back(&h.ctx));
    assert_eq!(
        h.page.location,
        Location::Directory {
            path: chrome,
            origin: Scope::Category(Category::SocialBrowser),
        }
    );
    assert!(!h.page.back(&h.ctx));
    assert_eq!(h.page.location, Location::CategoryRoots(Category::SocialBrowser));
    assert!(h.page.back(&h.ctx));
}

#[test]
fn recycle_bin_metadata_parses_and_deletes_paired_files() {
    let fixture = TempFixture::new("trash-pair");
    let sid_dir = fixture.path().join("$Recycle.Bin").join("S-1-5-21-1000");
    fs::create_dir_all(&sid_dir).unwrap();

    let orig_path = r"D:\Projects\OldVideo.mp4";
    let mut header = Vec::new();
    header.extend_from_slice(&2u64.to_le_bytes());
    header.extend_from_slice(&4096u64.to_le_bytes());
    header.extend_from_slice(&133_000_000_000_000_000u64.to_le_bytes());
    let wide: Vec<u16> = orig_path.encode_utf16().chain(Some(0)).collect();
    header.extend_from_slice(&(wide.len() as u32).to_le_bytes());
    for u in wide {
        header.extend_from_slice(&u.to_le_bytes());
    }
    let i_path = sid_dir.join("$IABC123.mp4");
    let r_path = sid_dir.join("$RABC123.mp4");
    fs::write(&i_path, &header).unwrap();
    fs::write(&r_path, [9u8; 512]).unwrap();

    let (entries, _) = enumerate_trash_dir(&sid_dir);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "OldVideo.mp4");
    assert_eq!(entries[0].subtitle, format!("From {orig_path}"));
    assert_eq!(entries[0].size, Some(4096));
    assert!(entries[0].in_trash);
    assert_eq!(entries[0].companion_meta.as_deref(), Some(i_path.as_path()));

    let clean = test_clean_index(r"C:\Users\alice", r"C:\Windows", Vec::new());
    let target = DeleteTarget {
        path: r_path.clone(),
        is_dir: false,
        size: 512,
        written: 0,
        safety: Safety::Cleanable,
        in_trash: true,
        companion_meta: Some(i_path.clone()),
    };
    let report = delete_targets(
        &[target],
        DeleteMode::Permanent,
        &clean,
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(report.removed_items, 1);
    assert!(!r_path.exists());
    assert!(!i_path.exists());
}

#[test]
fn sunburst_builds_multi_ring_arcs_and_dissolve_particles() {
    let mut snapshot = DiskSnapshot {
        drive_root: "C:\\".into(),
        ..Default::default()
    };
    snapshot.categories[Category::Developer.index()].bytes = 10_000;
    snapshot.category_roots[Category::Developer.index()].push(CategoryRoot {
        label: "Cargo".into(),
        path: PathBuf::from(r"C:\Users\alice\.cargo"),
        bytes: 6_000,
        cleanable_bytes: 2_000,
        is_dir: true,
    });
    snapshot.category_roots[Category::Developer.index()].push(CategoryRoot {
        label: "Target".into(),
        path: PathBuf::from(r"D:\Code\target"),
        bytes: 4_000,
        cleanable_bytes: 4_000,
        is_dir: true,
    });
    let mut h = Harness::new(snapshot, Scope::Category(Category::Developer));
    h.page.entries[0].children = vec![SubNode {
        name: "registry".into(),
        path: PathBuf::from(r"C:\Users\alice\.cargo\registry"),
        bytes: 5_000,
        is_dir: true,
        safety: Safety::Cleanable,
        children: vec![SubNode {
            name: "cache".into(),
            path: PathBuf::from(r"C:\Users\alice\.cargo\registry\cache"),
            bytes: 3_000,
            is_dir: true,
            safety: Safety::Cleanable,
            children: Vec::new(),
        }],
    }];
    h.frame(vec![]);
    let (arc_count, _, _) = h.page.sunburst.test_counts();
    // 2 Ring-1 slices + 1 Ring-2 slice + 1 Ring-3 slice = 4 arcs
    assert_eq!(arc_count, 4);

    let mut deleted = HashSet::new();
    deleted.insert(PathBuf::from(r"D:\Code\target"));
    h.page.sunburst.begin_dissolve(&deleted);
    let (_, dissolving, particles) = h.page.sunburst.test_counts();
    if motion::animations_enabled() {
        assert_eq!(dissolving, 1);
        assert!(particles >= 10);
    }
}

#[test]
fn apps_category_exposes_uninstall_apps_shortcut() {
    let mut snapshot = DiskSnapshot {
        drive_root: "C:\\".into(),
        ..Default::default()
    };
    snapshot.category_roots[Category::Apps.index()].push(CategoryRoot {
        label: "DemoApp".into(),
        path: PathBuf::from(r"C:\Program Files\DemoApp"),
        bytes: 1_000_000,
        cleanable_bytes: 0,
        is_dir: true,
    });
    let mut h = Harness::new(snapshot, Scope::Category(Category::Apps));
    assert!(!h.page.take_open_apps());
    h.click(h.text_pos("Uninstall apps"));
    assert!(h.page.take_open_apps());
}

#[test]
fn directory_link_detection_allows_cloud_and_wof_while_flagging_junctions() {
    const REPARSE: u32 = 0x0400;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
    const IO_REPARSE_TAG_CLOUD: u32 = 0x9000_001A;
    const IO_REPARSE_TAG_WOF: u32 = 0x8000_0017;

    assert!(is_directory_link(REPARSE, IO_REPARSE_TAG_MOUNT_POINT));
    assert!(is_directory_link(REPARSE, IO_REPARSE_TAG_SYMLINK));
    assert!(!is_directory_link(REPARSE, IO_REPARSE_TAG_CLOUD));
    assert!(!is_directory_link(REPARSE, IO_REPARSE_TAG_WOF));
    assert!(!is_directory_link(0, IO_REPARSE_TAG_MOUNT_POINT));
}

#[test]
fn parallel_folder_measurement_computes_all_roots_beyond_eight() {
    let fixture = TempFixture::new("parallel-12");
    for i in 0..12 {
        let dir = fixture.path().join(format!("folder_{i:02}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("data.bin"), vec![1u8; (i + 1) * 512]).unwrap();
    }

    let snapshot = DiskSnapshot {
        drive_root: "C:\\".into(),
        ..Default::default()
    };
    let mut h = Harness::new(snapshot, Scope::Drive(fixture.path().display().to_string()));
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        h.frame(vec![]);
        if h.page.entries.len() == 12
            && h.page.entries.iter().all(|e| e.size.is_some())
            && h.page.dir_job.is_none()
        {
            break;
        }
    }
    assert_eq!(h.page.entries.len(), 12);
    for entry in &h.page.entries {
        assert!(
            entry.size.is_some_and(|b| b >= 512),
            "folder {} was not measured: {:?}",
            entry.name,
            entry.size
        );
        assert_eq!(entry.size_note, None);
    }
}
