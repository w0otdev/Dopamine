use super::safety::{regular_local_entry, DeleteMode, DeleteTarget, Safety};
use super::view::size_label;
use super::Entry;
use crate::app::{bold_font, motion, paint_line, reg_font, sheet, SECONDARY_LABEL, SYSTEM_BLUE, SYSTEM_GREEN, SYSTEM_RED};
use crate::icons::{draw_category_icon, draw_open_arrow_icon, draw_spinner};
use crate::model::{format_count, Category};
use crate::registry::to_wide_null;
use crate::scanner::is_reparse_or_cloud_only;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui};
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Read;
use std::mem::{size_of, zeroed};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

const WHITE: Color32 = Color32::WHITE;
const LABEL: Color32 = Color32::from_gray(188);
const AMBER: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x0A);
pub(super) const TEXT_PREVIEW_LIMIT: usize = 32 * 1024;

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(
        psz_path: *const u16,
        pbc: *mut c_void,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> i32;
}

const IID_ISHELL_ITEM_IMAGE_FACTORY: GUID = GUID {
    data1: 0xbcc1_8b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};
const SIIGBF_RESIZETOFIT: i32 = 0x00;

#[repr(C)]
struct IShellItemImageFactoryVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_image: unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut HBITMAP) -> i32,
}

#[repr(C)]
struct IShellItemImageFactory {
    vtbl: *const IShellItemImageFactoryVtbl,
}

pub(super) enum ModalAction {
    Delete {
        targets: Vec<DeleteTarget>,
        mode: DeleteMode,
    },
    None,
}

pub(super) enum Modal {
    ConfirmDelete(ConfirmDelete),
    Preview(FilePreview),
}

impl Modal {
    pub(super) fn accept(&mut self) -> ModalAction {
        match self {
            Self::ConfirmDelete(confirm) => ModalAction::Delete {
                targets: std::mem::take(&mut confirm.targets),
                mode: confirm.mode,
            },
            Self::Preview(_) => ModalAction::None,
        }
    }

    pub(super) fn draw(
        ui: &mut Ui,
        modal: &mut Self,
        phase: sheet::Phase,
    ) -> Option<sheet::Choice> {
        match modal {
            Self::ConfirmDelete(confirm) => confirm.draw(ui, phase),
            Self::Preview(preview) => preview.draw(ui, phase),
        }
    }
}

pub(super) struct ConfirmDelete {
    pub(super) targets: Vec<DeleteTarget>,
    pub(super) mode: DeleteMode,
    total_bytes: u64,
    cleanable_bytes: u64,
    caution_count: usize,
    normal_count: usize,
    has_dir: bool,
    all_in_trash: bool,
}

impl ConfirmDelete {
    pub(super) fn new(targets: Vec<DeleteTarget>) -> Self {
        let mut total_bytes = 0u64;
        let mut cleanable_bytes = 0u64;
        let mut caution_count = 0usize;
        let mut normal_count = 0usize;
        let mut has_dir = false;
        let all_in_trash = !targets.is_empty() && targets.iter().all(|t| t.in_trash);
        for t in &targets {
            total_bytes = total_bytes.saturating_add(t.size);
            has_dir |= t.is_dir;
            match t.safety {
                Safety::Cleanable => cleanable_bytes = cleanable_bytes.saturating_add(t.size),
                Safety::Caution => caution_count += 1,
                Safety::Normal => normal_count += 1,
                Safety::Protected(_) => {}
            }
        }
        // Default to Recycle Bin whenever personal or caution items are included,
        // except for items already inside the Recycle Bin.
        let mode = if all_in_trash {
            DeleteMode::Permanent
        } else if caution_count > 0 || normal_count > 0 {
            DeleteMode::RecycleBin
        } else {
            DeleteMode::Permanent
        };
        Self {
            targets,
            mode,
            total_bytes,
            cleanable_bytes,
            caution_count,
            normal_count,
            has_dir,
            all_in_trash,
        }
    }

