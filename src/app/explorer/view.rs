use super::modals::reveal_in_explorer;
use super::safety::Safety;
use super::sunburst::{slice_phosphor, ChartAction};
use super::{Entry, EntryKind, Location, Page, Scope, SizeNote, SortCol};
use crate::app::{
    bold_font, clean_button, dropdown, last_toolbar_action, motion, paint_line, refresh_action,
    reg_font, review, tweak_pc, CARD_BG, FOOTER_BG, PAD_X, SECONDARY_LABEL, SYSTEM_BLUE,
    SYSTEM_GREEN, SYSTEM_RED,
};
use crate::glass_ui::{paint_glass, GlassMode, GlassSpec};
use crate::icons::{
    draw_category_icon, draw_check_icon, draw_close_icon, draw_open_arrow_icon, draw_spinner,
    sf_symbol_font, SF_SYSTEM_DATA, SF_TRASH,
};
use crate::model::{format_count, format_gb, Category};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui,
};
use std::path::PathBuf;
use std::process::Command;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;

const WHITE: Color32 = Color32::WHITE;
const MUTED: Color32 = Color32::from_gray(156);
const AMBER: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x0A);

pub(super) fn size_label(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{} KB", bytes.div_ceil(1024)),
        1_048_576..=1_073_741_823 => format!("{} MB", bytes.div_ceil(1024 * 1024)),
        _ => format_gb(bytes),
    }
}

pub(super) fn format_filetime(filetime: u64) -> String {
    const UNIX_TO_FILETIME: u64 = 116_444_736_000_000_000;
    if filetime == 0 {
        return "—".to_string();
    }
    let utc = FILETIME {
        dwLowDateTime: filetime as u32,
        dwHighDateTime: (filetime >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let ticks = if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } != 0 {
        ((local.dwHighDateTime as u64) << 32) | local.dwLowDateTime as u64
    } else {
        filetime
    };
    if ticks < UNIX_TO_FILETIME {
        return "—".to_string();
    }
    let secs = (ticks - UNIX_TO_FILETIME) / 10_000_000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}")
}

fn civil_from_days(days: i64) -> (i64, u64, u64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m, d)
}

pub(super) fn show(
    page: &mut Page,
    ui: &mut Ui,
    card: Rect,
    footer: Rect,
    interactive: bool,
) -> bool {
    let active = interactive && !page.modal() && !page.writing();
    let time = ui.input(|i| i.time);
    let spinning = page.dir_job.is_some() || page.writing();
    let angle = if spinning && motion::animations_enabled() {
        ui.ctx().request_repaint();
        (time * 5.8 % std::f64::consts::TAU) as f32
    } else {
        0.0
    };

    let search_id = ui.id().with("explorer_search");
    let search_focused = ui.memory(|m| m.has_focus(search_id));
    if active && !search_focused {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A)) {
            page.toggle_select_all();
        } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
            page.navigate_up(ui.ctx());
        } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            if let Some(idx) = page.single_selected_file() {
                page.start_preview(idx, ui.ctx());
            }
        }
    }

    if header(page, ui, card, active, angle, search_id) {
        return true;
    }
    breadcrumbs_and_filter(page, ui, card, active);

    // Split Body: Left interactive Polar Phosphor LED Sunburst, Right selectable file/folder list
    let body_top = card.top() + 80.0;
    let body_bot = footer.top() - 4.0;
    let chart_rect = Rect::from_min_max(pos2(card.left() + 22.0, body_top), pos2(card.left() + 294.0, body_bot));
    let right_rect = Rect::from_min_max(pos2(card.left() + 306.0, body_top), pos2(card.right() - 22.0, body_bot));

    let active_cat = page.active_category();
    let (scope_total, scope_cleanable) = current_totals(page);
    let (chart_action, chart_hover) = page.sunburst.show(
        ui,
        chart_rect,
        &page.entries,
        &page.visible,
        &page.selected,
        page.hovered_entry,
        active_cat,
        scope_total,
        scope_cleanable,
        page.can_go_up(),
        page.dir_job.is_some(),
        active,
    );

    column_header(page, ui, right_rect, active);
    let list_rect = Rect::from_min_max(
        pos2(right_rect.left(), body_top + 25.0),
        right_rect.max,
    );
    let list_hover = entry_list(page, ui, list_rect, active_cat, chart_hover, active);
    page.hovered_entry = list_hover.or(chart_hover);

    match chart_action {
        ChartAction::None => {}
        ChartAction::OpenDir(path) => page.open_dir(path, ui.ctx()),
        ChartAction::ToggleFile(vis) => page.toggle_select_vis(vis, false),
        ChartAction::NavigateUp => {
            page.navigate_up(ui.ctx());
        }
    }

    footer_bar(page, ui, footer, active, spinning, angle);
    false
}

fn scope_options(drives: &[String]) -> (Vec<String>, Vec<Scope>) {
    let mut labels = vec!["All drives".to_string()];
    let mut scopes = vec![Scope::Drives];
    for d in drives {
        labels.push(format!("Local Disk ({})", d.trim_end_matches('\\')));
        scopes.push(Scope::Drive(d.clone()));
    }
    for cat in Category::ALL {
        labels.push(cat.label().to_string());
        scopes.push(Scope::Category(cat));
    }
    (labels, scopes)
}

