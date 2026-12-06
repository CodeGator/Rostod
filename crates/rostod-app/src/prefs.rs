//! The Preferences panel: its category pages and the controls they use.

use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Layout, RichText, Rounding, Sense, Stroke,
    Vec2,
};

use rostod_core::settings::ThemeMode;
use rostod_windows::hotkey::{hotkey_text, pretty_hotkey};
use rostod_windows::theme::Theme;

const ACCENTS: [(&str, u8, u8, u8); 8] = [
    ("0078D4", 0x00, 0x78, 0xD4),
    ("00B7C3", 0x00, 0xB7, 0xC3),
    ("107C10", 0x10, 0x7C, 0x10),
    ("FFB900", 0xFF, 0xB9, 0x00),
    ("E3008C", 0xE3, 0x00, 0x8C),
    ("8764B8", 0x87, 0x64, 0xB8),
    ("E81123", 0xE8, 0x11, 0x23),
    ("767676", 0x76, 0x76, 0x76),
];

/// Pages of the Preferences window, one pane each.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum PrefPage {
    #[default]
    General,
    Themes,
    Keys,
    Startup,
}

impl PrefPage {
    pub(crate) const ALL: [PrefPage; 4] = [
        PrefPage::General,
        PrefPage::Themes,
        PrefPage::Keys,
        PrefPage::Startup,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            PrefPage::General => "General",
            PrefPage::Themes => "Themes",
            PrefPage::Keys => "Key bindings",
            PrefPage::Startup => "Startup",
        }
    }
}
/// The Themes page: light/dark override plus accent swatches.
pub(crate) fn themes_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    mode: &mut ThemeMode,
    accent: &mut Option<String>,
) {
    pref_section(ui, theme, strong, "Theme", true);
    pref_row(ui, theme, "Mode", |ui| {
        egui::ComboBox::from_id_salt("rostod_theme_mode")
            .selected_text(RichText::new(mode.label()).size(12.0))
            .width(124.0)
            .show_ui(ui, |ui| {
                for option in ThemeMode::ALL {
                    ui.selectable_value(mode, option, option.label());
                }
            });
    });

    ui.add_space(10.0);
    pref_row(ui, theme, "Accent colour", |ui| {
        let automatic = accent.is_none();
        let chip = ui.add(
            egui::Button::new(RichText::new("Windows").size(11.0).color(theme.text))
                .fill(if automatic {
                    theme.selection_fill()
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if automatic {
                        theme.accent
                    } else {
                        theme.border
                    },
                ))
                .rounding(Rounding::same(10.0))
                .min_size(Vec2::new(0.0, 20.0)),
        );
        if chip.clicked() {
            *accent = None;
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (hex, red, green, blue) in ACCENTS {
            let colour = Color32::from_rgb(red, green, blue);
            if accent_swatch(ui, theme, colour, accent.as_deref() == Some(hex)).clicked() {
                *accent = Some(hex.to_string());
            }
        }
    });

    ui.add_space(6.0);
    ui.label(
        RichText::new("Windows follows your system accent colour.")
            .size(10.5)
            .color(theme.dim),
    );
}

/// The Startup page: whether Rostod comes back with Windows.
pub(crate) fn startup_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    on: &mut bool,
    note: Option<&str>,
) {
    pref_section(ui, theme, strong, "Windows", true);
    pref_row(ui, theme, "Launch at sign-in", |ui| {
        ui.checkbox(on, RichText::new(""));
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(if *on {
            "Rostod waits in the tray; press the shortcut to open it."
        } else {
            "Rostod opens only when you start it yourself."
        })
        .size(10.5)
        .color(theme.dim),
    );
    if let Some(note) = note {
        ui.add_space(4.0);
        ui.label(RichText::new(note).size(10.5).color(theme.dim));
    }
}

/// The Key bindings page: the summon shortcut and what the keys do.
pub(crate) fn keys_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    hotkey: &mut String,
    registered: bool,
    recording: &mut bool,
    note: &mut Option<String>,
) {
    pref_section(ui, theme, strong, "Global shortcut", true);
    pref_row(ui, theme, "Show Rostod", |ui| {
        let label = if *recording {
            "Press keys…".to_string()
        } else {
            pretty_hotkey(hotkey.as_str())
        };
        let field = ui.add(
            egui::Button::new(RichText::new(label).size(12.0).color(if *recording {
                theme.accent
            } else {
                theme.text
            }))
            .fill(if *recording {
                theme.selection_fill()
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::new(
                1.0_f32,
                if *recording {
                    theme.accent
                } else {
                    theme.border
                },
            ))
            .rounding(Rounding::same(6.0))
            .min_size(Vec2::new(150.0, 22.0)),
        );
        if field.clicked() {
            *recording = !*recording;
            *note = None;
        }

        if *recording {
            // Read the raw events: nothing in the panel should own this press.
            let pressed = ui.input(|i| {
                i.events.iter().find_map(|event| match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, modifiers)) = pressed {
                if key == egui::Key::Escape {
                    *recording = false;
                } else if let Some(text) = hotkey_text(&modifiers, key) {
                    *hotkey = text;
                    *recording = false;
                    *note = None;
                } else {
                    *note = Some(
                        "Hold Ctrl or Alt, then a letter, number, F-key, Space, Enter or Tab."
                            .to_string(),
                    );
                }
            }
        }
    });
    ui.add_space(4.0);
    let message = match (note.as_ref(), *recording, registered) {
        (Some(text), _, _) => text.clone(),
        (None, true, _) => "Press the keys now; Esc cancels.".to_string(),
        (None, false, true) => "Click the shortcut, then press the keys you want.".to_string(),
        (None, false, false) => "That shortcut is already taken by another app.".to_string(),
    };
    ui.label(RichText::new(message).size(10.5).color(theme.dim));

    pref_section(ui, theme, strong, "In the panel", false);
    for (keys, action) in [
        ("Enter", "Open the selected item"),
        ("Esc", "Close the panel"),
        ("↑ ↓", "Move through the list"),
        ("← →", "Previous or next page"),
        ("Ctrl + P", "Pin or unpin the selection"),
    ] {
        pref_row(ui, theme, action, |ui| {
            ui.label(RichText::new(keys).size(12.0).color(theme.dim));
        });
    }
}

/// A round colour chip; the current accent gets a ring.
pub(crate) fn accent_swatch(
    ui: &mut egui::Ui,
    theme: &Theme,
    colour: Color32,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let centre = rect.center();
    ui.painter().circle_filled(centre, 8.0, colour);
    if selected {
        ui.painter()
            .circle_stroke(centre, 10.0, Stroke::new(2.0_f32, theme.text));
    } else if response.hovered() {
        ui.painter()
            .circle_stroke(centre, 10.0, Stroke::new(1.0_f32, theme.dim));
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// A small painted X; Segoe UI has no glyph egui can rely on for one.
pub(crate) fn close_button(ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(4.0), theme.hover);
    }

    let center = rect.center();
    let d = 4.0;
    let stroke = Stroke::new(
        1.2_f32,
        if response.hovered() {
            theme.text
        } else {
            theme.dim
        },
    );
    ui.painter().line_segment(
        [
            egui::pos2(center.x - d, center.y - d),
            egui::pos2(center.x + d, center.y + d),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            egui::pos2(center.x + d, center.y - d),
            egui::pos2(center.x - d, center.y + d),
        ],
        stroke,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// One entry in the Preferences category list.
pub(crate) fn nav_item(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(98.0, 24.0), Sense::click());
    let rounding = Rounding::same(6.0);

    if active {
        ui.painter()
            .rect_filled(rect, rounding, theme.selection_fill());
    } else if response.hovered() {
        ui.painter().rect_filled(rect, rounding, theme.hover);
    }

    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        if active { theme.text } else { theme.dim },
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// A titled group in the Preferences panel, with a hairline above it.
pub(crate) fn pref_section(
    ui: &mut egui::Ui,
    theme: &Theme,
    strong: &FontFamily,
    title: &str,
    first: bool,
) {
    if !first {
        ui.add_space(12.0);
        let rect = ui.max_rect();
        ui.painter().hline(
            egui::Rangef::new(rect.left(), rect.right()),
            ui.cursor().top(),
            Stroke::new(1.0_f32, theme.border),
        );
        ui.add_space(10.0);
    }
    ui.label(
        RichText::new(title)
            .font(FontId::new(11.0, strong.clone()))
            .color(theme.dim),
    );
    ui.add_space(6.0);
}

/// A settings row: label on the left, control right-aligned.
pub(crate) fn pref_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(theme.text));
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

/// A small gear, drawn rather than relying on a glyph being present.
pub(crate) fn gear_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    open: bool,
    size: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size + 6.0), Sense::click());
    let center = rect.center();
    let color = if open || response.hovered() {
        theme.accent_fg()
    } else {
        theme.dim
    };
    let stroke = Stroke::new(1.3_f32, color);
    let painter = ui.painter();
    let radius = size * 0.28;
    let tooth = size * 0.10;

    for index in 0..8 {
        let angle = std::f32::consts::TAU * index as f32 / 8.0;
        let (sin, cos) = angle.sin_cos();
        painter.line_segment(
            [
                egui::pos2(center.x + cos * radius, center.y + sin * radius),
                egui::pos2(
                    center.x + cos * (radius + tooth),
                    center.y + sin * (radius + tooth),
                ),
            ],
            stroke,
        );
    }
    painter.circle_stroke(center, radius, stroke);
    painter.circle_filled(center, radius * 0.42, theme.panel);
    painter.circle_stroke(center, radius * 0.42, stroke);

    response
}