    fn draw(&mut self, ui: &mut Ui, phase: sheet::Phase) -> Option<sheet::Choice> {
        let active = phase.interactive;
        let rows_vis = self.targets.len().clamp(1, 4);
        let height = 196.0 + rows_vis as f32 * 40.0;
        let (_, rect) = ui.allocate_space(vec2(536.0, height));
        let p = ui.painter().clone();

        let count = self.targets.len();
        let title = format!(
            "Delete {} selected {}?",
            format_count(count as u64),
            if count == 1 { "item" } else { "items" }
        );
        p.text(rect.min, Align2::LEFT_TOP, title, bold_font(19.5), WHITE);

        let breakdown = if self.cleanable_bytes > 0 && self.cleanable_bytes < self.total_bytes {
            format!(
                "{} total  ·  {} cleanable cache",
                size_label(self.total_bytes),
                size_label(self.cleanable_bytes)
            )
        } else {
            size_label(self.total_bytes)
        };
        p.text(
            pos2(rect.right(), rect.top() + 5.0),
            Align2::RIGHT_TOP,
            breakdown,
            reg_font(12.5),
            LABEL,
        );

        // Warning callout banner
        let banner = Rect::from_min_size(rect.min + vec2(0.0, 32.0), vec2(rect.width(), 44.0));
        let (banner_col, banner_text) = if self.all_in_trash {
            (
                AMBER,
                "Selected Recycle Bin items will be permanently removed and cannot be undone."
                    .to_string(),
            )
        } else if self.caution_count > 0 {
            (
                AMBER,
                format!(
                    "Warning: {} non-cache app, project, or executable item{} selected. Removing them may reset settings or break tools.",
                    self.caution_count,
                    if self.caution_count == 1 { "" } else { "s" }
                ),
            )
        } else if self.normal_count > 0 {
            (
                AMBER,
                "Personal files outside app caches are selected. Protected OS and auth files inside folders are kept safe.".to_string(),
            )
        } else if self.has_dir {
            (
                SYSTEM_GREEN,
                "All selected items are safe-to-clean caches. Protected system or sign-in files remain untouched.".to_string(),
            )
        } else {
            (
                SYSTEM_GREEN,
                "All selected items are safe-to-clean cache or temporary files.".to_string(),
            )
        };
        p.rect_filled(banner, CornerRadius::same(10), banner_col.gamma_multiply(0.14));
        p.rect_stroke(
            banner,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, banner_col.gamma_multiply(0.45)),
            StrokeKind::Inside,
        );
        let mut job = egui::text::LayoutJob::simple(
            banner_text,
            reg_font(11.6),
            banner_col.lerp_to_gamma(WHITE, 0.45),
            banner.width() - 20.0,
        );
        job.wrap.max_rows = 2;
        let galley = p.layout_job(job);
        p.galley(
            pos2(banner.left() + 10.0, banner.center().y - galley.size().y * 0.5),
            galley,
            WHITE,
        );

