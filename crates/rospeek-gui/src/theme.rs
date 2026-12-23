//! Colors and styles based on the application icon.

use egui::{Button, Color32, Context, CornerRadius, Frame, Margin, RichText, Stroke, Theme, Ui};

const VIOLET: Color32 = Color32::from_rgb(0x6a, 0x4c, 0xe2);

/// Applies the light and dark themes.
pub fn apply(ctx: &Context) {
    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(8.0, 4.0);

            let visuals = &mut style.visuals;
            let radius = CornerRadius::same(6);
            for widget in [
                &mut visuals.widgets.noninteractive,
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
                &mut visuals.widgets.open,
            ] {
                widget.corner_radius = radius;
            }

            match theme {
                Theme::Light => {
                    visuals.panel_fill = Color32::from_rgb(0xfa, 0xf9, 0xfe);
                    visuals.window_fill = Color32::WHITE;
                    visuals.extreme_bg_color = Color32::WHITE;
                    visuals.faint_bg_color = Color32::from_rgb(0xf1, 0xee, 0xfb);
                    visuals.selection.bg_fill = Color32::from_rgb(0xdc, 0xd4, 0xfa);
                    visuals.selection.stroke.color = Color32::from_rgb(0x35, 0x20, 0x8f);
                    visuals.hyperlink_color = VIOLET;
                    visuals.widgets.noninteractive.fg_stroke.color =
                        Color32::from_rgb(0x2d, 0x29, 0x3b);
                    visuals.widgets.noninteractive.bg_stroke.color =
                        Color32::from_rgb(0xdb, 0xd6, 0xea);
                    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0xe8, 0xe3, 0xf8);
                    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xdc, 0xd4, 0xfa);
                }
                Theme::Dark => {
                    visuals.panel_fill = Color32::from_rgb(0x18, 0x16, 0x20);
                    visuals.window_fill = Color32::from_rgb(0x20, 0x1d, 0x2b);
                    visuals.extreme_bg_color = Color32::from_rgb(0x10, 0x0e, 0x16);
                    visuals.faint_bg_color = Color32::from_rgb(0x22, 0x1f, 0x2e);
                    visuals.selection.bg_fill = Color32::from_rgb(0x46, 0x37, 0x8f);
                    visuals.selection.stroke.color = Color32::WHITE;
                    visuals.hyperlink_color = Color32::from_rgb(0x98, 0x87, 0xef);
                    visuals.widgets.noninteractive.fg_stroke.color =
                        Color32::from_rgb(0xd6, 0xd3, 0xe0);
                    visuals.widgets.noninteractive.bg_stroke.color =
                        Color32::from_rgb(0x37, 0x32, 0x4a);
                    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x32, 0x2d, 0x45);
                    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x42, 0x3a, 0x60);
                }
            }
        });
    }
}

/// Returns the frame to group related items.
pub fn card(ui: &Ui) -> Frame {
    let visuals = ui.visuals();
    Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(Stroke::new(
            1.0_f32,
            visuals.widgets.noninteractive.bg_stroke.color,
        ))
        .corner_radius(8)
        .inner_margin(Margin::same(10))
}

/// Returns the accent color for marks, which is visible on the background of both themes.
pub fn accent_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(0x98, 0x87, 0xef)
    } else {
        VIOLET
    }
}

/// Number of distinguishable colors for series.
pub const MAX_SERIES: usize = 8;

/// Returns the color of a series. The order keeps neighbors distinguishable with color blindness.
pub fn series_color(ui: &Ui, slot: usize) -> Color32 {
    const LIGHT: [u32; MAX_SERIES] = [
        0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647,
    ];
    const DARK: [u32; MAX_SERIES] = [
        0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263,
    ];
    let colors = if ui.visuals().dark_mode { DARK } else { LIGHT };
    let [_, r, g, b] = colors[slot % MAX_SERIES].to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// Returns the color of a JSON value according to its type.
pub fn value_color(ui: &Ui, value: &serde_json::Value) -> Color32 {
    use serde_json::Value;

    let dark = ui.visuals().dark_mode;
    match (value, dark) {
        (Value::Number(_), false) => Color32::from_rgb(0x1b, 0x64, 0xbe),
        (Value::Number(_), true) => Color32::from_rgb(0x84, 0xb9, 0xf3),
        (Value::String(_), false) => Color32::from_rgb(0x00, 0x70, 0x58),
        (Value::String(_), true) => Color32::from_rgb(0x7d, 0xd8, 0xd4),
        (Value::Bool(_), false) => Color32::from_rgb(0xb0, 0x45, 0x10),
        (Value::Bool(_), true) => Color32::from_rgb(0xf5, 0xa0, 0x70),
        _ => ui.visuals().weak_text_color(),
    }
}

/// Returns the button for the main action.
pub fn primary_button(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(VIOLET)
}

/// Formats a number with thousands separators.
pub fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_count;

    #[test]
    fn test_format_count() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234567), "1,234,567");
    }
}
