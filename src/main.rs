#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod bar;
mod desktop;
mod glass_ui;
mod icons;
mod installed;
mod model;
mod registry;
mod release;
mod scanner;
mod tweaks;

use app::{apply_native_rounded_frame, DopamineApp, CARD_H, CARD_W};
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
pub use scanner::trim_working_set;
use std::sync::Arc;

const HEAVY: &str = "SF Pro Rounded Heavy";

fn app_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let face = FontData::from_static(include_bytes!("../assets/SF-Pro-Rounded-Heavy.otf"));
    fonts.font_data.insert(HEAVY.into(), Arc::new(face));
    for family in [
        FontFamily::Proportional,
        FontFamily::Monospace,
        FontFamily::Name("bold".into()),
        FontFamily::Name("sub_bold".into()),
        FontFamily::Name("sf_symbols".into()),
    ] {
        fonts.families.insert(family, vec![HEAVY.into()]);
    }
    fonts
}

fn load_app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    let text = registry::to_wide_null(message);
    let title = registry::to_wide_null("Dopamine");
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

fn main() -> eframe::Result<()> {
    // Release builds abort on panic with no console; say so instead of vanishing.
    std::panic::set_hook(Box::new(|info| show_error(&format!("Dopamine stopped unexpectedly.\n\n{info}"))));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = app::parse_launch_args(&args);
    if !scanner::is_process_elevated() {
        // Ask once before starting the UI or any scan. A cancelled request ends this launch.
        if args.first().map(String::as_str) != Some("--elevation-requested") {
            scanner::launch_elevated(std::ptr::null_mut(), &launch.elevation_args());
        }
        return Ok(());
    }
    if desktop::elevated_as_different_user() {
        show_error(
            "Dopamine was approved with a different Windows account, so it would clean that \
             account's files and registry instead of yours.\n\nSign in with an administrator \
             account and run Dopamine again.",
        );
        return Ok(());
    }

    let wgpu_options = eframe::egui_wgpu::WgpuConfiguration {
        present_mode: wgpu::PresentMode::Fifo,
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
            eframe::egui_wgpu::WgpuSetupCreateNew {
                instance_descriptor: wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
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

    let result = eframe::run_native(
        "Dopamine",
        options,
        Box::new(|cc| {
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                let mut renderer = rs.renderer.write();
                glass_ui::init_resources(&rs.device, rs.target_format, &mut renderer.callback_resources);
                bar::init_glass_resources(&rs.device, rs.target_format, &mut renderer.callback_resources);
            }
            cc.egui_ctx.set_fonts(app_fonts());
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
            Ok(Box::new(DopamineApp::new(hwnd, launch, &cc.egui_ctx)))
        }),
    );
    if let Err(error) = &result {
        show_error(&format!("Dopamine could not open its window.\n\n{error}"));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_families_use_rounded_heavy() {
        let fonts = app_fonts();
        assert_eq!(fonts.font_data.len(), 1);
        assert!(fonts.font_data.contains_key(HEAVY));
        for family in [
            FontFamily::Proportional,
            FontFamily::Monospace,
            FontFamily::Name("bold".into()),
            FontFamily::Name("sub_bold".into()),
            FontFamily::Name("sf_symbols".into()),
        ] {
            let list = fonts.families.get(&family).expect("missing font family");
            assert_eq!(list.as_slice(), [HEAVY], "unexpected face for {family:?}");
        }
    }
}