        // Deletion mode toggle: Recycle Bin vs Permanent (locked to Permanent for Recycle Bin items)
        let mode_y = banner.bottom() + 10.0;
        let mode_rect = Rect::from_min_size(pos2(rect.left(), mode_y), vec2(rect.width(), 30.0));
        if self.all_in_trash {
            p.rect_filled(
                mode_rect,
                CornerRadius::same(9),
                SYSTEM_RED.gamma_multiply(0.20),
            );
            p.rect_stroke(
                mode_rect,
                CornerRadius::same(9),
                Stroke::new(1.0_f32, SYSTEM_RED.gamma_multiply(0.65)),
                StrokeKind::Inside,
            );
            p.text(
                mode_rect.center(),
                Align2::CENTER_CENTER,
                "Permanent removal from Recycle Bin",
                bold_font(12.0),
                WHITE,
            );
        } else {
            let half = (mode_rect.width() - 8.0) * 0.5;
            let left_btn = Rect::from_min_size(mode_rect.min, vec2(half, 30.0));
            let right_btn =
                Rect::from_min_size(pos2(left_btn.right() + 8.0, mode_y), vec2(half, 30.0));
            for (btn, mode, label) in [
                (left_btn, DeleteMode::RecycleBin, "Recycle Bin (undoable)"),
                (right_btn, DeleteMode::Permanent, "Permanent (free space now)"),
            ] {
                let selected = self.mode == mode;
                let id = ui.id().with(("del_mode", mode as u8));
                let resp = ui.interact(btn, id, if active { Sense::click() } else { Sense::hover() });
                let hover = motion::control(ui.ctx(), id.with("hover"), active && resp.hovered());
                let fill = if selected {
                    if mode == DeleteMode::Permanent {
                        SYSTEM_RED.gamma_multiply(0.24)
                    } else {
                        SYSTEM_BLUE.gamma_multiply(0.24)
                    }
                } else {
                    Color32::from_gray(42).lerp_to_gamma(Color32::from_gray(54), hover)
                };
                let stroke = if selected {
                    if mode == DeleteMode::Permanent {
                        SYSTEM_RED.gamma_multiply(0.75)
                    } else {
                        SYSTEM_BLUE.gamma_multiply(0.8)
                    }
                } else {
                    Color32::from_gray(64)
                };
                p.rect_filled(btn, CornerRadius::same(9), fill);
                p.rect_stroke(
                    btn,
                    CornerRadius::same(9),
                    Stroke::new(1.0_f32, stroke),
                    StrokeKind::Inside,
                );
                p.text(
                    btn.center(),
                    Align2::CENTER_CENTER,
                    label,
                    bold_font(12.0),
                    if selected { WHITE } else { LABEL },
                );
                if active && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.mode = mode;
                }
            }
        }

        // Manifest list of selected targets
        let list = Rect::from_min_max(
            pos2(rect.left(), mode_rect.bottom() + 10.0),
            pos2(rect.right(), rect.bottom() - 48.0),
        );
        p.rect_filled(list, CornerRadius::same(10), Color32::from_rgb(20, 20, 23));
        p.rect_stroke(
            list,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, Color32::from_gray(46)),
            StrokeKind::Inside,
        );
        let inner = list.shrink2(vec2(6.0, 4.0));
        let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("del_manifest").max_rect(inner));
        pane.set_clip_rect(ui.clip_rect().intersect(inner));
        pane.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .min_scrolled_height(0.0)
            .enable_scrolling(active)
            .show_rows(&mut pane, 40.0, self.targets.len(), |ui, range| {
                for idx in range {
                    let t = &self.targets[idx];
                    let (_, row) = ui.allocate_space(vec2(inner.width() - 8.0, 40.0));
                    let rp = ui.painter();
                    if idx > 0 {
                        rp.hline(
                            row.left() + 4.0..=row.right() - 4.0,
                            row.top(),
                            Stroke::new(1.0_f32, Color32::from_gray(34)),
                        );
                    }
                    let name = t
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| t.path.display().to_string());
                    let tag = match t.safety {
                        Safety::Cleanable => ("Cleanable", SYSTEM_GREEN),
                        Safety::Caution => ("Caution", AMBER),
                        _ => ("Personal", LABEL),
                    };
                    let size_txt = size_label(t.size);
                    let size_w = rp
                        .layout_no_wrap(size_txt.clone(), reg_font(11.6), WHITE)
                        .size()
                        .x;
                    rp.text(
                        pos2(row.right() - 6.0, row.center().y - 7.5),
                        Align2::RIGHT_CENTER,
                        size_txt,
                        reg_font(11.6),
                        LABEL,
                    );
                    rp.text(
                        pos2(row.right() - 6.0, row.center().y + 8.0),
                        Align2::RIGHT_CENTER,
                        tag.0,
                        bold_font(10.0),
                        tag.1,
                    );
                    let max_w = (row.width() - size_w - 28.0).max(80.0);
                    paint_line(
                        rp,
                        pos2(row.left() + 6.0, row.center().y - 7.5),
                        Align2::LEFT_CENTER,
                        &name,
                        bold_font(12.2),
                        WHITE,
                        max_w,
                    );
                    let loc = t.path.display().to_string();
                    paint_line(
                        rp,
                        pos2(row.left() + 6.0, row.center().y + 8.0),
                        Align2::LEFT_CENTER,
                        &loc,
                        reg_font(10.8),
                        SECONDARY_LABEL,
                        row.width() - 88.0,
                    );
                }
            });

        let confirm_label = if self.mode == DeleteMode::RecycleBin {
            "Move to Trash"
        } else {
            "Delete permanently"
        };
        modal_actions(
            ui,
            rect,
            "Cancel",
            confirm_label,
            active,
            !self.targets.is_empty(),
            self.mode == DeleteMode::Permanent,
        )
    }
}