fn header(
    page: &mut Page,
    ui: &mut Ui,
    card: Rect,
    active: bool,
    angle: f32,
    search_id: Id,
) -> bool {
    let start = card.left_top() + vec2(PAD_X, 33.0);
    let scope = page.current_scope();
    let icon_rect = Rect::from_center_size(start + vec2(10.0, 0.0), vec2(20.0, 20.0));
    match scope {
        Scope::Category(cat) => draw_category_icon(ui.painter(), icon_rect, cat, 1.0),
        Scope::Drives | Scope::Drive(_) => draw_drive_icon(ui.painter(), icon_rect, SYSTEM_BLUE),
    }

    let (labels, scopes) = scope_options(&page.drives);
    let current_idx = scopes.iter().position(|s| *s == scope);
    let current_label = current_idx.map(|i| labels[i].as_str()).unwrap_or("Storage");
    let scope_rect = Rect::from_min_size(pos2(start.x + 26.0, 19.0), vec2(150.0, 28.0));
    if let Some(picked) = dropdown::dropdown(
        ui,
        scope_rect,
        ui.id().with("explorer_scope"),
        current_label,
        &labels,
        current_idx,
        active,
        None,
    ) {
        if let Some(next) = scopes.get(picked).cloned() {
            page.navigate_scope(next, ui.ctx());
        }
    }

    let back = last_toolbar_action(card, 96.0);
    let refresh = Rect::from_min_size(back.left_top() - vec2(92.0, 0.0), vec2(84.0, 28.0));
    if tweak_pc::back_button(ui, back, "Storage", active) {
        return true;
    }
    if refresh_action(
        ui,
        refresh,
        "Refresh",
        active && page.dir_job.is_none(),
        angle,
    ) {
        page.refresh(ui.ctx());
    }

    let mut search_left = scope_rect.right() + 8.0;
    if scope == Scope::Category(Category::Apps) {
        let btn = Rect::from_min_size(pos2(search_left, 19.0), vec2(104.0, 28.0));
        if header_pill(ui, btn, "Uninstall apps", false, active) {
            page.open_apps_uninstaller = true;
        }
        search_left = btn.right() + 8.0;
    } else if scope == Scope::Category(Category::Trash) {
        let btn = Rect::from_min_size(pos2(search_left, 19.0), vec2(94.0, 28.0));
        if header_pill(ui, btn, "Open Trash", true, active) {
            let _ = Command::new(crate::tweaks::windows_dir().join("explorer.exe"))
                .arg("shell:RecycleBinFolder")
                .spawn();
        }
        search_left = btn.right() + 8.0;
    }

    let search_w = (refresh.left() - search_left - 8.0).max(96.0);
    let search_rect = Rect::from_min_size(pos2(search_left, 19.0), vec2(search_w, 28.0));
    if search_box(ui, search_rect, search_id, &mut page.query, active) {
        page.rebuild_visible(true);
    }
    false
}

fn header_pill(ui: &Ui, rect: Rect, label: &str, arrow: bool, active: bool) -> bool {
    let id = ui.id().with(("exp_hdr_pill", label));
    let resp = ui.interact(rect, id, if active { Sense::click() } else { Sense::hover() });
    let hover = motion::control(ui.ctx(), id.with("h"), active && (resp.hovered() || resp.has_focus()));
    let press = motion::control(
        ui.ctx(),
        id.with("p"),
        active && resp.is_pointer_button_down_on(),
    );
    let alpha = 0.45 + 0.55 * motion::control(ui.ctx(), id.with("e"), active);
    let draw = Rect::from_center_size(
        rect.center() + vec2(0.0, 0.8 * press),
        rect.size() * (1.0 - 0.04 * press),
    );
    clean_button::paint_glass_pill(
        ui,
        draw,
        Color32::from_rgb(0x23, 0x23, 0x26)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x32), hover),
        0.78,
        Color32::from_white_alpha((145.0 + 50.0 * hover) as u8),
        hover,
        press,
        if active && resp.has_focus() {
            SYSTEM_BLUE
        } else {
            Color32::TRANSPARENT
        },
        CARD_BG,
        alpha,
    );
    let ink = Color32::from_rgb(0xD1, 0xD1, 0xD6)
        .lerp_to_gamma(WHITE, hover)
        .gamma_multiply(alpha);
    if arrow {
        ui.painter().text(
            draw.left_center() + vec2(11.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            bold_font(11.4),
            ink,
        );
        draw_open_arrow_icon(ui.painter(), draw.right_center() - vec2(12.0, 0.0), 9.0, ink);
    } else {
        ui.painter().text(draw.center(), Align2::CENTER_CENTER, label, bold_font(11.4), ink);
    }
    active && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn breadcrumbs_and_filter(page: &mut Page, ui: &Ui, card: Rect, active: bool) {
    let y = card.top() + 64.0;
    let up_rect = Rect::from_center_size(pos2(card.left() + PAD_X + 13.0, y), vec2(26.0, 22.0));
    let can_up = active && page.can_go_up();
    let up_id = ui.id().with("explorer_up");
    let up_resp = ui.interact(
        up_rect,
        up_id,
        if can_up { Sense::click() } else { Sense::hover() },
    );
    up_resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, can_up, "Up"));
    let up_hover = motion::control(ui.ctx(), up_id.with("hover"), can_up && up_resp.hovered());
    let up_press = motion::control(
        ui.ctx(),
        up_id.with("press"),
        can_up && up_resp.is_pointer_button_down_on(),
    );
    let up_alpha = 0.42 + 0.58 * motion::control(ui.ctx(), up_id.with("en"), can_up);
    clean_button::paint_glass_pill(
        ui,
        Rect::from_center_size(up_rect.center(), up_rect.size() * (1.0 - 0.05 * up_press)),
        Color32::from_rgb(0x20, 0x20, 0x24)
            .lerp_to_gamma(Color32::from_rgb(0x2D, 0x2D, 0x34), up_hover),
        0.78,
        Color32::from_white_alpha((110.0 + 60.0 * up_hover) as u8),
        up_hover,
        up_press,
        Color32::TRANSPARENT,
        CARD_BG,
        up_alpha,
    );
    draw_up_icon(
        ui.painter(),
        up_rect.center(),
        if can_up {
            Color32::from_rgb(0xD1, 0xD1, 0xD6).lerp_to_gamma(WHITE, up_hover)
        } else {
            Color32::from_gray(86)
        },
    );
    if can_up
        && up_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Up one level (Backspace)")
            .clicked()
    {
        page.navigate_up(ui.ctx());
        return;
    }

    let toggle_rect = Rect::from_center_size(pos2(card.right() - PAD_X - 74.0, y), vec2(148.0, 22.0));
    cleanable_toggle(page, ui, toggle_rect, active);

    let crumbs = build_breadcrumbs(&page.location);
    let crumb_left = up_rect.right() + 8.0;
    let crumb_right = toggle_rect.left() - 10.0;
    let avail = (crumb_right - crumb_left).max(40.0);

    let widths: Vec<f32> = crumbs
        .iter()
        .map(|(label, _)| {
            ui.painter()
                .layout_no_wrap(label.clone(), bold_font(11.6), WHITE)
                .size()
                .x
                + 10.0
        })
        .collect();
    let sep_w = 12.0;
    let mut visible_indices: Vec<Option<usize>> = Vec::new();
    let total_w: f32 = widths.iter().sum::<f32>() + sep_w * crumbs.len().saturating_sub(1) as f32;
    if total_w <= avail || crumbs.len() <= 2 {
        for i in 0..crumbs.len() {
            visible_indices.push(Some(i));
        }
    } else {
        let mut used = widths[0] + sep_w + 22.0 + sep_w;
        let mut tail = Vec::new();
        for i in (1..crumbs.len()).rev() {
            let need = widths[i] + if tail.is_empty() { 0.0 } else { sep_w };
            if used + need <= avail || tail.is_empty() {
                tail.push(i);
                used += need;
            } else {
                break;
            }
        }
        visible_indices.push(Some(0));
        visible_indices.push(None);
        for i in tail.into_iter().rev() {
            visible_indices.push(Some(i));
        }
    }

    let mut x = crumb_left;
    let mut jump = None;
    for (pos_idx, slot) in visible_indices.iter().enumerate() {
        if pos_idx > 0 {
            draw_chevron_right(ui.painter(), pos2(x + 5.0, y), Color32::from_gray(100));
            x += sep_w;
        }
        match slot {
            None => {
                ui.painter().text(
                    pos2(x + 10.0, y),
                    Align2::CENTER_CENTER,
                    "…",
                    bold_font(11.8),
                    MUTED,
                );
                x += 20.0;
            }
            Some(idx) => {
                let (label, target) = &crumbs[*idx];
                let is_last = *idx + 1 == crumbs.len();
                let w = widths[*idx].min((crumb_right - x).max(24.0));
                let r = Rect::from_min_size(pos2(x, y - 10.0), vec2(w, 20.0));
                let id = ui.id().with(("crumb", *idx, label.as_str()));
                let clickable = active && !is_last;
                let resp = ui.interact(
                    r,
                    id,
                    if clickable { Sense::click() } else { Sense::hover() },
                );
                let hover = motion::control(ui.ctx(), id.with("h"), clickable && resp.hovered());
                if hover > 0.01 {
                    ui.painter().rect_filled(
                        r,
                        CornerRadius::same(6),
                        Color32::from_white_alpha((18.0 * hover) as u8),
                    );
                }
                let ink = if is_last {
                    WHITE
                } else {
                    MUTED.lerp_to_gamma(WHITE, hover)
                };
                paint_line(
                    ui.painter(),
                    pos2(r.left() + 5.0, y),
                    Align2::LEFT_CENTER,
                    label,
                    bold_font(11.6),
                    ink,
                    (w - 10.0).max(12.0),
                );
                if clickable {
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        jump = Some(target.clone());
                    }
                } else if is_last {
                    if let Location::Directory { path, .. } = &page.location {
                        resp.on_hover_text(path.display().to_string());
                    }
                }
                x += w;
            }
        }
    }
    if let Some(target) = jump {
        page.jump_crumb(target, ui.ctx());
    }
}

