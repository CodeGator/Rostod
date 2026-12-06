//! About Rostod, opened from the footer: the Application, License and Open
//! Source tabs, laid out like Dunbrec's About window. The components on the
//! Open Source tab are made by build.rs from the workspace's Cargo.lock, so the
//! list never needs updating by hand.

use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Layout, Margin, RichText, Rounding, Sense,
    Stroke, Vec2,
};

use rostod_windows::theme::Theme;

const TABS: [&str; 4] = ["APPLICATION", "CONTRIBUTORS", "LICENSE", "OPEN SOURCE"];

/// The project on GitHub: where the link leads, and what it says.
const SOURCE: (&str, &str) = (
    "https://github.com/CodeGator/Rostod",
    "github.com/CodeGator/Rostod",
);

/// Rostod's own license (the MIT License).
const MIT: &str = include_str!("../../../LICENSE");
/// Who made Rostod: the list the Contributors tab shows.
const CONTRIBUTORS: &str = include_str!("../../../CONTRIBUTORS.md");
/// CodeGator's portrait, drawn on the Application tab.
const PORTRAIT: &[u8] = include_bytes!("../../../assets/codegator-portrait.png");
/// How large the portrait is drawn, and how many pixels are kept for it.
const PORTRAIT_SIZE: f32 = 128.0;
const PORTRAIT_TEX: f32 = 256.0;

// The generated `Component` struct, `TEXTS` and `COMPONENTS`.
include!(concat!(env!("OUT_DIR"), "/components.rs"));

/// The portrait, decoded the first time the Application tab is drawn.
#[derive(Default)]
enum Portrait {
    #[default]
    Pending,
    Ready(egui::TextureHandle),
    /// The image could not be read; the tab shows without it.
    Missing,
}

#[derive(Default)]
pub(crate) struct AboutState {
    /// The open tab, and the component the Open Source tab shows.
    tab: usize,
    sel: usize,
    filter: String,
    portrait: Portrait,
}

/// Draw the About window; false once it has been closed.
pub(crate) fn about_window(ctx: &egui::Context, theme: &Theme, state: &mut AboutState) -> bool {
    let mut open = true;
    let screen = ctx.screen_rect();
    egui::Window::new("About Rostod")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(screen.center())
        .fixed_size(Vec2::new(540.0, 500.0))
        .constrain(true)
        .show(ctx, |ui| {
            tabs(ui, theme, state);
            ui.add_space(4.0);
            let height = ui.available_height();
            match state.tab {
                0 => application_tab(ui, theme, height, state),
                1 => contributors_tab(ui, theme, height),
                2 => license_tab(ui, theme, height),
                _ => open_source_tab(ui, theme, state, height),
            }
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        open = false;
    }
    open
}

/// The tab strip: plain words across the window, the chosen one bright and
/// underlined in the accent colour.
fn tabs(ui: &mut egui::Ui, theme: &Theme, state: &mut AboutState) {
    let strong = FontFamily::Name("strong".into());
    ui.horizontal(|ui| {
        let gaps = ui.spacing().item_spacing.x * (TABS.len() - 1) as f32;
        let width = (ui.available_width() - gaps) / TABS.len() as f32;
        for (index, name) in TABS.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
            let active = state.tab == index;
            let family = if active {
                strong.clone()
            } else {
                FontFamily::Proportional
            };
            let colour = if active || response.hovered() {
                theme.text
            } else {
                theme.dim
            };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                *name,
                FontId::new(13.0, family),
                colour,
            );
            if active {
                ui.painter().hline(
                    egui::Rangef::new(rect.left() + 10.0, rect.right() - 10.0),
                    rect.bottom() - 2.0,
                    Stroke::new(1.5_f32, theme.accent),
                );
            }
            if response.clicked() {
                state.tab = index;
            }
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
    });
}