pub(super) enum PreviewBody {
    Loading,
    Text { text: String, truncated: bool },
    Image {
        texture: egui::TextureHandle,
        dims: (u32, u32),
    },
    MetadataOnly(&'static str),
}

enum PreviewResult {
    Text { text: String, truncated: bool },
    Image {
        image: egui::ColorImage,
        dims: (u32, u32),
    },
    MetadataOnly(&'static str),
}

pub(super) struct FilePreview {
    name: String,
    path: PathBuf,
    size: u64,
    type_label: String,
    date_label: String,
    safety: Safety,
    icon_cat: Category,
    body: PreviewBody,
    cancel: Arc<AtomicBool>,
    rx: Option<Receiver<PreviewResult>>,
}

impl Drop for FilePreview {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FilePreview {
    pub(super) fn start(entry: &Entry, ctx: &egui::Context) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let path = entry.path.clone();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let _ = thread::Builder::new()
            .name("explorer-preview".into())
            .spawn(move || {
                let result = load_preview(&path, &worker_cancel);
                let _ = tx.send(result);
                repaint.request_repaint();
            });
        Self {
            name: entry.name.clone(),
            path: entry.path.clone(),
            size: entry.size.unwrap_or(0),
            type_label: entry.type_label.clone(),
            date_label: entry.date_label.clone(),
            safety: entry.safety,
            icon_cat: entry.icon_cat,
            body: PreviewBody::Loading,
            cancel,
            rx: Some(rx),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.rx {
            if let Ok(result) = rx.try_recv() {
                self.body = match result {
                    PreviewResult::Text { text, truncated } => {
                        PreviewBody::Text { text, truncated }
                    }
                    PreviewResult::Image { image, dims } => {
                        let texture = ctx.load_texture(
                            format!("preview_{}", self.path.display()),
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                        PreviewBody::Image { texture, dims }
                    }
                    PreviewResult::MetadataOnly(reason) => PreviewBody::MetadataOnly(reason),
                };
                self.rx = None;
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui, phase: sheet::Phase) -> Option<sheet::Choice> {
        self.poll(ui.ctx());
        let active = phase.interactive;
        let (_, rect) = ui.allocate_space(vec2(584.0, 356.0));
        let p = ui.painter().clone();

        draw_category_icon(
            &p,
            Rect::from_min_size(rect.min + vec2(0.0, 2.0), vec2(20.0, 20.0)),
            self.icon_cat,
            1.0,
        );
        paint_line(
            &p,
            rect.min + vec2(28.0, 1.0),
            Align2::LEFT_TOP,
            &self.name,
            bold_font(18.0),
            WHITE,
            rect.width() - 120.0,
        );
        let (badge_text, badge_col) = match self.safety {
            Safety::Cleanable => ("Cleanable", SYSTEM_GREEN),
            Safety::Caution => ("Caution", AMBER),
            Safety::Protected(_) => ("Protected", SYSTEM_RED),
            Safety::Normal => ("Personal", LABEL),
        };
        let badge_r = Rect::from_min_size(pos2(rect.right() - 80.0, rect.top() + 2.0), vec2(80.0, 20.0));
        p.rect_filled(badge_r, CornerRadius::same(10), badge_col.gamma_multiply(0.18));
        p.rect_stroke(
            badge_r,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, badge_col.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
        p.text(badge_r.center(), Align2::CENTER_CENTER, badge_text, bold_font(10.5), badge_col);

        // Exact location + metadata strip
        let path_str = self.path.display().to_string();
        let (path_r, cut) = paint_line(
            &p,
            rect.min + vec2(0.0, 28.0),
            Align2::LEFT_TOP,
            &path_str,
            reg_font(11.3),
            SECONDARY_LABEL,
            rect.width(),
        );
        if cut && active {
            ui.interact(path_r, ui.id().with("preview_path"), Sense::hover())
                .on_hover_text(&path_str);
        }
        let meta_line = format!(
            "{}  ({} bytes)   ·   {}   ·   Modified {}",
            size_label(self.size),
            format_count(self.size),
            self.type_label,
            self.date_label
        );
        paint_line(
            &p,
            rect.min + vec2(0.0, 46.0),
            Align2::LEFT_TOP,
            &meta_line,
            reg_font(11.8),
            LABEL,
            rect.width(),
        );

        let canvas = Rect::from_min_max(
            rect.min + vec2(0.0, 70.0),
            pos2(rect.right(), rect.bottom() - 44.0),
        );
        p.rect_filled(canvas, CornerRadius::same(12), Color32::from_rgb(16, 16, 19));
        p.rect_stroke(
            canvas,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, Color32::from_gray(46)),
            StrokeKind::Inside,
        );

        match &self.body {
            PreviewBody::Loading => {
                let time = ui.input(|i| i.time);
                let angle = if motion::animations_enabled() {
                    ui.ctx().request_repaint();
                    (time * 5.8 % std::f64::consts::TAU) as f32
                } else {
                    0.0
                };
                draw_spinner(&p, canvas.center() - vec2(0.0, 10.0), 18.0, angle, LABEL);
                p.text(
                    canvas.center() + vec2(0.0, 14.0),
                    Align2::CENTER_CENTER,
                    "Loading preview…",
                    reg_font(12.2),
                    SECONDARY_LABEL,
                );
            }
            PreviewBody::Text { text, truncated } => {
                let text_box = canvas.shrink2(vec2(10.0, 8.0));
                let mut pane =
                    ui.new_child(egui::UiBuilder::new().id_salt("preview_text").max_rect(text_box));
                pane.set_clip_rect(ui.clip_rect().intersect(text_box));
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .enable_scrolling(active)
                    .show(&mut pane, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .font(reg_font(11.6))
                                    .color(Color32::from_gray(225)),
                            )
                            .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                        if *truncated {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new("Showing first 32 KB of file.")
                                    .font(reg_font(11.0))
                                    .color(SECONDARY_LABEL),
                            );
                        }
                    });
            }
            PreviewBody::Image { texture, dims } => {
                let inner = canvas.shrink(12.0);
                let (iw, ih) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
                let scale = (inner.width() / iw).min(inner.height() / ih).min(1.0);
                let size = vec2(iw * scale, ih * scale);
                let img_rect = Rect::from_center_size(inner.center(), size);
                p.image(
                    texture.id(),
                    img_rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    WHITE,
                );
            }
            PreviewBody::MetadataOnly(reason) => {
                p.text(
                    canvas.center() - vec2(0.0, 10.0),
                    Align2::CENTER_CENTER,
                    *reason,
                    bold_font(13.0),
                    LABEL,
                );
                if let Some(note) = self.safety.reason() {
                    paint_line(
                        &p,
                        canvas.center() + vec2(0.0, 14.0),
                        Align2::CENTER_CENTER,
                        note,
                        reg_font(11.5),
                        SECONDARY_LABEL,
                        canvas.width() - 32.0,
                    );
                }
            }
        }

        // Bottom bar: Show in File Explorer + Done
        let reveal_rect = Rect::from_min_size(pos2(rect.left(), rect.bottom() - 32.0), vec2(154.0, 32.0));
        let reveal_id = ui.id().with("preview_reveal");
        let reveal_resp = ui.interact(
            reveal_rect,
            reveal_id,
            if active { Sense::click() } else { Sense::hover() },
        );
        let rhover = motion::control(ui.ctx(), reveal_id.with("hover"), active && reveal_resp.hovered());
        p.rect_filled(
            reveal_rect,
            CornerRadius::same(16),
            Color32::from_gray(48).lerp_to_gamma(Color32::from_gray(64), rhover),
        );
        p.text(
            reveal_rect.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            "Show in Explorer",
            bold_font(12.2),
            WHITE,
        );
        draw_open_arrow_icon(&p, reveal_rect.right_center() - vec2(16.0, 0.0), 10.0, WHITE);
        if active
            && reveal_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            reveal_in_explorer(&self.path);
        }