fn build_breadcrumbs(location: &Location) -> Vec<(String, Location)> {
    match location {
        Location::DrivesOverview => vec![("Drives".into(), Location::DrivesOverview)],
        Location::CategoryRoots(cat) => {
            vec![(cat.label().into(), Location::CategoryRoots(*cat))]
        }
        Location::Directory { path, origin } => {
            let mut out = Vec::new();
            match origin {
                Scope::Drives => out.push(("Drives".into(), Location::DrivesOverview)),
                Scope::Category(cat) => {
                    out.push((cat.label().into(), Location::CategoryRoots(*cat)))
                }
                Scope::Drive(_) => {}
            }
            let mut accum = PathBuf::new();
            for comp in path.components() {
                accum.push(comp);
                if matches!(comp, std::path::Component::RootDir) {
                    continue;
                }
                let raw = comp.as_os_str().to_string_lossy().into_owned();
                let label = raw.trim_end_matches('\\').to_owned();
                if label.is_empty() {
                    continue;
                }
                let mut target_path = accum.clone();
                if label.ends_with(':') {
                    target_path = PathBuf::from(format!("{label}\\"));
                }
                out.push((
                    label,
                    Location::Directory {
                        path: target_path,
                        origin: origin.clone(),
                    },
                ));
            }
            out
        }
    }
}

fn cleanable_toggle(page: &mut Page, ui: &Ui, rect: Rect, active: bool) {
    let id = ui.id().with("explorer_cleanable_toggle");
    clean_button::paint_glass_pill(
        ui,
        rect,
        Color32::from_rgb(0x1B, 0x1B, 0x1E),
        0.88,
        Color32::from_white_alpha(48),
        0.0,
        0.0,
        Color32::TRANSPARENT,
        CARD_BG,
        1.0,
    );
    let t = motion::control(ui.ctx(), id, page.only_cleanable);
    let thumb_x = rect.left() + 2.0 + 58.0 * t;
    let thumb_w = 56.0 + 30.0 * t;
    let thumb_rect = Rect::from_min_size(pos2(thumb_x, rect.top() + 2.0), vec2(thumb_w, 18.0));
    paint_glass(
        ui,
        thumb_rect,
        GlassSpec {
            mode: GlassMode::SegmentedThumb,
            corner_radius: thumb_rect.height() * 0.5,
            bevel: 3.8,
            dispersion: 0.9,
            press: 0.0,
            hover: 0.20,
            tint: Color32::from_rgb(0x34, 0x34, 0x38)
                .lerp_to_gamma(Color32::from_rgb(0x1D, 0x45, 0x2B), t),
            tint_opacity: 0.80,
            rim: Color32::from_white_alpha(150)
                .lerp_to_gamma(SYSTEM_GREEN.lerp_to_gamma(WHITE, 0.35), 0.55 * t),
            backdrop_a: Color32::from_rgb(0x1E, 0x1E, 0x22),
            backdrop_b: Color32::from_rgb(0x46, 0x46, 0x4C),
            backdrop_split: 0.5,
            focus: Color32::TRANSPARENT,
            alpha: 1.0,
        },
    );
    let p = ui.painter();
    let left = rect.with_max_x(rect.left() + 60.0);
    let right = rect.with_min_x(left.right());
    for (target, only, label) in [(left, false, "All"), (right, true, "Cleanable")] {
        let resp = ui.interact(
            target,
            id.with(only),
            if active { Sense::click() } else { Sense::hover() },
        );
        let hover = motion::control(ui.ctx(), resp.id, active && resp.hovered());
        let ink = MUTED.lerp_to_gamma(WHITE, hover.max(if only { t } else { 1.0 - t }));
        p.text(target.center(), Align2::CENTER_CENTER, label, bold_font(11.2), ink);
        if active && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            page.set_only_cleanable(only, ui.ctx());
        }
    }
}