/// The Application tab: portrait, name, version, where the source lives, and
/// what the app is.
fn application_tab(ui: &mut egui::Ui, theme: &Theme, height: f32, state: &mut AboutState) {
    let strong = FontFamily::Name("strong".into());
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        Layout::top_down(Align::Center),
        |ui| {
            ui.add_space(18.0);
            if let Some(portrait) = portrait(ui.ctx(), state) {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(PORTRAIT_SIZE), Sense::hover());
                ui.painter().image(
                    portrait,
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new("Rostod")
                    .font(FontId::new(40.0, strong))
                    .color(theme.accent_fg()),
            );
            ui.label(
                RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(theme.dim),
            );
            ui.hyperlink_to(
                RichText::new(format!("{} \u{2197}", SOURCE.1)).color(theme.accent_fg()),
                SOURCE.0,
            );
            ui.add_space(18.0);
            ui.label(
                RichText::new("A keyboard-first Start menu replacement for Windows 11.")
                    .color(theme.text),
            );
            let rest = ui.available_height() - 30.0;
            if rest > 0.0 {
                ui.add_space(rest);
            }
            ui.label(
                RichText::new("\u{00A9} 2026 by CodeGator. Free software under the MIT License.")
                    .size(11.5)
                    .color(theme.dim),
            );
            ui.add_space(8.0);
        },
    );
}

/// The portrait as a texture: decoded on the first draw, then kept.
fn portrait(ctx: &egui::Context, state: &mut AboutState) -> Option<egui::TextureId> {
    if let Portrait::Pending = state.portrait {
        state.portrait = match portrait_pixels() {
            Some(pixels) => Portrait::Ready(ctx.load_texture(
                "codegator-portrait",
                pixels,
                egui::TextureOptions::LINEAR,
            )),
            None => Portrait::Missing,
        };
    }
    match &state.portrait {
        Portrait::Ready(texture) => Some(texture.id()),
        _ => None,
    }
}

/// The embedded PNG as pixels, reduced by a whole factor so it stays sharp at
/// the size it is drawn, and rounded at the corners so it sits on the panel
/// like a tile rather than a white square.
fn portrait_pixels() -> Option<egui::ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(PORTRAIT));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    let (width, height) = (frame.width as usize, frame.height as usize);
    let bytes = &buffer[..frame.line_size * height];
    let color = frame.color_type;

    let factor = ((width as f32 / PORTRAIT_TEX).round() as usize).max(1);
    let (out_width, out_height) = (width / factor, height / factor);
    let mut pixels = vec![Color32::TRANSPARENT; out_width * out_height];
    let radius = out_width.min(out_height) as f32 / 8.0;
    for y in 0..out_height {
        for x in 0..out_width {
            // Average each block of source pixels, so the reduction is smooth.
            let mut sum = [0u32; 4];
            for dy in 0..factor {
                for dx in 0..factor {
                    let at = (y * factor + dy) * width + x * factor + dx;
                    let rgba = sample(bytes, color, at);
                    for (total, channel) in sum.iter_mut().zip(rgba) {
                        *total += u32::from(channel);
                    }
                }
            }
            let count = (factor * factor) as u32;
            let [r, g, b, a] = sum.map(|total| (total / count) as u8);
            let cover = corner_coverage(x, y, out_width, out_height, radius);
            pixels[y * out_width + x] =
                Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * cover) as u8);
        }
    }
    Some(egui::ColorImage {
        size: [out_width, out_height],
        pixels,
    })
}

/// One source pixel as RGBA, whatever the PNG stores.
fn sample(bytes: &[u8], color: png::ColorType, at: usize) -> [u8; 4] {
    match color {
        png::ColorType::Grayscale => {
            let grey = bytes[at];
            [grey, grey, grey, 255]
        }
        png::ColorType::GrayscaleAlpha => {
            let grey = bytes[at * 2];
            [grey, grey, grey, bytes[at * 2 + 1]]
        }
        png::ColorType::Rgb => [bytes[at * 3], bytes[at * 3 + 1], bytes[at * 3 + 2], 255],
        png::ColorType::Rgba => [
            bytes[at * 4],
            bytes[at * 4 + 1],
            bytes[at * 4 + 2],
            bytes[at * 4 + 3],
        ],
        // `EXPAND` has already turned a palette into colour.
        png::ColorType::Indexed => [0, 0, 0, 0],
    }
}