        let done_rect = Rect::from_min_size(rect.right_bottom() - vec2(84.0, 32.0), vec2(84.0, 32.0));
        let done_id = ui.id().with("preview_done");
        let done_resp = ui.interact(
            done_rect,
            done_id,
            if active { Sense::click() } else { Sense::hover() },
        );
        let dhover = motion::control(ui.ctx(), done_id.with("hover"), active && done_resp.hovered());
        p.rect_filled(
            done_rect,
            CornerRadius::same(16),
            SYSTEM_BLUE.lerp_to_gamma(WHITE, dhover * 0.14),
        );
        p.text(done_rect.center(), Align2::CENTER_CENTER, "Done", bold_font(12.6), WHITE);
        if active
            && done_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            return Some(sheet::Choice::Cancel);
        }
        None
    }
}

pub(super) fn reveal_in_explorer(path: &Path) {
    let explorer = crate::tweaks::windows_dir().join("explorer.exe");
    let mut cmd = Command::new(explorer);
    if path.is_dir() {
        cmd.arg(path);
    } else {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path.as_os_str());
        cmd.arg(arg);
    }
    let _ = cmd.spawn();
}

fn is_text_extension(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "txt"
            | "md"
            | "markdown"
            | "log"
            | "json"
            | "jsonc"
            | "jsonl"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "csv"
            | "tsv"
            | "rs"
            | "py"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "wgsl"
            | "glsl"
            | "hlsl"
            | "ps1"
            | "psm1"
            | "bat"
            | "cmd"
            | "sh"
            | "c"
            | "cpp"
            | "cc"
            | "h"
            | "hpp"
            | "cs"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "rb"
            | "php"
            | "lua"
            | "sql"
            | "gitignore"
            | "gitattributes"
            | "editorconfig"
            | "lock"
    )
}

