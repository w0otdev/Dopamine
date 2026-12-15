#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod bar;
mod glass_ui;
mod icons;
mod model;
mod registry;
mod scanner;
mod tweaks;

use app::{apply_native_rounded_frame, DopamineApp, CARD_H, CARD_W};
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
pub use scanner::trim_working_set;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

fn font_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(5);
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        dirs.push(std::path::Path::new(&local_app).join(r"Microsoft\Windows\Fonts"));
    }
    let win_fonts = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(|r| PathBuf::from(r).join("Fonts"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\Fonts"));
    dirs.push(win_fonts);
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dl = std::path::Path::new(&profile).join("Downloads");
        dirs.push(dl.join("SF-Pro-Rounded"));
        dirs.push(dl);
    }
    dirs
}

fn find_font_path(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    for name in names {
        for dir in dirs {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn load_font_slot(
    fonts: &mut FontDefinitions,
    dirs: &[PathBuf],
    loaded_by_path: &mut HashMap<String, &'static str>,
    slot_key: &'static str,
    names: &[&str],
) -> Option<&'static str> {
    let path = find_font_path(dirs, names)?;
    let norm = path.to_string_lossy().to_ascii_lowercase();
    if let Some(&existing_key) = loaded_by_path.get(&norm) {
        return Some(existing_key);
    }
    let bytes = std::fs::read(&path).ok()?;
    fonts
        .font_data
        .insert(slot_key.to_owned(), Arc::new(FontData::from_owned(bytes)));
    loaded_by_path.insert(norm, slot_key);
    Some(slot_key)
}

fn build_system_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let dirs = font_search_dirs();
    let mut loaded_by_path = HashMap::with_capacity(4);

    let heavy_key = load_font_slot(
        &mut fonts,
        &dirs,
        &mut loaded_by_path,
        "sf_heavy",
        &[
            "SF-Pro-Rounded-Heavy.otf",
            "SF-Pro-Rounded-Bold.otf",
            "segoeuib.ttf",
            "segoeui.ttf",
        ],
    );
    let bold_key = load_font_slot(
        &mut fonts,
        &dirs,
        &mut loaded_by_path,
        "sf_bold",
        &[
            "SF-Pro-Rounded-Bold.otf",
            "SF-Pro-Rounded-Heavy.otf",
            "segoeuib.ttf",
            "segoeui.ttf",
        ],
    );
    let regular_key = load_font_slot(
        &mut fonts,
        &dirs,
        &mut loaded_by_path,
        "sf_regular",
        &[
            "SF-Pro-Rounded-Medium.otf",
            "SF-Pro-Rounded-Regular.otf",
            "segoeui.ttf",
        ],
    );
    let semi_key = load_font_slot(
        &mut fonts,
        &dirs,
        &mut loaded_by_path,
        "sf_semi",
        &[
            "SF-Pro-Rounded-Semibold.otf",
            "SF-Pro-Rounded-Medium.otf",
            "segoeui.ttf",
            "segoeuib.ttf",
        ],
    );

    {
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        let mut idx = 0;
        // Body text uses the Medium cut (Regular reads too thin on dark); heavier cuts are fallbacks only.
        if let Some(rk) = regular_key {
            prop.insert(idx, rk.to_owned());
            idx += 1;
        }
        if let Some(sk) = semi_key.filter(|sk| Some(*sk) != regular_key) {
            prop.insert(idx, sk.to_owned());
            idx += 1;
        }
        if let Some(hk) = heavy_key {
            if Some(hk) != semi_key {
                prop.insert(idx, hk.to_owned());
            }
        }
    }

    if let Some(hk) = heavy_key {
        let mut bold_list = vec![hk.to_owned()];
        if let Some(sk) = semi_key {
            if sk != hk {
                bold_list.push(sk.to_owned());
            }
        }
        fonts
            .families
            .insert(FontFamily::Name("bold".into()), bold_list);
        fonts
            .families
            .insert(FontFamily::Name("sf_symbols".into()), vec![hk.to_owned()]);
    } else {
        let fallback = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(FontFamily::Name("bold".into()), fallback.clone());
        fonts
            .families
            .insert(FontFamily::Name("sf_symbols".into()), fallback);
    }

    // Secondary emphasis (status text, labels) uses Semibold, falling back to Bold.
    if let Some(sk) = semi_key.or(bold_key) {
        let mut sub_list = vec![sk.to_owned()];
        if let Some(bk) = bold_key {
            if bk != sk {
                sub_list.push(bk.to_owned());
            }
        }
        fonts
            .families
            .insert(FontFamily::Name("sub_bold".into()), sub_list);
    } else {
        let fallback = fonts
            .families
            .get(&FontFamily::Name("bold".into()))
            .or_else(|| fonts.families.get(&FontFamily::Proportional))
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(FontFamily::Name("sub_bold".into()), fallback);
    }

    if fonts
        .families
        .get(&FontFamily::Monospace)
        .is_none_or(Vec::is_empty)
    {
        let prop = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts.families.insert(FontFamily::Monospace, prop);
    }

    fonts
}

fn load_system_fonts(ctx: &egui::Context) {
    ctx.set_fonts(build_system_fonts());
}

fn load_app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = app::parse_launch_args(&args);
    if !scanner::is_process_elevated() {
        // Ask once before starting the UI or any scan. A cancelled request ends this launch.
        if args.first().map(String::as_str) != Some("--elevation-requested") {
            scanner::launch_elevated(std::ptr::null_mut(), &launch.elevation_args());
        }
        return Ok(());
    }

    let wgpu_options = eframe::egui_wgpu::WgpuConfiguration {
        present_mode: wgpu::PresentMode::Fifo,
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
            eframe::egui_wgpu::WgpuSetupCreateNew {
                instance_descriptor: wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::VULKAN,
                    ..Default::default()
                },
                power_preference: wgpu::PowerPreference::LowPower,
                device_descriptor: Arc::new(|adapter| wgpu::DeviceDescriptor {
                    label: Some("dopamine_vulkan_device"),
                    required_features: wgpu::Features::default(),
                    required_limits: wgpu::Limits::downlevel_defaults()
                        .using_resolution(adapter.limits()),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                }),
                ..Default::default()
            },
        ),
        ..Default::default()
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([CARD_W, CARD_H])
            .with_decorations(false)
            .with_transparent(false)
            .with_resizable(false)
            .with_title("Dopamine")
            .with_icon(load_app_icon()),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        ..Default::default()
    };

    eframe::run_native(
        "Dopamine",
        options,
        Box::new(|cc| {
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                let mut renderer = rs.renderer.write();
                glass_ui::init_resources(&rs.device, rs.target_format, &mut renderer.callback_resources);
                bar::init_glass_resources(&rs.device, rs.target_format, &mut renderer.callback_resources);
            }
            load_system_fonts(&cc.egui_ctx);
            cc.egui_ctx.style_mut(|s| {
                s.visuals.panel_fill = egui::Color32::BLACK;
                s.visuals.window_fill = egui::Color32::from_rgb(0x1E, 0x1E, 0x21); // popups and tooltips
                s.visuals.menu_corner_radius = egui::CornerRadius::same(12);
                s.visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_white_alpha(16);
                s.visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
                s.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(8);
                s.visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(10, 132, 255, 80);
                s.visuals.window_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(40));
            });
            let hwnd = cc
                .window_handle()
                .ok()
                .and_then(|h| match h.as_raw() {
                    RawWindowHandle::Win32(w) => Some(w.hwnd.get() as windows_sys::Win32::Foundation::HWND),
                    _ => None,
                })
                .unwrap_or(std::ptr::null_mut());
            let ppp = cc.egui_ctx.pixels_per_point();
            apply_native_rounded_frame(hwnd, 16.0, ppp);
            Ok(Box::new(DopamineApp::new(hwnd, launch)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_fonts_deduplicate_paths_and_populate_families() {
        let fonts = build_system_fonts();
        assert!(!fonts.font_data.is_empty());
        assert!(
            fonts.font_data.len() <= 4,
            "unexpected extra font blobs: {}",
            fonts.font_data.len()
        );
        for family in [
            FontFamily::Proportional,
            FontFamily::Monospace,
            FontFamily::Name("bold".into()),
            FontFamily::Name("sub_bold".into()),
            FontFamily::Name("sf_symbols".into()),
        ] {
            let list = fonts.families.get(&family).expect("missing font family");
            assert!(!list.is_empty(), "font family {family:?} should not be empty");
        }
    }
}