fn column_header(page: &mut Page, ui: &Ui, right_rect: Rect, active: bool) {
    let y = right_rect.top() + 11.0;
    let left = right_rect.left();
    let right = right_rect.right();

    let (sel, total) = page.selectable_counts();
    let mut all_checked = total > 0 && sel > 0;
    let partial = sel > 0 && sel < total;
    let all_rect = Rect::from_min_size(pos2(left, y - 11.0), vec2(26.0, 22.0));
    let (_, changed, _) = review::checkbox(
        ui,
        all_rect,
        ui.id().with("explorer_select_all"),
        "Select all",
        &mut all_checked,
        active && total > 0,
        partial,
    );
    if changed {
        page.toggle_select_all();
    }

    let cols = [
        (SortCol::Name, "Name", Rect::from_min_size(pos2(left + 28.0, y - 11.0), vec2(58.0, 22.0))),
        (SortCol::Type, "Type", Rect::from_min_size(pos2(left + 168.0, y - 11.0), vec2(48.0, 22.0))),
        (SortCol::Date, "Date", Rect::from_min_size(pos2(left + 224.0, y - 11.0), vec2(48.0, 22.0))),
        (SortCol::Size, "Size", Rect::from_min_size(pos2(right - 80.0, y - 11.0), vec2(52.0, 22.0))),
    ];
    for (col, label, rect) in cols {
        if sort_button(
            ui,
            rect,
            label,
            page.sort_col == col,
            page.sort_asc,
            active,
        ) {
            page.set_sort(col);
        }
    }

    ui.painter().hline(
        left..=right,
        right_rect.top() + 23.0,
        Stroke::new(1.0_f32, Color32::from_gray(35)),
    );
}

fn entry_list(
    page: &mut Page,
    ui: &mut Ui,
    list: Rect,
    active_cat: Option<Category>,
    chart_hover: Option<usize>,
    active: bool,
) -> Option<usize> {
    if page.visible.is_empty() {
        let msg = if page.dir_job.as_ref().is_some_and(|j| j.loading_list) {
            "Reading contents…"
        } else if !page.query.is_empty() {
            "No matching items"
        } else if page.only_cleanable {
            "No cleanable items here"
        } else if page.location == Location::CategoryRoots(Category::Trash) {
            "Recycle Bin is empty"
        } else {
            "This folder is empty"
        };
        ui.painter()
            .text(list.center(), Align2::CENTER_CENTER, msg, reg_font(13.0), SECONDARY_LABEL);
        return None;
    }

    let mut pane = ui.new_child(egui::UiBuilder::new().id_salt("explorer_list").max_rect(list));
    pane.set_clip_rect(ui.clip_rect().intersect(list));
    pane.spacing_mut().item_spacing.y = 0.0;

    let mut scroll = egui::ScrollArea::vertical()
        .min_scrolled_height(0.0)
        .enable_scrolling(active);
    if std::mem::take(&mut page.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.0);
    }

    let mut open_path: Option<PathBuf> = None;
    let mut toggle_vis: Option<(usize, bool)> = None;
    let mut preview_idx: Option<usize> = None;
    let mut hovered_row: Option<usize> = None;
    let shift = ui.input(|i| i.modifiers.shift);
    let total_rows = page.visible.len();

    scroll.show_rows(&mut pane, 44.0, total_rows, |ui, range| {
        for vis_idx in range {
            let entry_idx = page.visible[vis_idx];
            let entry = &page.entries[entry_idx];
            let checked = page.selected.contains(&entry.path);
            let (_, bounds) = ui.allocate_space(vec2(list.width() - 8.0, 44.0));
            let id = ui.id().with(("exp_row", entry_idx, &entry.name));
            let (_, swatch) =
                slice_phosphor(active_cat, entry.icon_cat, vis_idx, total_rows, 0, entry.safety);
            let linked_hot = chart_hover == Some(entry_idx);
            let (action, is_hovered) =
                entry_row(ui, bounds, entry, checked, swatch, linked_hot, id, active);
            if is_hovered {
                hovered_row = Some(entry_idx);
            }
            match action {
                RowAction::None => {}
                RowAction::ToggleSelect => toggle_vis = Some((vis_idx, shift)),
                RowAction::OpenDir => open_path = Some(entry.path.clone()),
                RowAction::Preview => preview_idx = Some(entry_idx),
            }
        }
    });

    if let Some((vis_idx, shift_held)) = toggle_vis {
        page.toggle_select_vis(vis_idx, shift_held);
    }
    if let Some(idx) = preview_idx {
        page.start_preview(idx, ui.ctx());
    }
    if let Some(path) = open_path {
        page.open_dir(path, ui.ctx());
    }
    hovered_row
}

enum RowAction {
    None,
    ToggleSelect,
    OpenDir,
    Preview,
}

