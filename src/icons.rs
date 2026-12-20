use crate::model::Category;
use eframe::egui::{self, Color32, FontFamily, FontId, Painter, Pos2, Rect, vec2};
use std::sync::LazyLock;

// Verified Apple SF Symbols PUA glyphs embedded in SF-Pro-Rounded-Heavy.otf
pub const SF_APPS: char = '\u{100688}'; // square.grid.2x2.fill
pub const SF_DEVELOPER: char = '\u{100A8F}'; // apple.terminal.fill
pub const SF_SOCIAL_BROWSER: char = '\u{1001AA}'; // globe
pub const SF_MEDIA: char = '\u{1003B7}'; // film.fill
pub const SF_DOCUMENTS: char = '\u{100240}'; // text.document.fill
pub const SF_INSTALLERS: char = '\u{10041B}'; // shippingbox.fill
pub const SF_SYSTEM_DATA: char = '\u{1003A1}'; // lock.fill
pub const SF_CACHES: char = '\u{10041F}'; // square.stack.3d.up.fill
pub const SF_TRASH: char = '\u{100212}'; // trash.fill

pub const SF_RESCAN: char = '\u{100148}'; // arrow.clockwise
pub const SF_SPINNER: char = '\u{1001EF}'; // rays
pub const SF_CHECK: char = '\u{100063}'; // checkmark.circle.fill
pub const SF_CLOSE: char = '\u{100184}'; // xmark
pub const SF_OPEN_ARROW: char = '\u{10012F}'; // arrow.up.right
pub const SF_HAMMER: char = '\u{100645}'; // hammer.fill

static SF_SYMBOLS_FAMILY: LazyLock<FontFamily> =
    LazyLock::new(|| FontFamily::Name("sf_symbols".into()));

pub fn sf_symbol_font(size: f32) -> FontId {
    FontId::new(size, SF_SYMBOLS_FAMILY.clone())
}

pub const fn category_symbol(cat: Category) -> char {
    match cat {
        Category::Apps => SF_APPS,
        Category::Developer => SF_DEVELOPER,
        Category::SocialBrowser => SF_SOCIAL_BROWSER,
        Category::Media => SF_MEDIA,
        Category::Documents => SF_DOCUMENTS,
        Category::Installers => SF_INSTALLERS,
        Category::SystemData => SF_SYSTEM_DATA,
        Category::Caches => SF_CACHES,
        Category::Trash => SF_TRASH,
    }
}

fn draw_sf_symbol(
    painter: &Painter,
    center: Pos2,
    glyph: char,
    size: f32,
    color: Color32,
    angle: f32,
) {
    let galley = painter.layout_no_wrap(String::from(glyph), sf_symbol_font(size), Color32::WHITE);
    let vc = if galley.mesh_bounds.is_finite() {
        galley.mesh_bounds.center().to_vec2()
    } else {
        galley.rect.center().to_vec2()
    };
    if angle == 0.0 {
        painter.galley_with_override_text_color(center - vc, galley, color);
        return;
    }
    let (sin_a, cos_a) = angle.sin_cos();
    let rotated = vec2(vc.x * cos_a - vc.y * sin_a, vc.x * sin_a + vc.y * cos_a);
    let pos = center - rotated;

    let shape = egui::epaint::TextShape::new(pos, galley, Color32::WHITE)
        .with_override_text_color(color)
        .with_angle(angle);
    painter.add(egui::Shape::Text(shape));
}

// Official Apple iOS Dark Mode semantic tints mapped 1:1 to categories.
pub const fn category_color(cat: Category) -> Color32 {
    match cat {
        Category::Apps => Color32::from_rgb(0x0A, 0x84, 0xFF),          // systemBlue
        Category::Developer => Color32::from_rgb(0x30, 0xD1, 0x58),     // systemGreen
        Category::SocialBrowser => Color32::from_rgb(0x64, 0xD2, 0xFF), // systemCyan
        Category::Media => Color32::from_rgb(0xFF, 0x37, 0x5F),         // systemPink
        Category::Documents => Color32::from_rgb(0xBF, 0x5A, 0xF2),     // systemPurple
        Category::Installers => Color32::from_rgb(0xFF, 0xD6, 0x0A),    // systemYellow
        Category::SystemData => Color32::from_rgb(0xFF, 0x45, 0x3A),    // systemRed
        Category::Caches => Color32::from_rgb(0xFF, 0x9F, 0x0A),        // systemOrange
        Category::Trash => Color32::from_rgb(0x8E, 0x8E, 0x93),         // systemGray
    }
}

pub fn draw_category_icon(painter: &Painter, rect: Rect, cat: Category, alpha: f32) {
    draw_category_icon_tinted(painter, rect, cat, category_color(cat).gamma_multiply(alpha));
}

pub fn draw_category_icon_tinted(painter: &Painter, rect: Rect, cat: Category, color: Color32) {
    let size = rect.height().min(rect.width()) * 0.92;
    draw_sf_symbol(painter, rect.center(), category_symbol(cat), size, color, 0.0);
}

pub fn draw_rescan_icon(painter: &Painter, center: Pos2, size: f32, color: Color32, angle: f32) {
    draw_sf_symbol(painter, center, SF_RESCAN, size, color, angle);
}

pub fn draw_spinner(painter: &Painter, center: Pos2, size: f32, angle: f32, color: Color32) {
    draw_sf_symbol(painter, center, SF_SPINNER, size, color, angle);
}

pub fn draw_check_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    draw_sf_symbol(painter, center, SF_CHECK, size, color, 0.0);
}

pub fn draw_close_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    draw_sf_symbol(painter, center, SF_CLOSE, size, color, 0.0);
}

pub fn draw_open_arrow_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    draw_sf_symbol(painter, center, SF_OPEN_ARROW, size, color, 0.0);
}

pub fn draw_hammer_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    draw_sf_symbol(painter, center, SF_HAMMER, size, color, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn category_symbols_are_distinct_apple_pua_glyphs() {
        let mut seen = HashSet::new();
        for cat in Category::ALL {
            let sym = category_symbol(cat);
            assert!(
                sym >= '\u{100000}',
                "Expected Apple SF Symbols PUA glyph for {:?}, got U+{:X}",
                cat,
                sym as u32
            );
            assert!(
                seen.insert(sym),
                "Duplicate SF Symbol U+{:X} for {:?}",
                sym as u32,
                cat
            );
        }
        assert_eq!(seen.len(), 9);
    }

    #[test]
    fn ui_control_symbols_are_apple_pua_glyphs() {
        for sym in [SF_RESCAN, SF_SPINNER, SF_CHECK, SF_CLOSE, SF_OPEN_ARROW, SF_HAMMER] {
            assert!(
                sym >= '\u{100000}',
                "Expected Apple SF Symbols PUA glyph, got U+{:X}",
                sym as u32
            );
        }
    }
}
