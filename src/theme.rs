//! Windows theme integration: light/dark mode, accent color and native fonts.

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, Visuals,
};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
use winreg::RegKey;

const FALLBACK_ACCENT: Color32 = Color32::from_rgb(0x00, 0x78, 0xD4);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Theme {
    pub dark: bool,
    pub accent: Color32,
    /// Window body.
    pub panel: Color32,
    /// Hairline separators and outlines.
    pub border: Color32,
    /// Inset fields such as the search box.
    pub surface: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub dim: Color32,
    /// Floating menus.
    pub popup: Color32,
}

impl Theme {
    /// Read the current Windows app theme and accent color from the registry.
    pub fn load() -> Self {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);

        let light = hkcu
            .open_subkey_with_flags(
                r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                KEY_READ,
            )
            .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
            .map(|value| value != 0)
            .unwrap_or(false);

        Self::build(!light, read_accent(&hkcu).unwrap_or(FALLBACK_ACCENT))
    }

    /// Apply the user's choices over what Windows reports.
    pub fn with_overrides(&self, dark: Option<bool>, accent: Option<Color32>) -> Self {
        Self::build(dark.unwrap_or(self.dark), accent.unwrap_or(self.accent))
    }

    fn build(dark: bool, accent: Color32) -> Self {
        if dark {
            Self {
                dark,
                accent,
                panel: Color32::from_rgba_unmultiplied(0x20, 0x20, 0x20, 0xF7),
                border: Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 0x1A),
                surface: Color32::from_rgba_unmultiplied(0x2C, 0x2C, 0x2C, 0xFF),
                hover: Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 0x0F),
                text: Color32::from_rgb(0xF2, 0xF2, 0xF2),
                dim: Color32::from_rgb(0xA2, 0xA2, 0xA2),
                popup: Color32::from_rgba_unmultiplied(0x2A, 0x2A, 0x2A, 0xFF),
            }
        } else {
            Self {
                dark,
                accent,
                panel: Color32::from_rgba_unmultiplied(0xF3, 0xF3, 0xF3, 0xF7),
                border: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x1F),
                surface: Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 0xFF),
                hover: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x0D),
                text: Color32::from_rgb(0x1B, 0x1B, 0x1B),
                dim: Color32::from_rgb(0x5D, 0x5D, 0x5D),
                popup: Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFA, 0xFF),
            }
        }
    }

    pub fn accent_alpha(&self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(
            self.accent.r(),
            self.accent.g(),
            self.accent.b(),
            alpha,
        )
    }

    /// Accent adjusted for legibility on a light surface (e.g. yellow accents).
    pub fn accent_fg(&self) -> Color32 {
        let (r, g, b) = (
            self.accent.r() as f32,
            self.accent.g() as f32,
            self.accent.b() as f32,
        );
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        if luma > 160.0 {
            let mix = 0.55;
            Color32::from_rgb((r * mix) as u8, (g * mix) as u8, (b * mix) as u8)
        } else {
            self.accent
        }
    }

    pub fn selection_fill(&self) -> Color32 {
        self.accent_alpha(if self.dark { 52 } else { 34 })
    }

    pub fn selection_stroke(&self) -> Stroke {
        Stroke::new(1.0_f32, self.accent_alpha(if self.dark { 210 } else { 170 }))
    }

    /// Push the theme into egui's widget styling.
    pub fn apply(&self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        let mut visuals = if self.dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };

        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = self.popup;
        visuals.extreme_bg_color = self.surface;
        visuals.faint_bg_color = self.hover;
        visuals.override_text_color = Some(self.text);

        visuals.window_stroke = Stroke::new(1.0_f32, self.border);
        visuals.window_rounding = Rounding::same(8.0);
        visuals.menu_rounding = Rounding::same(8.0);

        visuals.selection.bg_fill = self.selection_fill();
        visuals.selection.stroke = Stroke::new(1.0_f32, self.accent);
        visuals.text_cursor.stroke = Stroke::new(1.6_f32, self.text);

        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text);
        visuals.widgets.noninteractive.rounding = Rounding::same(6.0);

        visuals.widgets.inactive.bg_fill = self.hover;
        visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        visuals.widgets.inactive.rounding = Rounding::same(6.0);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, self.text);

        visuals.widgets.hovered.bg_fill = self.hover;
        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        visuals.widgets.hovered.rounding = Rounding::same(6.0);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, self.text);

        visuals.widgets.active.bg_fill = self.accent_alpha(70);
        visuals.widgets.active.bg_stroke = Stroke::NONE;
        visuals.widgets.active.rounding = Rounding::same(6.0);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, self.text);

        visuals.widgets.open.bg_fill = self.hover;
        visuals.widgets.open.rounding = Rounding::same(6.0);

        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.interact_size = egui::vec2(0.0, 20.0);
        // egui's 14 px defaults read oversized next to the painted text, so
        // widgets share the app's own type scale.
        style.text_styles = [
            (
                egui::TextStyle::Heading,
                FontId::new(15.0, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Body,
                FontId::new(12.5, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Button,
                FontId::new(12.5, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Monospace,
                FontId::new(12.0, FontFamily::Monospace),
            ),
        ]
        .into();
        ctx.set_style(style);
    }

    /// Load Segoe UI (and its semibold cut) so the UI reads like a Windows app.
    pub fn install_fonts(ctx: &egui::Context) {
        let mut fonts: FontDefinitions = egui::FontDefinitions::default();

        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe".to_owned(), FontData::from_owned(bytes));
            if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
                family.insert(0, "segoe".to_owned());
            }
        }

        let mut strong: Vec<String> = Vec::new();
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf") {
            fonts
                .font_data
                .insert("segoe-semibold".to_owned(), FontData::from_owned(bytes));
            strong.push("segoe-semibold".to_owned());
        }
        if let Some(family) = fonts.families.get(&FontFamily::Proportional) {
            strong.extend(family.iter().cloned());
        }
        fonts
            .families
            .insert(FontFamily::Name("strong".into()), strong);

        ctx.set_fonts(fonts);
    }
}

fn read_accent(hkcu: &RegKey) -> Option<Color32> {
    // DWM stores the live accent (including "automatic" from the wallpaper)
    // as 0xAARRGGBB.
    if let Ok(key) = hkcu.open_subkey_with_flags(r"Software\Microsoft\Windows\DWM", KEY_READ) {
        if let Ok(value) = key.get_value::<u32, _>("ColorizationColor") {
            let color = Color32::from_rgb(
                ((value >> 16) & 0xFF) as u8,
                ((value >> 8) & 0xFF) as u8,
                (value & 0xFF) as u8,
            );
            if is_usable(color) {
                return Some(color);
            }
        }
    }

    // Fallback: the accent picked in Settings, stored as 0xAABBGGRR.
    if let Ok(key) = hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent",
        KEY_READ,
    ) {
        if let Ok(value) = key.get_value::<u32, _>("AccentColorMenu") {
            let color = Color32::from_rgb(
                (value & 0xFF) as u8,
                ((value >> 8) & 0xFF) as u8,
                ((value >> 16) & 0xFF) as u8,
            );
            if is_usable(color) {
                return Some(color);
            }
        }
    }

    None
}

fn is_usable(color: Color32) -> bool {
    color.r() as u32 + color.g() as u32 + color.b() as u32 > 24
}