#[allow(clippy::too_many_arguments)]
fn entry_row(
    ui: &Ui,
    rect: Rect,
    entry: &Entry,
    checked: bool,
    swatch: Color32,
    linked_hot: bool,
    id: Id,
    active: bool,
) -> (RowAction, bool) {
    let p = ui.painter();
    let cy = rect.center().y;
    let left = rect.left();
    let right = rect.right();

    let check_rect = Rect::from_min_size(pos2(left, rect.top() + 4.0), vec2(26.0, rect.height() - 8.0));
    let action_rect = Rect::from_min_size(pos2(right - 24.0, rect.top() + 6.0), vec2(24.0, rect.height() - 12.0));
    let body_rect = Rect::from_min_max(
        pos2(check_rect.right() + 2.0, rect.top()),
        pos2(action_rect.left() - 2.0, rect.bottom()),
    );

    let body_resp = ui.interact(
        body_rect,
        id.with("body"),
        if active { Sense::click() } else { Sense::hover() },
    );
    let pointer_hot = active && (ui.rect_contains_pointer(rect) || body_resp.has_focus());
    let hover = motion::control(ui.ctx(), id.with("hover"), pointer_hot || linked_hot);
    let bg = if checked {
        SYSTEM_BLUE.gamma_multiply((28.0 + 12.0 * hover) / 255.0)
    } else if hover > 0.01 {
        Color32::from_white_alpha((12.0 * hover) as u8).blend(swatch.gamma_multiply(0.08 * hover))
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), CornerRadius::same(10), bg);
    }
    p.hline(
        left + 2.0..=right,
        rect.bottom(),
        Stroke::new(1.0_f32, Color32::from_gray(24)),
    );

    let mut result = RowAction::None;

    if entry.safety.is_protected() {
        let lock_resp = ui.interact(check_rect, id.with("lock"), Sense::hover());
        p.text(
            check_rect.center(),
            Align2::CENTER_CENTER,
            SF_SYSTEM_DATA,
            sf_symbol_font(11.5),
            SYSTEM_RED.gamma_multiply(0.78),
        );
        if let Some(reason) = entry.safety.reason() {
            lock_resp.on_hover_text(reason);
        }
    } else {
        let mut state = checked;
        let (_, changed, _) = review::checkbox(
            ui,
            check_rect,
            id.with("chk"),
            &entry.name,
            &mut state,
            active,
            false,
        );
        if changed {
            result = RowAction::ToggleSelect;
        }
    }

    // Matching Sunburst slice dot + Folder/Drive/File icon
    p.circle_filled(pos2(left + 32.0, cy), 3.6, swatch);
    let icon_rect = Rect::from_center_size(pos2(left + 48.0, cy), vec2(15.0, 15.0));
    match entry.kind {
        EntryKind::Drive { .. } => draw_drive_icon(p, icon_rect, SYSTEM_BLUE),
        EntryKind::Dir => draw_folder_icon(p, icon_rect, swatch),
        EntryKind::File => draw_category_icon(p, icon_rect, entry.icon_cat, 0.95),
    }

    let text_x = left + 61.0;
    let size_right = right - 28.0;

    let (size_str, size_col) = match (entry.size, entry.size_note) {
        (Some(bytes), _) => (size_label(bytes), Color32::from_gray(228)),
        (None, Some(SizeNote::Link)) => ("Link".to_string(), MUTED),
        (None, Some(SizeNote::Restricted)) => ("Restricted".to_string(), AMBER.gamma_multiply(0.85)),
        (None, None) => ("…".to_string(), SECONDARY_LABEL),
    };
    let size_w = p
        .layout_no_wrap(size_str.clone(), reg_font(12.0), WHITE)
        .size()
        .x;
    p.text(
        pos2(size_right, cy - 8.0),
        Align2::RIGHT_CENTER,
        size_str,
        reg_font(12.0),
        size_col,
    );

    let name_max_w = (size_right - size_w - text_x - 10.0).max(70.0);
    let (_, name_cut) = paint_line(
        p,
        pos2(text_x, cy - 8.0),
        Align2::LEFT_CENTER,
        &entry.name,
        bold_font(12.4),
        Color32::from_rgb(0xEB, 0xEB, 0xF5).lerp_to_gamma(WHITE, hover.max(f32::from(checked))),
        name_max_w,
    );

    // Line 2 right sublabel: cleanable bytes, safety note, or compact date
    let (right_sub, right_sub_col) = if entry.is_navigable() && entry.cleanable_bytes > 0 {
        (format!("{} clean", size_label(entry.cleanable_bytes)), SYSTEM_GREEN)
    } else if entry.safety == Safety::Cleanable {
        ("Cleanable".to_string(), SYSTEM_GREEN)
    } else if entry.safety.is_protected() && !matches!(entry.kind, EntryKind::Drive { .. }) {
        ("Protected".to_string(), SYSTEM_RED.lerp_to_gamma(WHITE, 0.25))
    } else if entry.date_label != "—" {
        (entry.date_label[..10.min(entry.date_label.len())].to_string(), MUTED)
    } else {
        (entry.type_label.clone(), MUTED)
    };
    let rsub_w = p
        .layout_no_wrap(right_sub.clone(), reg_font(10.0), WHITE)
        .size()
        .x;
    p.text(
        pos2(size_right, cy + 9.0),
        Align2::RIGHT_CENTER,
        right_sub,
        reg_font(10.0),
        right_sub_col,
    );

    let sub_max = (size_right - rsub_w - text_x - 8.0).max(70.0);
    let (_, path_cut) = paint_line(
        p,
        pos2(text_x, cy + 9.0),
        Align2::LEFT_CENTER,
        &entry.subtitle,
        reg_font(10.4),
        SECONDARY_LABEL,
        sub_max,
    );

    // Right action: Preview eye (files) or chevron (folders/drives)
    let act_resp = ui.interact(
        action_rect,
        id.with("act"),
        if active { Sense::click() } else { Sense::hover() },
    );
    let act_hover = motion::control(ui.ctx(), id.with("act_h"), active && act_resp.hovered());
    if entry.kind == EntryKind::File {
        if act_hover > 0.01 {
            p.rect_filled(
                action_rect,
                CornerRadius::same(7),
                Color32::from_white_alpha((24.0 * act_hover) as u8),
            );
        }
        draw_eye_icon(p, action_rect.center(), MUTED.lerp_to_gamma(WHITE, act_hover));
        if active
            && act_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Preview file (Space)")
                .clicked()
        {
            return (RowAction::Preview, pointer_hot);
        }
    } else {
        draw_chevron_right(
            p,
            action_rect.center(),
            MUTED.lerp_to_gamma(WHITE, hover.max(act_hover)),
        );
        if active && act_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            return (RowAction::OpenDir, pointer_hot);
        }
    }

    if active {
        if (name_cut || path_cut || entry.safety.reason().is_some() || entry.size_note.is_some())
            && body_resp.hovered()
            && !ui.input(|i| i.pointer.any_down())
            && ui.input(|i| {
                let moved = i.pointer.time_since_last_movement();
                let clicked = i.pointer.time_since_last_click();
                moved >= 0.45 && clicked >= moved + 0.1
            })
        {
            paint_row_tooltip(ui.ctx(), id, body_rect, entry);
        }
        let body_resp = body_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if entry.is_navigable() {
            if body_resp.clicked() {
                return (RowAction::OpenDir, pointer_hot);
            }
        } else if body_resp.double_clicked() {
            return (RowAction::Preview, pointer_hot);
        } else if body_resp.clicked() && !entry.safety.is_protected() {
            return (RowAction::ToggleSelect, pointer_hot);
        }
    }

    (result, pointer_hot)
}