/// How much of a pixel is inside a rounded rectangle: 1 well inside, 0 at the
/// cut corners, and in between along the edge so it reads as smooth.
fn corner_coverage(x: usize, y: usize, width: usize, height: usize, radius: f32) -> f32 {
    let (half_width, half_height) = (width as f32 / 2.0, height as f32 / 2.0);
    let qx = (x as f32 + 0.5 - half_width).abs() - (half_width - radius);
    let qy = (y as f32 + 0.5 - half_height).abs() - (half_height - radius);
    let distance =
        (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Someone credited: the name, a link for it or for a handle beside it, and
/// what they did.
#[derive(Debug, PartialEq)]
struct Credit<'a> {
    name: &'a str,
    /// Where the name leads.
    url: Option<&'a str>,
    /// A handle shown beside the name, and where it leads.
    handle: Option<(&'a str, &'a str)>,
    role: &'a str,
}

/// "[text](url)" as its text and address.
fn link(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix('[')?.strip_suffix(')')?.split_once("](")
}

/// One line of the list, as "- **Name** ([@handle](url)): role" (the name may
/// be a link, the handle may be left out). None for a line that isn't in that
/// form.
fn credit(line: &str) -> Option<Credit<'_>> {
    let (name, rest) = line.strip_prefix("- **")?.split_once("**")?;
    let (name, url) = match link(name) {
        Some((name, url)) => (name, Some(url)),
        None => (name, None),
    };
    let (handle, role) = match rest.strip_prefix(" (") {
        Some(rest) => {
            let (handle, role) = rest.split_once("): ")?;
            (Some(link(handle)?), role)
        }
        None => (None, rest.strip_prefix(": ")?),
    };
    Some(Credit {
        name,
        url,
        handle,
        role: role.trim(),
    })
}

/// The groups of the list, each with its heading and the people in it.
/// Comments are passed over.
fn credits(text: &str) -> Vec<(&str, Vec<Credit<'_>>)> {
    let mut groups: Vec<(&str, Vec<Credit>)> = vec![];
    let mut in_comment = false;
    for line in text.lines().map(str::trim_end) {
        in_comment |= line.starts_with("<!--");
        if in_comment {
            in_comment = !line.ends_with("-->");
        } else if let Some(heading) = line.strip_prefix("## ") {
            groups.push((heading, vec![]));
        } else if let (Some(who), Some(group)) = (credit(line), groups.last_mut()) {
            group.1.push(who);
        }
    }
    groups
}

impl<'a> Credit<'a> {
    /// What the grab bag shows: the handle where there is one, or else the
    /// name.
    fn shown(&self) -> &'a str {
        self.handle.map_or(self.name, |handle| handle.0)
    }

    /// What pointing at it says: who it is, when only the handle shows, and
    /// what they did.
    fn about(&self) -> String {
        match self.handle {
            Some(_) => format!("{}: {}", self.name, self.role),
            None => self.role.to_string(),
        }
    }
}

/// A group in the order it is shown: A to Z, whatever the case, handles
/// without their "@".
fn alphabetical(mut people: Vec<Credit<'_>>) -> Vec<Credit<'_>> {
    people.sort_by_key(|credit| credit.shown().trim_start_matches('@').to_lowercase());
    people
}

/// The Contributors tab: the people and AI models who helped, built into the
/// program from CONTRIBUTORS.md.
fn contributors_tab(ui: &mut egui::Ui, theme: &Theme, height: f32) {
    egui::ScrollArea::vertical()
        .id_salt("about_contributors")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Thank you to everyone who has helped to make Rostod. Point at a name to see \
                     what they did.",
                )
                .size(12.0)
                .color(theme.text),
            );
            for (heading, people) in credits(CONTRIBUTORS) {
                ui.add_space(14.0);
                let count = if heading == "People" {
                    format!("  ({})", people.len())
                } else {
                    String::new()
                };
                ui.label(
                    RichText::new(format!("{}{count}", heading.to_uppercase()))
                        .font(FontId::new(11.0, FontFamily::Name("strong".into())))
                        .color(theme.dim),
                );
                ui.add_space(4.0);
                grab_bag(ui, theme, alphabetical(people));
            }
        });
}