fn is_visual_extension(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "bmp"
            | "gif"
            | "ico"
            | "svg"
            | "heic"
            | "heif"
            | "avif"
            | "tif"
            | "tiff"
            | "mp4"
            | "mov"
            | "mkv"
            | "avi"
            | "wmv"
            | "webm"
            | "pdf"
    )
}

pub(super) fn decode_text_preview(raw: &[u8], file_size: u64) -> Option<(String, bool)> {
    let truncated = file_size as usize > raw.len();
    if raw.starts_with(&[0xFF, 0xFE]) && raw.len() >= 2 {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let text = String::from_utf16_lossy(&units);
        return Some((text, truncated));
    }
    if raw.starts_with(&[0xFE, 0xFF]) && raw.len() >= 2 {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        let text = String::from_utf16_lossy(&units);
        return Some((text, truncated));
    }
    let slice = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if slice.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(slice) {
        Ok(s) => s.to_owned(),
        Err(e) if e.valid_up_to() > 0 && truncated => {
            std::str::from_utf8(&slice[..e.valid_up_to()]).ok()?.to_owned()
        }
        Err(_) => return None,
    };
    Some((text, truncated))
}

fn load_preview(path: &Path, cancel: &AtomicBool) -> PreviewResult {
    if cancel.load(Ordering::Relaxed) {
        return PreviewResult::MetadataOnly("Preview cancelled.");
    }
    if !regular_local_entry(path, false) {
        return PreviewResult::MetadataOnly(
            "Preview unavailable for links, cloud-only placeholders, or inaccessible files.",
        );
    }
    let ext_lower = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if is_visual_extension(&ext_lower) {
        if let Some((image, dims)) = load_shell_thumbnail(path, 520, 224) {
            return PreviewResult::Image { image, dims };
        }
        return PreviewResult::MetadataOnly("Windows Shell could not generate a visual preview.");
    }

    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    else {
        return PreviewResult::MetadataOnly("Cannot open file for preview (in use or access denied).");
    };
    let Ok(meta) = file.metadata() else {
        return PreviewResult::MetadataOnly("File metadata unavailable.");
    };
    if is_reparse_or_cloud_only(meta.file_attributes()) || !meta.is_file() {
        return PreviewResult::MetadataOnly("Preview unavailable for this file type.");
    }
    let should_try_text =
        is_text_extension(&ext_lower) || (ext_lower.is_empty() && meta.len() <= 64 * 1024);
    if !should_try_text {
        return PreviewResult::MetadataOnly("Binary file — inline preview is not supported.");
    }
    let to_read = (meta.len() as usize).min(TEXT_PREVIEW_LIMIT);
    let mut buf = vec![0u8; to_read];
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    match decode_text_preview(&buf, meta.len()) {
        Some((text, truncated)) => PreviewResult::Text { text, truncated },
        None => PreviewResult::MetadataOnly("Binary content — inline text preview unavailable."),
    }
}

fn load_shell_thumbnail(path: &Path, max_w: i32, max_h: i32) -> Option<(egui::ColorImage, (u32, u32))> {
    let wide = to_wide_null(path.to_str()?);
    unsafe {
        let co_hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut factory_ptr: *mut c_void = null_mut();
        let hr = SHCreateItemFromParsingName(
            wide.as_ptr(),
            null_mut(),
            &IID_ISHELL_ITEM_IMAGE_FACTORY,
            &mut factory_ptr,
        );
        let mut out = None;
        if hr >= 0 && !factory_ptr.is_null() {
            let factory = factory_ptr.cast::<IShellItemImageFactory>();
            let mut hbmp: HBITMAP = null_mut();
            let img_hr = ((*(*factory).vtbl).get_image)(
                factory_ptr,
                SIZE {
                    cx: max_w,
                    cy: max_h,
                },
                SIIGBF_RESIZETOFIT,
                &mut hbmp,
            );
            if img_hr >= 0 && !hbmp.is_null() {
                out = hbitmap_to_color_image(hbmp);
                DeleteObject(hbmp.cast());
            }
            ((*(*factory).vtbl).release)(factory_ptr);
        }
        if co_hr >= 0 {
            CoUninitialize();
        }
        out
    }
}