fn paint_row_tooltip(ctx: &egui::Context, id: Id, anchor_rect: Rect, entry: &Entry) {
    let tip_p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, id.with("tip")));
    let screen = ctx.screen_rect().shrink(8.0);
    let max_text_w = (screen.width() - 24.0).min(410.0);

    let mut lines: Vec<(String, egui::FontId, Color32)> = vec![
        (entry.name.clone(), bold_font(11.6), WHITE),
        (entry.subtitle.clone(), reg_font(10.6), Color32::from_gray(205)),
        (
            format!("{}  ·  {}", entry.type_label, entry.date_label),
            reg_font(10.2),
            MUTED,
        ),
    ];
    if let Some(reason) = entry.safety.reason() {
        let col = if entry.safety.is_protected() {
            SYSTEM_RED.lerp_to_gamma(WHITE, 0.25)
        } else {
            AMBER
        };
        lines.push((reason.to_string(), reg_font(10.4), col));
    }
    if let Some(note) = entry.size_note {
        let note_text = match note {
            SizeNote::Link => "Junction or symbolic link — size is counted at its real location.",
            SizeNote::Restricted => "Windows restricts reading this protected system folder.",
        };
        lines.push((note_text.to_string(), reg_font(10.2), AMBER));
    }

    let galleys: Vec<_> = lines
        .into_iter()
        .map(|(text, font, col)| tip_p.layout(text, font, col, max_text_w))
        .collect();
    let pad_x = 10.0;
    let pad_y = 7.0;
    let gap = 3.0;
    let content_w = galleys
        .iter()
        .map(|g| g.size().x)
        .fold(0.0_f32, f32::max);
    let content_h = galleys.iter().map(|g| g.size().y).sum::<f32>()
        + gap * galleys.len().saturating_sub(1) as f32;
    let box_size = vec2(content_w + pad_x * 2.0, content_h + pad_y * 2.0);

    let x = anchor_rect
        .left()
        .min(screen.right() - box_size.x)
        .max(screen.left());
    let y = if anchor_rect.bottom() + 6.0 + box_size.y <= screen.bottom() {
        anchor_rect.bottom() + 6.0
    } else {
        (anchor_rect.top() - 6.0 - box_size.y).max(screen.top())
    };
    let tip_rect = Rect::from_min_size(pos2(x, y), box_size);
    tip_p.rect_filled(tip_rect, CornerRadius::same(8), Color32::from_rgba_unmultiplied(24, 25, 30, 246));
    tip_p.rect_stroke(
        tip_rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, Color32::from_gray(64)),
        StrokeKind::Inside,
    );
    let mut ty = tip_rect.top() + pad_y;
    for galley in galleys {
        let h = galley.size().y;
        tip_p.galley(pos2(tip_rect.left() + pad_x, ty), galley, WHITE);
        ty += h + gap;
    }
}