/// The names of one group, flowing across the window with dots between them,
/// so a long list stays short.
fn grab_bag(ui: &mut egui::Ui, theme: &Theme, people: Vec<Credit<'_>>) {
    ui.horizontal_wrapped(|ui| {
        // A name moves to the next line whole.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
        for (index, who) in people.iter().enumerate() {
            // A name and the dot after it stay together, so no line starts
            // with a dot.
            let wide = |text: &str| {
                ui.painter()
                    .layout_no_wrap(text.to_string(), FontId::proportional(12.5), theme.text)
                    .size()
                    .x
            };
            let needed = wide(who.shown()) + ui.spacing().item_spacing.x + wide("\u{00B7}");
            if index > 0 && ui.available_size_before_wrap().x < needed {
                ui.end_row();
            }
            let name = RichText::new(who.shown()).size(12.5);
            let shown = match who.handle.map(|handle| handle.1).or(who.url) {
                // A link keeps the accent colour, so it can be seen to be one.
                Some(url) => ui.hyperlink_to(name.color(theme.accent_fg()), url),
                None => ui.label(name.color(theme.text)),
            };
            shown.on_hover_text(who.about());
            if index + 1 < people.len() {
                ui.label(RichText::new("\u{00B7}").size(12.5).color(theme.dim));
            }
        }
    });
}

/// The License tab: Rostod's own license, in full.
fn license_tab(ui: &mut egui::Ui, theme: &Theme, height: f32) {
    egui::ScrollArea::vertical()
        .id_salt("about_license")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::none()
                .fill(theme.surface)
                .rounding(Rounding::same(4.0))
                .inner_margin(Margin::same(12.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(MIT).size(11.5).color(theme.text));
                });
        });
}

/// The Open Source tab: every component Rostod is built from, with its license.
fn open_source_tab(ui: &mut egui::Ui, theme: &Theme, state: &mut AboutState, height: f32) {
    ui.label(
        RichText::new("Rostod is built using these components:")
            .size(11.5)
            .color(theme.dim),
    );
    ui.add_space(2.0);
    ui.add(
        egui::TextEdit::singleline(&mut state.filter)
            .hint_text("Find a component")
            .desired_width(f32::INFINITY),
    );

    let needle = state.filter.trim().to_lowercase();
    let shown: Vec<usize> = (0..COMPONENTS.len())
        .filter(|&index| {
            let component = &COMPONENTS[index];
            needle.is_empty()
                || component.name.to_lowercase().contains(&needle)
                || component.license.to_lowercase().contains(&needle)
        })
        .collect();
    if !shown.contains(&state.sel) {
        if let Some(&first) = shown.first() {
            state.sel = first;
        }
    }

    let body = (height - 52.0).max(120.0);
    ui.horizontal_top(|ui| {
        // ---- the list.
        ui.vertical(|ui| {
            ui.set_width(180.0);
            egui::Frame::none()
                .fill(theme.surface)
                .rounding(Rounding::same(4.0))
                .inner_margin(Margin::same(4.0))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("about_components")
                        .max_height(body)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(170.0);
                            for &index in &shown {
                                let component = &COMPONENTS[index];
                                let label = format!("{}  {}", component.name, component.version);
                                if ui
                                    .selectable_label(
                                        state.sel == index,
                                        RichText::new(label).size(11.5),
                                    )
                                    .on_hover_text(component.name)
                                    .clicked()
                                {
                                    state.sel = index;
                                }
                            }
                            if shown.is_empty() {
                                ui.label(
                                    RichText::new("Nothing found.").size(11.5).color(theme.dim),
                                );
                            }
                        });
                });
        });
        ui.add_space(6.0);
        // ---- the chosen component.
        ui.vertical(|ui| {
            component_details(ui, theme, state, shown.is_empty());
        });
    });
}

fn component_details(ui: &mut egui::Ui, theme: &Theme, state: &AboutState, nothing_found: bool) {
    let Some(component) = COMPONENTS.get(state.sel).filter(|_| !nothing_found) else {
        return;
    };
    let strong = FontFamily::Name("strong".into());
    ui.label(
        RichText::new(format!("{}  {}", component.name, component.version))
            .font(FontId::new(16.0, strong))
            .color(theme.text),
    );
    if !component.link.is_empty() {
        ui.hyperlink_to(
            RichText::new(format!("{} \u{2197}", component.link))
                .size(11.0)
                .color(theme.accent_fg()),
            component.link,
        );
    }
    if !component.description.is_empty() {
        ui.label(
            RichText::new(component.description)
                .size(11.5)
                .color(theme.text),
        );
    }
    ui.label(
        RichText::new(format!(
            "License: {}",
            if component.license.is_empty() {
                "see below"
            } else {
                component.license
            }
        ))
        .size(11.0)
        .color(theme.dim),
    );
    ui.add_space(4.0);

    let text = TEXTS.get(component.text).copied().unwrap_or_default();
    egui::Frame::none()
        .fill(theme.surface)
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::same(8.0))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("about_text", state.sel))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(RichText::new(text).size(11.0).color(theme.text));
                });
        });
}