unsafe fn hbitmap_to_color_image(hbmp: HBITMAP) -> Option<(egui::ColorImage, (u32, u32))> {
    let mut bm: BITMAP = zeroed();
    if GetObjectW(
        hbmp.cast(),
        size_of::<BITMAP>() as i32,
        (&mut bm as *mut BITMAP).cast(),
    ) <= 0
    {
        return None;
    }
    let w = bm.bmWidth;
    let h = bm.bmHeight.abs();
    if w <= 0 || h <= 0 || w > 2048 || h > 2048 {
        return None;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
    let rows = GetDIBits(
        dc,
        hbmp,
        0,
        h as u32,
        pixels.as_mut_ptr().cast(),
        &mut bmi,
        DIB_RGB_COLORS,
    );
    DeleteDC(dc);
    if rows == 0 {
        return None;
    }
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    // Opaque 24-bpp sources (JPEG, BMP, video thumbnails) come back with alpha == 0.
    if pixels.chunks_exact(4).all(|p| p[3] == 0) {
        for p in pixels.chunks_exact_mut(4) {
            p[3] = 255;
        }
    }
    Some((
        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels),
        (w as u32, h as u32),
    ))
}

fn modal_actions(
    ui: &Ui,
    rect: Rect,
    cancel: &str,
    confirm: &str,
    active: bool,
    enabled: bool,
    destructive_red: bool,
) -> Option<sheet::Choice> {
    let width = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), bold_font(12.8), WHITE)
            .size()
            .x
            + 30.0
    };
    let confirm_w = width(confirm);
    let cancel_w = width(cancel);
    let confirm_rect = Rect::from_min_size(
        rect.right_bottom() - vec2(confirm_w, 32.0),
        vec2(confirm_w, 32.0),
    );
    let cancel_rect = Rect::from_min_size(
        confirm_rect.left_top() - vec2(cancel_w + 10.0, 0.0),
        vec2(cancel_w, 32.0),
    );
    for (label, bounds, is_confirm) in [(cancel, cancel_rect, false), (confirm, confirm_rect, true)] {
        let id = ui.id().with(("explorer_prompt", label));
        let allowed = active && (!is_confirm || enabled);
        let resp = ui.interact(
            bounds,
            id,
            if allowed { Sense::click() } else { Sense::hover() },
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, allowed, label));
        let focus = allowed && resp.has_focus();
        let hover = motion::control(ui.ctx(), id.with("hover"), allowed && (resp.hovered() || focus));
        let press = motion::control(
            ui.ctx(),
            id.with("press"),
            allowed && resp.is_pointer_button_down_on(),
        );
        let shape = Rect::from_center_size(bounds.center(), bounds.size() * (1.0 - 0.04 * press));
        let alpha = if is_confirm && !enabled { 0.4 } else { 1.0 };
        let base = if !is_confirm {
            Color32::from_gray(58)
        } else if destructive_red {
            Color32::from_rgb(210, 45, 48)
        } else {
            SYSTEM_BLUE
        };
        ui.painter().rect_filled(
            shape,
            CornerRadius::same(16),
            base.lerp_to_gamma(WHITE, hover * 0.14).gamma_multiply(alpha),
        );
        if focus {
            ui.painter().rect_stroke(
                shape.expand(2.0),
                CornerRadius::same(18),
                Stroke::new(1.5_f32, SYSTEM_BLUE),
                StrokeKind::Outside,
            );
        }
        ui.painter().text(
            bounds.center(),
            Align2::CENTER_CENTER,
            label,
            bold_font(12.8),
            WHITE.gamma_multiply(alpha),
        );
        if allowed && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            return Some(if is_confirm {
                sheet::Choice::Confirm
            } else {
                sheet::Choice::Cancel
            });
        }
    }
    None
}