fn footer_bar(page: &mut Page, ui: &Ui, footer: Rect, active: bool, spinning: bool, angle: f32) {
    let left = footer.left_center() + vec2(PAD_X, 0.0);
    let (sel_count, sel_bytes, sel_cleanable, sel_caution) = page.selection_stats();
    let cleaning_anim = page.writing() || page.sunburst.is_animating();

    let (msg, color) = if let Some(job) = &page.delete_job {
        (job.status.clone(), WHITE)
    } else if sel_count > 0 {
        let mut s = format!(
            "{} selected  ·  {}",
            format_count(sel_count as u64),
            size_label(sel_bytes)
        );
        if sel_caution {
            s.push_str("  ·  Includes non-cache files");
        } else if sel_cleanable > 0 {
            s.push_str(&format!("  ({} cleanable)", size_label(sel_cleanable)));
        }
        (s, if sel_caution { AMBER } else { WHITE })
    } else if let Some((text, col)) = &page.notice {
        (text.clone(), *col)
    } else if page.dir_job.as_ref().is_some_and(|j| j.measuring_dirs) {
        ("Mapping subfolders…".to_string(), SECONDARY_LABEL)
    } else {
        let (total, cleanable) = current_totals(page);
        let summary = if cleanable > 0 {
            format!(
                "{} items  ·  {} used  ·  {} cleanable",
                format_count(page.visible.len() as u64),
                size_label(total),
                size_label(cleanable)
            )
        } else {
            format!(
                "{} items  ·  {} used",
                format_count(page.visible.len() as u64),
                size_label(total)
            )
        };
        (summary, SECONDARY_LABEL)
    };

    let mut status_end;
    if cleaning_anim {
        let broom_action = clean_button::Action::Cleaning;
        let w = broom_action.width(ui);
        let bounds = Rect::from_center_size(
            pos2(footer.right() - PAD_X - w * 0.5, footer.center().y),
            vec2(w, 32.0),
        );
        broom_action.paint(
            ui,
            ui.id().with("explorer_cleaning_broom"),
            bounds,
            clean_button::Motion {
                alpha: 1.0,
                press: 0.0,
                hover: 0.0,
                focused: false,
            },
        );
        status_end = bounds.left() - 12.0;
    } else {
        let del_label = if sel_count > 0 {
            format!("Delete ({sel_count})")
        } else {
            "Delete".to_string()
        };
        let del_w = ui
            .painter()
            .layout_no_wrap(del_label.clone(), bold_font(12.4), WHITE)
            .size()
            .x
            + 40.0;
        let del_rect = Rect::from_center_size(
            pos2(footer.right() - PAD_X - del_w * 0.5, footer.center().y),
            vec2(del_w, 32.0),
        );
        let can_del = active && sel_count > 0;
        let del_id = ui.id().with("explorer_delete_btn");
        let del_resp = ui.interact(
            del_rect,
            del_id,
            if can_del { Sense::click() } else { Sense::hover() },
        );
        del_resp
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, can_del, &del_label));
        let dhover = motion::control(
            ui.ctx(),
            del_id.with("h"),
            can_del && (del_resp.hovered() || del_resp.has_focus()),
        );
        let dpress = motion::control(
            ui.ctx(),
            del_id.with("p"),
            can_del && del_resp.is_pointer_button_down_on(),
        );
        let denabled = motion::control(ui.ctx(), del_id.with("e"), can_del);
        let dshape = Rect::from_center_size(
            del_rect.center() + vec2(0.0, 0.8 * dpress),
            del_rect.size() * (1.0 - 0.04 * dpress),
        );
        let dalpha = 0.42 + 0.58 * denabled;
        let tint = Color32::from_rgb(0x28, 0x28, 0x2C).lerp_to_gamma(
            Color32::from_rgb(0xC8, 0x28, 0x2E).lerp_to_gamma(WHITE, 0.12 * dhover),
            denabled,
        );
        let rim = Color32::from_white_alpha(120).lerp_to_gamma(
            Color32::from_rgb(0xFF, 0xB8, 0xB8),
            denabled,
        );
        clean_button::paint_glass_pill(
            ui,
            dshape,
            tint,
            0.82,
            rim,
            dhover,
            dpress,
            if can_del && del_resp.has_focus() {
                WHITE
            } else {
                Color32::TRANSPARENT
            },
            FOOTER_BG,
            dalpha,
        );
        ui.painter().text(
            pos2(dshape.left() + 18.0, dshape.center().y),
            Align2::CENTER_CENTER,
            SF_TRASH,
            sf_symbol_font(12.0),
            WHITE.gamma_multiply(dalpha),
        );
        ui.painter().text(
            pos2(dshape.left() + 29.0, dshape.center().y),
            Align2::LEFT_CENTER,
            &del_label,
            bold_font(12.2),
            WHITE.gamma_multiply(dalpha),
        );
        if can_del && del_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            page.prompt_delete();
        }
        status_end = del_rect.left() - 12.0;

        if let Some(file_idx) = page.single_selected_file() {
            let prev_rect = Rect::from_center_size(
                pos2(del_rect.left() - 48.0, footer.center().y),
                vec2(78.0, 32.0),
            );
            if footer_pill(ui, prev_rect, "Preview", false, active) {
                page.start_preview(file_idx, ui.ctx());
            }
            status_end = prev_rect.left() - 12.0;
        } else if let Location::Directory { path, .. } = &page.location {
            let open_rect = Rect::from_center_size(
                pos2(del_rect.left() - 46.0, footer.center().y),
                vec2(74.0, 32.0),
            );
            if footer_pill(ui, open_rect, "Open", true, active) {
                reveal_in_explorer(path);
            }
            status_end = open_rect.left() - 12.0;
        }
    }

    let status_x = if spinning {
        draw_spinner(ui.painter(), left + vec2(8.0, 0.0), 14.0, angle, SECONDARY_LABEL);
        left + vec2(23.0, 0.0)
    } else if color == SYSTEM_GREEN {
        draw_check_icon(ui.painter(), left + vec2(8.0, 0.0), 14.0, SYSTEM_GREEN);
        left + vec2(23.0, 0.0)
    } else {
        left
    };
    let (bounds, cut) = paint_line(
        ui.painter(),
        status_x,
        Align2::LEFT_CENTER,
        &msg,
        reg_font(12.0),
        color,
        (status_end - status_x.x).max(60.0),
    );
    if cut {
        ui.interact(bounds, ui.id().with("exp_status"), Sense::hover())
            .on_hover_text(msg);
    }
}

fn current_totals(page: &Page) -> (u64, u64) {
    if let Location::CategoryRoots(cat) = page.location {
        if !page.only_cleanable && page.query.is_empty() && cat != Category::Trash {
            let (total, cleanable) = page.clean.category_totals[cat.index()];
            if total > 0 {
                return (total, cleanable);
            }
        }
    }
    let mut total = 0u64;
    let mut cleanable = 0u64;
    for &idx in &page.visible {
        let e = &page.entries[idx];
        total = total.saturating_add(e.size.unwrap_or(0));
        cleanable = cleanable.saturating_add(e.cleanable_bytes);
    }
    (total, cleanable)
}