#[cfg(test)]
mod tests {
    use super::{credit, credits, Credit, COMPONENTS, CONTRIBUTORS, MIT, TEXTS};

    #[test]
    fn contributors_are_read_from_the_list() {
        let groups = credits(CONTRIBUTORS);
        let headings: Vec<&str> = groups.iter().map(|group| group.0).collect();
        assert_eq!(headings, ["People", "AI models"]);
        // No line of the list is silently left out (the forms in the comment
        // don't count).
        let after_comment = CONTRIBUTORS.split("-->").last().unwrap();
        let listed = after_comment
            .lines()
            .filter(|line| line.starts_with('-'))
            .count();
        let shown: usize = groups.iter().map(|group| group.1.len()).sum();
        assert_eq!(shown, listed, "a line isn't in a form the app reads");
        let first = Credit {
            name: "Martin Cook",
            url: None,
            handle: Some(("@martycook", "https://github.com/martycook")),
            role: "Creator and developer",
        };
        assert_eq!(groups[0].1[0], first);
        assert!(groups.iter().all(|group| !group.1.is_empty()));
    }

    #[test]
    fn the_grab_bag_shows_handles_in_alphabetical_order() {
        let lines = [
            "- **Zed**: a",
            "- **Bea** ([@amy](https://a.example)): b",
            "- **carl**: c",
        ];
        let people = super::alphabetical(lines.iter().map(|line| credit(line).unwrap()).collect());
        let shown: Vec<&str> = people.iter().map(Credit::shown).collect();
        assert_eq!(shown, ["@amy", "carl", "Zed"]);
        assert_eq!(people[0].about(), "Bea: b");
        assert_eq!(people[1].about(), "c");
    }

    #[test]
    fn a_contributor_line_takes_these_forms() {
        let who = |line| credit(line).map(|c| (c.name, c.url, c.handle, c.role));
        assert_eq!(
            who("- **Ann**: Testing"),
            Some(("Ann", None, None, "Testing"))
        );
        let address = Some("https://a.example");
        assert_eq!(
            who("- **[Ann](https://a.example)**: Testing"),
            Some(("Ann", address, None, "Testing"))
        );
        let handle = Some(("@ann", "https://a.example"));
        assert_eq!(
            who("- **Ann** ([@ann](https://a.example)): Bug reports: many"),
            Some(("Ann", None, handle, "Bug reports: many"))
        );
        for bad in [
            "- Ann: Testing",
            "- **Ann** Testing",
            "- **Ann** (@ann): Testing",
            "Ann",
        ] {
            assert_eq!(who(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_components_are_built_in_from_the_lock_file() {
        assert!(
            COMPONENTS.len() > 50,
            "only {} components: build.rs could not read the packages",
            COMPONENTS.len()
        );
        let egui = COMPONENTS
            .iter()
            .find(|component| component.name == "egui")
            .expect("egui is listed");
        assert!(egui.license.contains("MIT"));
        // Every component has some license text to show.
        for component in COMPONENTS {
            assert!(
                TEXTS
                    .get(component.text)
                    .map(|text| !text.trim().is_empty())
                    .unwrap_or(false),
                "{} has no license text",
                component.name
            );
        }
    }

    #[test]
    fn the_portrait_is_built_in_square_and_rounded() {
        let image = super::portrait_pixels().expect("the portrait decodes");
        let [width, height] = image.size;
        assert_eq!(width, height);
        assert!(
            width >= super::PORTRAIT_SIZE as usize,
            "{width} px is too few"
        );
        // The cut corners are see-through; the middle is solid.
        assert_eq!(image.pixels[0].a(), 0);
        assert_eq!(image.pixels[width - 1].a(), 0);
        assert_eq!(image.pixels[(height / 2) * width + width / 2].a(), 255);
    }

    #[test]
    fn rostands_own_license_is_the_mit_one() {
        assert!(MIT.contains("MIT License"));
        assert!(MIT.contains("CodeGator"));
    }
}
