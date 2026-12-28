mod modals;
mod safety;
mod sunburst;
mod view;

#[cfg(test)]
mod tests;

use super::{sheet, SYSTEM_GREEN, SYSTEM_RED};
use crate::model::{format_count, format_gb, Category, DiskSnapshot};
use crate::scanner::{
    build_extended_search_pattern, classify_path_category, entry_name, file_size,
    is_directory_link, is_dot_entry, is_reparse_or_cloud_only, last_written, normalize_key,
    parse_recycle_metadata, query_disk_space, set_child_name,
};
use eframe::egui::{self, Color32, Rect, Ui};
use modals::{ConfirmDelete, FilePreview, Modal, ModalAction};
use safety::{
    classify_safety, delete_targets, CleanIndex, DeleteMode, DeleteReport, DeleteTarget, Safety,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use sunburst::{SubNode, Sunburst};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Scope {
    Drives,
    Drive(String),
    Category(Category),
}

pub(in crate::app) struct ExplorerCleanup {
    pub category: Option<Category>,
    pub bytes_freed: u64,
    pub bytes_recycled: u64,
    pub deleted_paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Location {
    DrivesOverview,
    CategoryRoots(Category),
    Directory { path: PathBuf, origin: Scope },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryKind {
    Drive { total: u64, free: u64 },
    Dir,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SizeNote {
    Link,
    Restricted,
}

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    subtitle: String,
    path: PathBuf,
    kind: EntryKind,
    size: Option<u64>,
    size_note: Option<SizeNote>,
    cleanable_bytes: u64,
    modified: u64,
    type_label: String,
    date_label: String,
    safety: Safety,
    icon_cat: Category,
    search_key: String,
    in_trash: bool,
    companion_meta: Option<PathBuf>,
    children: Vec<SubNode>,
}

impl Entry {
    fn is_dir(&self) -> bool {
        matches!(self.kind, EntryKind::Dir)
    }

    fn is_navigable(&self) -> bool {
        !matches!(self.kind, EntryKind::File)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum SortCol {
    #[default]
    Size,
    Name,
    Type,
    Date,
}

enum FolderMeasure {
    Bytes(u64),
    KeepExisting,
    Restricted,
}

enum DirEvent {
    Listed(Vec<Entry>),
    FolderTrees(Vec<(usize, FolderMeasure, Vec<SubNode>)>),
    Error(String),
    Done,
}

struct DirJob {
    cancel: Arc<AtomicBool>,
    rx: Receiver<DirEvent>,
    loading_list: bool,
    measuring_dirs: bool,
}

impl Drop for DirJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

enum DeleteEvent {
    Progress(String),
    Finished(DeleteReport),
}

struct DeleteJob {
    cancel: Arc<AtomicBool>,
    mode: DeleteMode,
    deleted_paths: Vec<PathBuf>,
    rx: Receiver<DeleteEvent>,
    status: String,
}

impl Drop for DeleteJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(in crate::app) struct Page {
    drives: Vec<String>,
    clean: Arc<CleanIndex>,
    snapshot_sig: (String, u64, usize),
    location: Location,
    history: Vec<Location>,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected: HashSet<PathBuf>,
    anchor: Option<usize>,
    query: String,
    only_cleanable: bool,
    sort_col: SortCol,
    sort_asc: bool,
    reset_scroll: bool,
    dir_job: Option<DirJob>,
    delete_job: Option<DeleteJob>,
    sheet: sheet::Sheet<Modal>,
    notice: Option<(String, Color32)>,
    sunburst: Sunburst,
    hovered_entry: Option<usize>,
    pending_cleanup: Option<ExplorerCleanup>,
    open_apps_uninstaller: bool,
}

impl Page {
    pub(in crate::app) fn new(
        scope: Scope,
        drives: &[String],
        snapshot: &DiskSnapshot,
        ctx: &egui::Context,
    ) -> Self {
        let clean = Arc::new(CleanIndex::from_snapshot(snapshot));
        let location = match &scope {
            Scope::Drives => Location::DrivesOverview,
            Scope::Drive(drive) => Location::Directory {
                path: PathBuf::from(drive),
                origin: Scope::Drive(drive.clone()),
            },
            Scope::Category(cat) => Location::CategoryRoots(*cat),
        };
        let mut page = Self {
            drives: drives.to_vec(),
            clean,
            snapshot_sig: snapshot_signature(snapshot),
            location,
            history: Vec::new(),
            entries: Vec::new(),
            visible: Vec::new(),
            selected: HashSet::new(),
            anchor: None,
            query: String::new(),
            only_cleanable: false,
            sort_col: SortCol::Size,
            sort_asc: false,
            reset_scroll: true,
            dir_job: None,
            delete_job: None,
            sheet: sheet::Sheet::default(),
            notice: None,
            sunburst: Sunburst::default(),
            hovered_entry: None,
            pending_cleanup: None,
            open_apps_uninstaller: false,
        };
        page.reload_current(ctx, true);
        page
    }

    pub(in crate::app) fn writing(&self) -> bool {
        self.delete_job.is_some()
    }

    pub(in crate::app) fn modal(&self) -> bool {
        self.sheet.visible()
    }

    pub(in crate::app) fn take_cleanup(&mut self) -> Option<ExplorerCleanup> {
        self.pending_cleanup.take()
    }

    pub(in crate::app) fn take_open_apps(&mut self) -> bool {
        std::mem::take(&mut self.open_apps_uninstaller)
    }

    pub(in crate::app) fn back(&mut self, ctx: &egui::Context) -> bool {
        if self.writing() || self.modal() {
            return false;
        }
        if !self.query.is_empty() {
            self.query.clear();
            self.rebuild_visible(true);
            return false;
        }
        if self.navigate_up(ctx) {
            return false;
        }
        true
    }

    pub(super) fn current_scope(&self) -> Scope {
        match &self.location {
            Location::DrivesOverview => Scope::Drives,
            Location::CategoryRoots(cat) => Scope::Category(*cat),
            Location::Directory { origin, .. } => origin.clone(),
        }
    }

    pub(super) fn active_category(&self) -> Option<Category> {
        match self.current_scope() {
            Scope::Category(cat) => Some(cat),
            Scope::Drives | Scope::Drive(_) => None,
        }
    }

    pub(super) fn can_go_up(&self) -> bool {
        if !self.history.is_empty() {
            return true;
        }
        matches!(&self.location, Location::Directory { .. })
    }

    pub(super) fn navigate_scope(&mut self, scope: Scope, ctx: &egui::Context) {
        self.history.clear();
        self.query.clear();
        self.notice = None;
        self.location = match scope {
            Scope::Drives => Location::DrivesOverview,
            Scope::Drive(drive) => Location::Directory {
                path: PathBuf::from(&drive),
                origin: Scope::Drive(drive),
            },
            Scope::Category(cat) => Location::CategoryRoots(cat),
        };
        self.reload_current(ctx, true);
    }

    pub(super) fn open_dir(&mut self, path: PathBuf, ctx: &egui::Context) {
        let origin = self.current_scope();
        let prev = self.location.clone();
        self.history.push(prev);
        self.query.clear();
        self.notice = None;
        self.location = Location::Directory { path, origin };
        self.reload_current(ctx, true);
    }

    pub(super) fn navigate_up(&mut self, ctx: &egui::Context) -> bool {
        if let Some(prev) = self.history.pop() {
            self.location = prev;
            self.query.clear();
            self.reload_current(ctx, true);
            return true;
        }
        if let Location::Directory { path, origin } = &self.location {
            let next = if let Some(parent) = path.parent() {
                Location::Directory {
                    path: parent.to_path_buf(),
                    origin: origin.clone(),
                }
            } else {
                match origin {
                    Scope::Category(cat) => Location::CategoryRoots(*cat),
                    Scope::Drives | Scope::Drive(_) => Location::DrivesOverview,
                }
            };
            self.location = next;
            self.query.clear();
            self.reload_current(ctx, true);
            return true;
        }
        false
    }

    fn jump_crumb(&mut self, target: Location, ctx: &egui::Context) {
        if self.location == target {
            return;
        }
        if let Some(pos) = self.history.iter().position(|loc| loc == &target) {
            self.history.truncate(pos);
        } else {
            self.history.clear();
        }
        self.location = target;
        self.query.clear();
        self.reload_current(ctx, true);
    }

    pub(super) fn set_only_cleanable(&mut self, only: bool, ctx: &egui::Context) {
        if self.only_cleanable == only {
            return;
        }
        self.only_cleanable = only;
        self.reload_current(ctx, true);
    }

    pub(super) fn refresh(&mut self, ctx: &egui::Context) {
        self.notice = None;
        self.reload_current(ctx, true);
    }

    fn reload_current(&mut self, ctx: &egui::Context, reset_chart: bool) {
        // Preserve already-measured sizes/subtrees across in-place snapshot refreshes.
        let preserved: HashMap<PathBuf, (Option<u64>, Option<SizeNote>, Vec<SubNode>)> =
            if !reset_chart {
                self.entries
                    .drain(..)
                    .map(|e| (e.path, (e.size, e.size_note, e.children)))
                    .collect()
            } else {
                self.entries.clear();
                HashMap::new()
            };

        // Never carry selections across folder boundaries.
        self.selected.clear();
        self.anchor = None;
        self.hovered_entry = None;
        self.dir_job = None;
        self.visible.clear();
        self.reset_scroll = reset_chart;
        if reset_chart {
            self.sunburst.reset_navigation();
        }

        match self.location.clone() {
            Location::DrivesOverview => {
                self.entries = build_drive_entries(&self.drives, &self.clean);
                self.rebuild_visible(reset_chart);
            }
            Location::CategoryRoots(Category::Trash) => {
                self.dir_job = Some(spawn_trash_job(
                    self.clean.drive_root.clone(),
                    self.clean.clone(),
                    ctx.clone(),
                ));
            }
            Location::CategoryRoots(cat) => {
                if self.only_cleanable {
                    let targets = self.clean.cleanable_targets_for_category(cat);
                    self.entries = build_cleanable_entries(targets, &self.clean);
                } else {
                    self.entries = build_category_entries(cat, &self.clean);
                }
                if !preserved.is_empty() {
                    for e in &mut self.entries {
                        if let Some((psize, pnote, pchildren)) = preserved.get(&e.path) {
                            if e.size.is_none() {
                                e.size = *psize;
                                e.size_note = *pnote;
                            }
                            if e.children.is_empty() && !pchildren.is_empty() {
                                e.children = pchildren.clone();
                            }
                        }
                    }
                }
                self.rebuild_visible(reset_chart);
                let roots_to_sample: Vec<(usize, PathBuf, bool, bool)> = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.is_dir() && e.size_note != Some(SizeNote::Link))
                    .enumerate()
                    .filter_map(|(rank, (idx, e))| {
                        let want_tree = rank < 14 && e.children.is_empty();
                        let need_size = e.size.is_none();
                        (want_tree || need_size)
                            .then_some((idx, e.path.clone(), need_size, want_tree))
                    })
                    .collect();
                if !roots_to_sample.is_empty() {
                    self.dir_job = Some(spawn_roots_trees_job(
                        roots_to_sample,
                        self.clean.clone(),
                        ctx.clone(),
                    ));
                }
            }
            Location::Directory { path, origin } => {
                let in_trash = origin == Scope::Category(Category::Trash);
                let (_, dir_is_cleanable) = self.clean.cleanable_for(&path, true, None);
                if self.only_cleanable && !dir_is_cleanable && !in_trash {
                    let nested = self.clean.cleanable_targets_under(&path);
                    self.entries = build_cleanable_entries(nested, &self.clean);
                    self.rebuild_visible(reset_chart);
                } else {
                    self.dir_job = Some(spawn_dir_job(
                        path,
                        in_trash,
                        self.clean.clone(),
                        ctx.clone(),
                    ));
                }
            }
        }
    }

    pub(super) fn rebuild_visible(&mut self, reset_scroll: bool) {
        let needle = self.query.trim().to_ascii_lowercase();
        let entries = &self.entries;
        self.visible.clear();
        self.visible
            .extend(entries.iter().enumerate().filter_map(|(idx, e)| {
                if self.only_cleanable
                    && e.safety != Safety::Cleanable
                    && e.cleanable_bytes == 0
                {
                    return None;
                }
                (needle.is_empty() || e.search_key.contains(&needle)).then_some(idx)
            }));
        let col = self.sort_col;
        let asc = self.sort_asc;
        self.visible.sort_unstable_by(|&a, &b| {
            let left = &entries[a];
            let right = &entries[b];
            let name_cmp = left
                .name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase())
                .then_with(|| a.cmp(&b));
            let ord = match col {
                SortCol::Size => match (left.size, right.size) {
                    (Some(ls), Some(rs)) => {
                        if asc {
                            ls.cmp(&rs)
                        } else {
                            rs.cmp(&ls)
                        }
                    }
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => left.size_note.is_none().cmp(&right.size_note.is_none()),
                },
                SortCol::Name => {
                    let group = left.is_navigable().cmp(&right.is_navigable()).reverse();
                    let cmp = if asc { name_cmp } else { name_cmp.reverse() };
                    group.then(cmp)
                }
                SortCol::Type => {
                    let group = left.is_navigable().cmp(&right.is_navigable()).reverse();
                    let t = left
                        .type_label
                        .to_ascii_lowercase()
                        .cmp(&right.type_label.to_ascii_lowercase());
                    group.then(if asc { t } else { t.reverse() })
                }
                SortCol::Date => {
                    let group = left.is_navigable().cmp(&right.is_navigable()).reverse();
                    let d = if asc {
                        left.modified.cmp(&right.modified)
                    } else {
                        right.modified.cmp(&left.modified)
                    };
                    group.then(d)
                }
            };
            ord.then(name_cmp)
        });
        self.reset_scroll |= reset_scroll;
    }

    fn set_sort(&mut self, col: SortCol) {
        if self.sort_col == col {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_col = col;
            self.sort_asc = matches!(col, SortCol::Name | SortCol::Type);
        }
        self.rebuild_visible(true);
    }

    pub(super) fn toggle_select_vis(&mut self, vis_idx: usize, shift: bool) {
        let Some(&entry_idx) = self.visible.get(vis_idx) else {
            return;
        };
        if self.entries[entry_idx].safety.is_protected() {
            return;
        }
        if shift {
            if let Some(anchor) = self.anchor {
                let lo = anchor.min(vis_idx);
                let hi = anchor
                    .max(vis_idx)
                    .min(self.visible.len().saturating_sub(1));
                let target_checked = !self.selected.contains(&self.entries[entry_idx].path);
                for &idx in &self.visible[lo..=hi] {
                    let e = &self.entries[idx];
                    if e.safety.is_protected() {
                        continue;
                    }
                    if target_checked {
                        self.selected.insert(e.path.clone());
                    } else {
                        self.selected.remove(&e.path);
                    }
                }
                self.anchor = Some(vis_idx);
                return;
            }
        }
        let path = &self.entries[entry_idx].path;
        if !self.selected.remove(path) {
            self.selected.insert(path.clone());
        }
        self.anchor = Some(vis_idx);
    }

    pub(super) fn selectable_counts(&self) -> (usize, usize) {
        let mut total = 0usize;
        let mut selected = 0usize;
        for &idx in &self.visible {
            let e = &self.entries[idx];
            if !e.safety.is_protected() {
                total += 1;
                if self.selected.contains(&e.path) {
                    selected += 1;
                }
            }
        }
        (selected, total)
    }

    pub(super) fn toggle_select_all(&mut self) {
        let (sel, total) = self.selectable_counts();
        if total == 0 {
            return;
        }
        let select_all = sel < total;
        for &idx in &self.visible {
            let e = &self.entries[idx];
            if e.safety.is_protected() {
                continue;
            }
            if select_all {
                self.selected.insert(e.path.clone());
            } else {
                self.selected.remove(&e.path);
            }
        }
        self.anchor = None;
    }

    pub(super) fn selection_stats(&self) -> (usize, u64, u64, bool) {
        let mut count = 0usize;
        let mut total_bytes = 0u64;
        let mut cleanable_bytes = 0u64;
        let mut has_caution = false;
        for e in &self.entries {
            if self.selected.contains(&e.path) && !e.safety.is_protected() {
                count += 1;
                total_bytes = total_bytes.saturating_add(e.size.unwrap_or(0));
                if e.safety == Safety::Cleanable {
                    cleanable_bytes = cleanable_bytes.saturating_add(e.size.unwrap_or(0));
                } else {
                    cleanable_bytes = cleanable_bytes.saturating_add(e.cleanable_bytes);
                }
                has_caution |= e.safety == Safety::Caution;
            }
        }
        (count, total_bytes, cleanable_bytes, has_caution)
    }

    pub(super) fn single_selected_file(&self) -> Option<usize> {
        if self.selected.len() != 1 {
            return None;
        }
        let path = self.selected.iter().next()?;
        self.entries
            .iter()
            .position(|e| e.kind == EntryKind::File && e.path == *path)
    }

    pub(super) fn start_preview(&mut self, entry_idx: usize, ctx: &egui::Context) {
        let Some(entry) = self.entries.get(entry_idx) else {
            return;
        };
        if entry.kind != EntryKind::File {
            return;
        }
        self.sheet
            .present(Modal::Preview(FilePreview::start(entry, ctx)));
        ctx.request_repaint();
    }

    pub(super) fn prompt_delete(&mut self) {
        let items: Vec<DeleteTarget> = self
            .entries
            .iter()
            .filter(|e| self.selected.contains(&e.path) && !e.safety.is_protected())
            .map(|e| DeleteTarget {
                path: e.path.clone(),
                is_dir: e.is_dir(),
                size: e.size.unwrap_or(0),
                written: e.modified,
                safety: e.safety,
                in_trash: e.in_trash,
                companion_meta: e.companion_meta.clone(),
            })
            .collect();
        if items.is_empty() {
            return;
        }
        self.sheet
            .present(Modal::ConfirmDelete(ConfirmDelete::new(items)));
    }

    pub(in crate::app) fn poll(&mut self, ctx: &egui::Context, snapshot: &DiskSnapshot) {
        let sig = snapshot_signature(snapshot);
        if sig != self.snapshot_sig {
            self.snapshot_sig = sig;
            self.clean = Arc::new(CleanIndex::from_snapshot(snapshot));
            if matches!(
                self.location,
                Location::DrivesOverview | Location::CategoryRoots(_)
            ) && !self.writing()
                && !self.modal()
                && !self.sunburst.is_animating()
            {
                self.reload_current(ctx, false);
            }
        }

        if let Some(job) = &mut self.delete_job {
            let mut finished = None;
            loop {
                match job.rx.try_recv() {
                    Ok(DeleteEvent::Progress(path)) => job.status = path,
                    Ok(DeleteEvent::Finished(report)) => {
                        finished = Some(report);
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        finished = Some(DeleteReport {
                            skipped_failed: 1,
                            ..Default::default()
                        });
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            if let Some(report) = finished {
                let mode = job.mode;
                let deleted_paths = std::mem::take(&mut job.deleted_paths);
                self.delete_job = None;
                self.notice = Some(format_delete_notice(&report, mode));
                if report.removed_items > 0 {
                    self.pending_cleanup = Some(ExplorerCleanup {
                        category: self.active_category(),
                        bytes_freed: report.bytes_freed,
                        bytes_recycled: report.bytes_recycled,
                        deleted_paths,
                    });
                }
                self.reload_current(ctx, false);
            }
        }

        if let Some(job) = &mut self.dir_job {
            let mut changed = false;
            let mut done = false;
            loop {
                match job.rx.try_recv() {
                    Ok(DirEvent::Listed(entries)) => {
                        self.entries = entries;
                        job.loading_list = false;
                        changed = true;
                    }
                    Ok(DirEvent::FolderTrees(batch)) => {
                        for (idx, measure, children) in batch {
                            if let Some(entry) = self.entries.get_mut(idx) {
                                match measure {
                                    FolderMeasure::Bytes(b) => {
                                        entry.size = Some(b);
                                        entry.size_note = None;
                                        if entry.safety == Safety::Cleanable {
                                            entry.cleanable_bytes = b;
                                        }
                                    }
                                    FolderMeasure::Restricted => {
                                        if entry.size.is_none() {
                                            entry.size_note = Some(SizeNote::Restricted);
                                        }
                                    }
                                    FolderMeasure::KeepExisting => {}
                                }
                                if !children.is_empty() {
                                    entry.children = children;
                                }
                            }
                        }
                        changed = true;
                    }
                    Ok(DirEvent::Error(msg)) => {
                        self.notice = Some((msg, SYSTEM_RED));
                        job.loading_list = false;
                        done = true;
                        break;
                    }
                    Ok(DirEvent::Done) | Err(TryRecvError::Disconnected) => {
                        job.loading_list = false;
                        job.measuring_dirs = false;
                        done = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            if done {
                self.dir_job = None;
            }
            if changed {
                self.rebuild_visible(false);
            }
        }
    }

    fn decision(&mut self, ctx: &egui::Context) -> Option<ModalAction> {
        self.sheet.show(
            ctx,
            egui::Id::new("explorer_modal"),
            Modal::draw,
            Modal::accept,
        )
    }

    pub(in crate::app) fn show_sheet(&mut self, ctx: &egui::Context) {
        if let Some(ModalAction::Delete { targets, mode }) = self.decision(ctx) {
            let deleted_set: HashSet<PathBuf> = targets.iter().map(|t| t.path.clone()).collect();
            let deleted_paths: Vec<PathBuf> = deleted_set.iter().cloned().collect();
            self.sunburst.begin_dissolve(&deleted_set);
            self.selected.clear();
            self.dir_job = None;
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let clean = self.clean.clone();
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            let status = if mode == DeleteMode::RecycleBin {
                "Moving selected items to Recycle Bin…".to_string()
            } else {
                "Deleting selected items…".to_string()
            };
            let spawn = thread::Builder::new()
                .name("explorer-delete".into())
                .spawn(move || {
                    let report =
                        delete_targets(&targets, mode, &clean, &worker_cancel, |current| {
                            let _ = tx.send(DeleteEvent::Progress(current));
                            repaint.request_repaint();
                        });
                    let _ = tx.send(DeleteEvent::Finished(report));
                    repaint.request_repaint();
                });
            match spawn {
                Ok(_) => {
                    self.delete_job = Some(DeleteJob {
                        cancel,
                        mode,
                        deleted_paths,
                        rx,
                        status,
                    });
                }
                Err(e) => self.notice = Some((e.to_string(), SYSTEM_RED)),
            }
            ctx.request_repaint();
        }
    }

    pub(in crate::app) fn show(
        &mut self,
        ui: &mut Ui,
        card: Rect,
        footer: Rect,
        interactive: bool,
    ) -> bool {
        view::show(self, ui, card, footer, interactive)
    }
}

fn snapshot_signature(snapshot: &DiskSnapshot) -> (String, u64, usize) {
    (
        snapshot.drive_root.clone(),
        snapshot.used_bytes,
        snapshot.clean_items.len(),
    )
}

fn format_delete_notice(report: &DeleteReport, mode: DeleteMode) -> (String, Color32) {
    let mut parts = Vec::new();
    if report.removed_items > 0 {
        let count = format_count(report.removed_items as u64);
        match mode {
            DeleteMode::RecycleBin => parts.push(format!(
                "Moved {count} item{} ({}) to Recycle Bin",
                if report.removed_items == 1 { "" } else { "s" },
                view::size_label(report.bytes_recycled)
            )),
            DeleteMode::Permanent => parts.push(format!(
                "Deleted {count} item{} ({} freed)",
                if report.removed_items == 1 { "" } else { "s" },
                view::size_label(report.bytes_freed)
            )),
        }
    }
    if report.skipped_protected > 0 {
        parts.push(format!("{} protected kept", report.skipped_protected));
    }
    if report.skipped_failed > 0 {
        parts.push(format!("{} in use or skipped", report.skipped_failed));
    }
    if parts.is_empty() {
        return ("Nothing was deleted.".into(), SYSTEM_RED);
    }
    let color = if report.skipped_failed == 0 && report.removed_items > 0 {
        SYSTEM_GREEN
    } else {
        SYSTEM_RED
    };
    (parts.join("  ·  "), color)
}

pub(super) fn file_type_label(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return "Folder".to_string();
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return "File".to_string();
    };
    let lower = ext.to_ascii_lowercase();
    match lower.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg" | "heic" | "avif" => {
            format!("{} image", lower.to_ascii_uppercase())
        }
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" => {
            format!("{} video", lower.to_ascii_uppercase())
        }
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "opus" => {
            format!("{} audio", lower.to_ascii_uppercase())
        }
        "exe" | "msi" | "msix" => format!("{} app", lower.to_ascii_uppercase()),
        "zip" | "7z" | "rar" | "tar" | "gz" => format!("{} archive", lower.to_ascii_uppercase()),
        "txt" | "md" | "log" | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "csv" => {
            format!("{} text", lower.to_ascii_uppercase())
        }
        "pdf" => "PDF doc".to_string(),
        _ if ext.len() <= 8 => format!("{} file", ext.to_ascii_uppercase()),
        _ => "File".to_string(),
    }
}

fn build_drive_entries(drives: &[String], clean: &CleanIndex) -> Vec<Entry> {
    drives
        .iter()
        .map(|drive| {
            let (total, used, free) = query_disk_space(drive).unwrap_or((0, 0, 0));
            let is_scanned = drive.eq_ignore_ascii_case(&clean.drive_root);
            let cleanable_bytes = if is_scanned {
                clean
                    .category_totals
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != Category::Trash.index())
                    .fold(0u64, |acc, (_, (_, c))| acc.saturating_add(*c))
            } else {
                0
            };
            let label = format!("Local Disk ({})", drive.trim_end_matches('\\'));
            let subtitle = format!("{drive}  ·  {} free of {}", format_gb(free), format_gb(total));
            let search_key = format!("{} {}", label.to_ascii_lowercase(), drive.to_ascii_lowercase());
            Entry {
                name: label,
                subtitle,
                path: PathBuf::from(drive),
                kind: EntryKind::Drive { total, free },
                size: Some(used),
                size_note: None,
                cleanable_bytes,
                modified: 0,
                type_label: "Drive".into(),
                date_label: "—".into(),
                safety: Safety::Protected("Drive root cannot be deleted."),
                icon_cat: Category::SystemData,
                search_key,
                in_trash: false,
                companion_meta: None,
                children: Vec::new(),
            }
        })
        .collect()
}

fn build_category_entries(cat: Category, clean: &CleanIndex) -> Vec<Entry> {
    let mut entries: Vec<Entry> = clean.category_roots[cat.index()]
        .iter()
        .map(|root| {
            let meta = fs::symlink_metadata(&root.path).ok();
            let modified = meta.as_ref().map_or(0, MetadataExt::last_write_time);
            let reparse = meta
                .as_ref()
                .is_some_and(|m| is_reparse_or_cloud_only(m.file_attributes()));
            let safety = classify_safety(&root.path, root.is_dir, reparse, clean);
            let (cleanable_bytes, _) =
                clean.cleanable_for(&root.path, root.is_dir, Some(root.bytes));
            let cleanable_bytes = cleanable_bytes.max(root.cleanable_bytes);
            let kind = if root.is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            let icon_cat = if root.is_dir {
                cat
            } else {
                classify_path_category(&root.path)
            };
            let subtitle = root.path.display().to_string();
            let search_key = format!(
                "{} {}",
                root.label.to_ascii_lowercase(),
                subtitle.to_ascii_lowercase()
            );
            Entry {
                name: root.label.clone(),
                subtitle,
                path: root.path.clone(),
                kind,
                size: Some(root.bytes),
                size_note: None,
                cleanable_bytes,
                modified,
                type_label: file_type_label(&root.path, root.is_dir),
                date_label: view::format_filetime(modified),
                safety,
                icon_cat,
                search_key,
                in_trash: false,
                companion_meta: None,
                children: Vec::new(),
            }
        })
        .collect();

    // If Apps is opened while the initial scan is still running, seed standard app folders.
    if cat == Category::Apps && entries.is_empty() {
        let drive = Path::new(&clean.drive_root);
        let mut fallback = vec![
            drive.join("Program Files"),
            drive.join("Program Files (x86)"),
        ];
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let programs = PathBuf::from(local).join("Programs");
            if programs.starts_with(drive) {
                fallback.push(programs);
            }
        }
        for path in fallback {
            if !path.is_dir() {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let subtitle = path.display().to_string();
            let safety = classify_safety(&path, true, false, clean);
            let search_key = format!("{} {}", name.to_ascii_lowercase(), subtitle.to_ascii_lowercase());
            entries.push(Entry {
                name,
                subtitle,
                path,
                kind: EntryKind::Dir,
                size: None,
                size_note: None,
                cleanable_bytes: 0,
                modified: 0,
                type_label: "Folder".into(),
                date_label: "—".into(),
                safety,
                icon_cat: Category::Apps,
                search_key,
                in_trash: false,
                companion_meta: None,
                children: Vec::new(),
            });
        }
    }
    entries
}

fn build_cleanable_entries(
    targets: Vec<(PathBuf, bool, Category, u64)>,
    clean: &CleanIndex,
) -> Vec<Entry> {
    targets
        .into_iter()
        .map(|(path, is_dir, cat, bytes)| {
            let meta = fs::symlink_metadata(&path).ok();
            let modified = meta.as_ref().map_or(0, MetadataExt::last_write_time);
            let reparse = meta
                .as_ref()
                .is_some_and(|m| is_reparse_or_cloud_only(m.file_attributes()));
            let safety = classify_safety(&path, is_dir, reparse, clean);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let subtitle = path.display().to_string();
            let search_key = format!(
                "{} {}",
                name.to_ascii_lowercase(),
                subtitle.to_ascii_lowercase()
            );
            Entry {
                name,
                subtitle,
                path: path.clone(),
                kind: if is_dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                size: Some(bytes),
                size_note: None,
                cleanable_bytes: bytes,
                modified,
                type_label: file_type_label(&path, is_dir),
                date_label: view::format_filetime(modified),
                safety,
                icon_cat: if is_dir {
                    cat
                } else {
                    classify_path_category(&path)
                },
                search_key,
                in_trash: false,
                companion_meta: None,
                children: Vec::new(),
            }
        })
        .collect()
}

fn enumerate_trash_dir(sid_dir: &Path) -> (Vec<Entry>, Vec<(usize, PathBuf)>) {
    let mut entries = Vec::new();
    let mut dirs_to_measure = Vec::new();
    let Ok(read) = fs::read_dir(sid_dir) else {
        return (entries, dirs_to_measure);
    };
    for item in read.flatten() {
        let i_path = item.path();
        let i_name = item.file_name().to_string_lossy().into_owned();
        if i_name.len() < 3 || !i_name[..2].eq_ignore_ascii_case("$I") {
            continue;
        }
        let Ok(raw) = fs::read(&i_path) else {
            continue;
        };
        let Some((orig_path, orig_size, deleted_ft)) = parse_recycle_metadata(&raw) else {
            continue;
        };
        let r_name = format!("$R{}", &i_name[2..]);
        let r_path = sid_dir.join(r_name);
        let Ok(r_meta) = fs::symlink_metadata(&r_path) else {
            continue;
        };
        if is_reparse_or_cloud_only(r_meta.file_attributes()) {
            continue;
        }
        let is_dir = r_meta.is_dir();
        let name = orig_path
            .rsplit(['\\', '/'])
            .find(|s| !s.is_empty())
            .unwrap_or(&orig_path)
            .to_owned();
        let subtitle = format!("From {orig_path}");
        let size = if orig_size > 0 {
            Some(orig_size)
        } else if !is_dir {
            Some(r_meta.len())
        } else {
            None
        };
        let idx = entries.len();
        if is_dir {
            dirs_to_measure.push((idx, r_path.clone()));
        }
        let search_key = format!(
            "{} {}",
            name.to_ascii_lowercase(),
            orig_path.to_ascii_lowercase()
        );
        entries.push(Entry {
            name,
            subtitle,
            path: r_path,
            kind: if is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            size,
            size_note: None,
            cleanable_bytes: size.unwrap_or(0),
            modified: deleted_ft,
            type_label: file_type_label(Path::new(&orig_path), is_dir),
            date_label: view::format_filetime(deleted_ft),
            safety: Safety::Cleanable,
            icon_cat: if is_dir {
                Category::Trash
            } else {
                classify_path_category(Path::new(&orig_path))
            },
            search_key,
            in_trash: true,
            companion_meta: Some(i_path),
            children: Vec::new(),
        });
    }
    (entries, dirs_to_measure)
}

fn spawn_trash_job(drive_root: String, clean: Arc<CleanIndex>, ctx: egui::Context) -> DirJob {
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("explorer-trash".into())
        .spawn(move || {
            let bin_root = PathBuf::from(format!("{drive_root}$Recycle.Bin"));
            let mut entries = Vec::new();
            let mut dirs_to_measure = Vec::new();
            let sid_dirs: Vec<PathBuf> = if let Some(sid) = crate::desktop::current_user_sid() {
                let own = bin_root.join(sid);
                if own.is_dir() {
                    vec![own]
                } else {
                    Vec::new()
                }
            } else if let Ok(rd) = fs::read_dir(&bin_root) {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.starts_with("S-"))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            for sid_dir in sid_dirs {
                let base = entries.len();
                let (mut found, subdirs) = enumerate_trash_dir(&sid_dir);
                entries.append(&mut found);
                for (i, p) in subdirs {
                    dirs_to_measure.push((base + i, p));
                }
            }
            if tx.send(DirEvent::Listed(entries)).is_err() {
                return;
            }
            ctx.request_repaint();

            let tasks: Vec<(usize, PathBuf, bool, bool)> = dirs_to_measure
                .into_iter()
                .map(|(idx, p)| (idx, p, true, true))
                .collect();
            spawn_parallel_measure(tasks, true, clean, worker_cancel, tx, ctx);
        });
    DirJob {
        cancel,
        rx,
        loading_list: true,
        measuring_dirs: true,
    }
}

fn spawn_roots_trees_job(
    roots: Vec<(usize, PathBuf, bool, bool)>,
    clean: Arc<CleanIndex>,
    ctx: egui::Context,
) -> DirJob {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    spawn_parallel_measure(roots, false, clean, cancel.clone(), tx, ctx);
    DirJob {
        cancel,
        rx,
        loading_list: false,
        measuring_dirs: true,
    }
}

fn spawn_parallel_measure(
    tasks: Vec<(usize, PathBuf, bool, bool)>,
    in_trash: bool,
    clean: Arc<CleanIndex>,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DirEvent>,
    ctx: egui::Context,
) {
    if tasks.is_empty() {
        let _ = tx.send(DirEvent::Done);
        ctx.request_repaint();
        return;
    }
    let worker_count = tasks.len().min(4);
    let tasks = Arc::new(tasks);
    let next = Arc::new(AtomicUsize::new(0));
    let remaining = Arc::new(AtomicUsize::new(worker_count));
    let bin_key = format!("{}$recycle.bin", clean.drive_root.to_ascii_lowercase());

    for w in 0..worker_count {
        let w_tasks = Arc::clone(&tasks);
        let w_next = Arc::clone(&next);
        let w_remaining = Arc::clone(&remaining);
        let w_clean = Arc::clone(&clean);
        let w_cancel = Arc::clone(&cancel);
        let w_tx = tx.clone();
        let w_ctx = ctx.clone();
        let w_bin_key = bin_key.clone();
        let spawn = thread::Builder::new()
            .name(format!("explorer-measure-{w}"))
            .spawn(move || {
                loop {
                    if w_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let slot = w_next.fetch_add(1, Ordering::Relaxed);
                    let Some((idx, path, need_size, want_tree)) = w_tasks.get(slot) else {
                        break;
                    };
                    let (mut bytes, children, opened) = if *want_tree {
                        measure_dir_tree(path, 2, in_trash, &w_clean, &w_cancel)
                    } else {
                        let (b, ok) = measure_dir_bytes_flat(path, &w_cancel);
                        (b, Vec::new(), ok)
                    };
                    if w_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let known = w_clean.known_dir_bytes(path);
                    if normalize_key(path) == w_bin_key {
                        if let Some(k) = known {
                            bytes = bytes.max(k);
                        }
                    }
                    let measure = if !opened && bytes == 0 {
                        if let Some(k) = known {
                            if *need_size {
                                FolderMeasure::Bytes(k)
                            } else {
                                FolderMeasure::KeepExisting
                            }
                        } else if *need_size {
                            FolderMeasure::Restricted
                        } else {
                            FolderMeasure::KeepExisting
                        }
                    } else if *need_size {
                        FolderMeasure::Bytes(bytes)
                    } else {
                        FolderMeasure::KeepExisting
                    };
                    if w_tx
                        .send(DirEvent::FolderTrees(vec![(*idx, measure, children)]))
                        .is_err()
                    {
                        break;
                    }
                    w_ctx.request_repaint();
                }
                if w_remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                    let _ = w_tx.send(DirEvent::Done);
                    w_ctx.request_repaint();
                }
            });
        if spawn.is_err() && remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _ = tx.send(DirEvent::Done);
            ctx.request_repaint();
        }
    }
}

fn spawn_dir_job(
    dir: PathBuf,
    in_trash: bool,
    clean: Arc<CleanIndex>,
    ctx: egui::Context,
) -> DirJob {
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("explorer-dir".into())
        .spawn(move || {
            let Some(dir_str) = dir.to_str() else {
                let _ = tx.send(DirEvent::Error("Folder path is not valid UTF-8.".into()));
                ctx.request_repaint();
                return;
            };
            let dir_trimmed = dir_str.trim_end_matches(['\\', '/']);
            let mut pattern = Vec::with_capacity(512);
            build_extended_search_pattern(dir_trimmed, &mut pattern);
            let mut child_path = String::with_capacity(512);
            child_path.push_str(dir_trimmed);
            child_path.push('\\');
            let prefix_len = child_path.len();

            let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
            let handle = unsafe {
                FindFirstFileExW(
                    pattern.as_ptr(),
                    FindExInfoBasic,
                    (&mut data as *mut WIN32_FIND_DATAW).cast(),
                    FindExSearchNameMatch,
                    std::ptr::null(),
                    FIND_FIRST_EX_LARGE_FETCH,
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                let _ = tx.send(DirEvent::Error(format!(
                    "Unable to open {} (access denied or unavailable).",
                    dir.display()
                )));
                ctx.request_repaint();
                return;
            }

            let mut entries = Vec::new();
            let mut subdirs_to_measure: Vec<(usize, PathBuf, bool, bool)> = Vec::new();
            loop {
                if worker_cancel.load(Ordering::Relaxed) {
                    unsafe { FindClose(handle) };
                    return;
                }
                let name_u16 = entry_name(&data);
                if !is_dot_entry(name_u16) && set_child_name(&mut child_path, prefix_len, name_u16) {
                    let is_dir = (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    let is_link = is_directory_link(data.dwFileAttributes, data.dwReserved0);
                    let cloud_or_reparse = is_reparse_or_cloud_only(data.dwFileAttributes);
                    let path = PathBuf::from(&child_path);
                    let name = child_path[prefix_len..].to_owned();
                    let modified = last_written(&data);
                    let safety_reparse = if is_dir { is_link } else { cloud_or_reparse };
                    let safety = if in_trash && !safety_reparse {
                        Safety::Cleanable
                    } else {
                        classify_safety(&path, is_dir, safety_reparse, &clean)
                    };
                    let (size, size_note) = if is_dir {
                        if is_link {
                            (None, Some(SizeNote::Link))
                        } else {
                            (clean.known_dir_bytes(&path), None)
                        }
                    } else {
                        (Some(file_size(&data)), None)
                    };
                    let (cleanable_bytes, _) = if in_trash && !safety_reparse {
                        (size.unwrap_or(0), true)
                    } else {
                        clean.cleanable_for(&path, is_dir, size)
                    };
                    let type_label = if is_dir && is_link {
                        "Link folder".into()
                    } else if !is_dir && cloud_or_reparse {
                        "Cloud / Link".into()
                    } else {
                        file_type_label(&path, is_dir)
                    };
                    let icon_cat = if is_dir {
                        if safety == Safety::Cleanable {
                            Category::Caches
                        } else if safety.is_protected() {
                            Category::SystemData
                        } else {
                            Category::Documents
                        }
                    } else {
                        classify_path_category(&path)
                    };
                    let subtitle = child_path.clone();
                    let search_key = format!(
                        "{} {}",
                        name.to_ascii_lowercase(),
                        subtitle.to_ascii_lowercase()
                    );
                    let idx = entries.len();
                    if is_dir && !is_link {
                        subdirs_to_measure.push((idx, path.clone(), true, true));
                    }
                    entries.push(Entry {
                        name,
                        subtitle,
                        path,
                        kind: if is_dir {
                            EntryKind::Dir
                        } else {
                            EntryKind::File
                        },
                        size,
                        size_note,
                        cleanable_bytes,
                        modified,
                        type_label,
                        date_label: view::format_filetime(modified),
                        safety,
                        icon_cat,
                        search_key,
                        in_trash,
                        companion_meta: None,
                        children: Vec::new(),
                    });
                }
                if unsafe { FindNextFileW(handle, &mut data) } == 0 {
                    break;
                }
            }
            unsafe { FindClose(handle) };

            if tx.send(DirEvent::Listed(entries)).is_err() {
                return;
            }
            ctx.request_repaint();

            spawn_parallel_measure(subdirs_to_measure, in_trash, clean, worker_cancel, tx, ctx);
        });

    DirJob {
        cancel,
        rx,
        loading_list: true,
        measuring_dirs: true,
    }
}

/// Visits directory entries including OneDrive/WOF cloud-tagged entries while
/// skipping name-surrogate links (NTFS junctions and symlinks) to avoid loops.
fn visit_explorer_entries(
    pattern: &[u16],
    cancel: &AtomicBool,
    mut visit: impl FnMut(&WIN32_FIND_DATAW),
) -> bool {
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return false;
    }
    while !cancel.load(Ordering::Relaxed) {
        if !is_directory_link(data.dwFileAttributes, data.dwReserved0) {
            visit(&data);
        }
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            break;
        }
    }
    unsafe { FindClose(handle) };
    true
}

fn measure_dir_tree(
    root: &Path,
    depth_limit: u8,
    in_trash: bool,
    clean: &CleanIndex,
    cancel: &AtomicBool,
) -> (u64, Vec<SubNode>, bool) {
    if depth_limit == 0 {
        let (bytes, opened) = measure_dir_bytes_flat(root, cancel);
        return (bytes, Vec::new(), opened);
    }
    let Some(dir_str) = root.to_str() else {
        return (0, Vec::new(), false);
    };
    let dir_trimmed = dir_str.trim_end_matches(['\\', '/']);
    let mut pattern = Vec::with_capacity(512);
    build_extended_search_pattern(dir_trimmed, &mut pattern);
    let mut child_path = String::with_capacity(512);
    child_path.push_str(dir_trimmed);
    child_path.push('\\');
    let prefix_len = child_path.len();

    let mut direct_dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut raw_nodes: Vec<(String, PathBuf, u64, bool, Vec<SubNode>)> = Vec::new();
    let mut total = 0u64;

    let opened = visit_explorer_entries(&pattern, cancel, |data| {
        let name = entry_name(data);
        if is_dot_entry(name) || !set_child_name(&mut child_path, prefix_len, name) {
            return;
        }
        let label = child_path[prefix_len..].to_owned();
        let path = PathBuf::from(&child_path);
        if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            direct_dirs.push((label, path));
        } else {
            let bytes = file_size(data);
            total = total.saturating_add(bytes);
            if bytes > 0 {
                raw_nodes.push((label, path, bytes, false, Vec::new()));
            }
        }
    });

    for (label, path) in direct_dirs {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let (bytes, sub_children, _) =
            measure_dir_tree(&path, depth_limit - 1, in_trash, clean, cancel);
        total = total.saturating_add(bytes);
        if bytes > 0 {
            raw_nodes.push((label, path, bytes, true, sub_children));
        }
    }

    raw_nodes.sort_unstable_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    raw_nodes.truncate(if depth_limit >= 2 { 8 } else { 6 });
    let nodes = raw_nodes
        .into_iter()
        .map(|(name, path, bytes, is_dir, children)| {
            let safety = if in_trash {
                Safety::Cleanable
            } else {
                classify_safety(&path, is_dir, false, clean)
            };
            SubNode {
                name,
                path,
                bytes,
                is_dir,
                safety,
                children,
            }
        })
        .collect();
    (total, nodes, opened)
}

fn measure_dir_bytes_flat(root: &Path, cancel: &AtomicBool) -> (u64, bool) {
    let mut stack = vec![root.to_path_buf()];
    let mut pattern = Vec::with_capacity(512);
    let mut child_path = String::with_capacity(512);
    let mut total = 0u64;
    let mut root_opened = false;
    let mut first = true;
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return (total, root_opened);
        }
        let Some(dir_str) = dir.to_str() else {
            first = false;
            continue;
        };
        let dir_trimmed = dir_str.trim_end_matches(['\\', '/']);
        build_extended_search_pattern(dir_trimmed, &mut pattern);
        child_path.clear();
        child_path.push_str(dir_trimmed);
        child_path.push('\\');
        let prefix_len = child_path.len();
        let opened = visit_explorer_entries(&pattern, cancel, |data| {
            let name = entry_name(data);
            if is_dot_entry(name) {
                return;
            }
            if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                if set_child_name(&mut child_path, prefix_len, name) {
                    stack.push(PathBuf::from(&child_path));
                }
            } else {
                total = total.saturating_add(file_size(data));
            }
        });
        if first {
            root_opened = opened;
            first = false;
        }
    }
    (total, root_opened)
}