fn footer_pill(ui: &Ui, rect: Rect, label: &str, arrow: bool, active: bool) -> bool {
    let id = ui.id().with(("exp_pill", label));
    let resp = ui.interact(rect, id, if active { Sense::click() } else { Sense::hover() });
    let hover = motion::control(ui.ctx(), id.with("h"), active && (resp.hovered() || resp.has_focus()));
    let press = motion::control(
        ui.ctx(),
        id.with("p"),
        active && resp.is_pointer_button_down_on(),
    );
    let alpha = 0.45 + 0.55 * motion::control(ui.ctx(), id.with("e"), active);
    let draw = Rect::from_center_size(
        rect.center() + vec2(0.0, 0.8 * press),
        rect.size() * (1.0 - 0.04 * press),
    );
    clean_button::paint_glass_pill(
        ui,
        draw,
        Color32::from_rgb(0x28, 0x28, 0x2C)
            .lerp_to_gamma(Color32::from_rgb(0x34, 0x34, 0x39), hover),
        0.78 + 0.08 * hover,
        Color32::from_white_alpha((160.0 + 45.0 * hover) as u8),
        hover,
        press,
        if active && resp.has_focus() {
            SYSTEM_BLUE
        } else {
            Color32::TRANSPARENT
        },
        FOOTER_BG,
        alpha,
    );
    let ink = WHITE.gamma_multiply(alpha);
    if arrow {
        ui.painter().text(
            draw.left_center() + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            bold_font(12.0),
            ink,
        );
        draw_open_arrow_icon(ui.painter(), draw.right_center() - vec2(14.0, 0.0), 9.5, ink);
    } else {
        ui.painter().text(draw.center(), Align2::CENTER_CENTER, label, bold_font(12.0), ink);
    }
    active && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn search_box(ui: &mut Ui, rect: Rect, id: Id, query: &mut String, active: bool) -> bool {
    let focused = active && ui.memory(|m| m.has_focus(id));
    let t = motion::control(ui.ctx(), id.with("focus"), focused);
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(14), Color32::from_rgb(24, 24, 28));
    paint_glass(
        ui,
        rect,
        GlassSpec {
            mode: GlassMode::FrameRim,
            corner_radius: rect.height() * 0.5,
            bevel: 4.0,
            dispersion: 0.0,
            press: 0.0,
            hover: t,
            tint: Color32::TRANSPARENT,
            tint_opacity: 0.0,
            rim: Color32::WHITE.lerp_to_gamma(SYSTEM_BLUE, t),
            backdrop_a: CARD_BG,
            backdrop_b: Color32::TRANSPARENT,
            backdrop_split: 0.0,
            focus: Color32::TRANSPARENT,
            alpha: 0.75 + 0.25 * t,
        },
    );
    if t > 0.01 {
        p.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.2_f32, SYSTEM_BLUE.gamma_multiply(0.75 * t)),
            StrokeKind::Inside,
        );
    }
    let lens = rect.left_center() + vec2(13.0, -1.0);
    let stroke = Stroke::new(1.5_f32, MUTED.lerp_to_gamma(WHITE, t));
    p.circle_stroke(lens, 4.0, stroke);
    p.line_segment([lens + vec2(2.9, 2.9), lens + vec2(6.0, 6.0)], stroke);
    let edit = rect.shrink2(vec2(24.0, 3.0));
    let resp = ui.put(
        edit,
        egui::TextEdit::singleline(query)
            .id(id)
            .font(reg_font(12.0))
            .text_color(WHITE)
            .hint_text(egui::RichText::new("Filter…").color(MUTED))
            .frame(false)
            .interactive(active)
            .margin(0.0)
            .vertical_align(egui::Align::Center)
            .desired_width(edit.width())
            .char_limit(128),
    );
    if !query.is_empty() {
        let clear = Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), vec2(22.0, 22.0));
        let cresp = ui.interact(
            clear,
            id.with("clear"),
            if active { Sense::click() } else { Sense::hover() },
        );
        draw_close_icon(
            &p,
            clear.center(),
            9.0,
            if cresp.hovered() { WHITE } else { MUTED },
        );
        if active && cresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            query.clear();
            ui.memory_mut(|m| m.request_focus(id));
            return true;
        }
    }
    resp.changed()
}

fn sort_button(
    ui: &Ui,
    rect: Rect,
    label: &str,
    selected: bool,
    ascending: bool,
    active: bool,
) -> bool {
    let id = ui.id().with(("exp_sort", label));
    let resp = ui.interact(rect, id, if active { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, active, label));
    let hover = motion::control(ui.ctx(), id.with("h"), active && (resp.hovered() || resp.has_focus()));
    let amount = motion::control(ui.ctx(), id.with("s"), selected);
    let color = MUTED
        .lerp_to_gamma(SYSTEM_BLUE, amount)
        .lerp_to_gamma(WHITE, hover);
    let text = ui.painter().text(
        rect.left_center() + vec2(2.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        bold_font(11.3),
        color,
    );
    let center = text.right_center() + vec2(8.0, 0.0);
    let dy = 1.5 * (1.0 - 2.0 * motion::control(ui.ctx(), id.with("up"), ascending));
    ui.painter().add(Shape::line(
        vec![
            center + vec2(-3.0, -dy),
            center + vec2(0.0, dy),
            center + vec2(3.0, -dy),
        ],
        Stroke::new(1.5_f32, color.gamma_multiply(amount.max(hover))),
    ));
    active && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn draw_folder_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(1.0);
    let tab = Rect::from_min_size(r.min, vec2(r.width() * 0.45, r.height() * 0.28));
    let body = Rect::from_min_max(pos2(r.left(), r.top() + r.height() * 0.22), r.max);
    painter.rect_filled(tab, CornerRadius::same(2), color.gamma_multiply(0.85));
    painter.rect_filled(body, CornerRadius::same(3), color);
}

fn draw_drive_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let body = Rect::from_center_size(rect.center(), vec2(rect.width() - 2.0, rect.height() * 0.64));
    painter.rect_stroke(body, CornerRadius::same(3), Stroke::new(1.5_f32, color), StrokeKind::Inside);
    painter.circle_filled(pos2(body.right() - 4.0, body.center().y), 1.4, color);
    painter.line_segment(
        [
            pos2(body.left() + 3.0, body.center().y),
            pos2(body.right() - 8.0, body.center().y),
        ],
        Stroke::new(1.3_f32, color.gamma_multiply(0.7)),
    );
}

fn draw_eye_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    let top = vec![
        center + vec2(-6.0, 0.0),
        center + vec2(-2.8, -3.2),
        center + vec2(0.0, -4.0),
        center + vec2(2.8, -3.2),
        center + vec2(6.0, 0.0),
    ];
    let bot = vec![
        center + vec2(-6.0, 0.0),
        center + vec2(-2.8, 3.2),
        center + vec2(0.0, 4.0),
        center + vec2(2.8, 3.2),
        center + vec2(6.0, 0.0),
    ];
    painter.add(Shape::line(top, stroke));
    painter.add(Shape::line(bot, stroke));
    painter.circle_filled(center, 1.9, color);
}

fn draw_up_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    painter.line_segment([center + vec2(0.0, 4.5), center + vec2(0.0, -4.0)], stroke);
    painter.add(Shape::line(
        vec![
            center + vec2(-3.8, -0.5),
            center + vec2(0.0, -4.3),
            center + vec2(3.8, -0.5),
        ],
        stroke,
    ));
}

fn draw_chevron_right(painter: &egui::Painter, center: Pos2, color: Color32) {
    painter.add(Shape::line(
        vec![
            center + vec2(-2.0, -3.5),
            center + vec2(2.0, 0.0),
            center + vec2(-2.0, 3.5),
        ],
        Stroke::new(1.5_f32, color),
    ));
}
