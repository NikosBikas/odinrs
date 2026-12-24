//! Colours, type and the few custom widgets.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Rect, Response,
    RichText, Sense, Stroke, TextStyle, Ui, Vec2, WidgetInfo, pos2, vec2,
};

pub const BLUE: Color32 = Color32::from_rgb(0x1d, 0x5b, 0xd8);
pub const BLUE_DEEP: Color32 = Color32::from_rgb(0x14, 0x3c, 0x91);
pub const GREEN: Color32 = Color32::from_rgb(0x12, 0x74, 0x3c);
pub const RED: Color32 = Color32::from_rgb(0xb4, 0x2c, 0x23);
pub const AMBER: Color32 = Color32::from_rgb(0x85, 0x56, 0x00);
pub const SLATE: Color32 = Color32::from_rgb(0x3d, 0x49, 0x5e);

/// The colour of everything that can be pressed. Green, red and amber are not on
/// offer: they mean PASS, FAIL and risk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Blue,
    Cyan,
    Violet,
    Pink,
    Graphite,
}

impl Accent {
    pub const ALL: [Self; 5] = [
        Self::Blue,
        Self::Cyan,
        Self::Violet,
        Self::Pink,
        Self::Graphite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Cyan => "Cyan",
            Self::Violet => "Violet",
            Self::Pink => "Pink",
            Self::Graphite => "Graphite",
        }
    }

    /// Behind white text, in both themes.
    pub fn fill(self) -> Color32 {
        match self {
            Self::Blue => BLUE,
            Self::Cyan => Color32::from_rgb(0x0b, 0x6a, 0x86),
            Self::Violet => Color32::from_rgb(0x6b, 0x40, 0xcf),
            Self::Pink => Color32::from_rgb(0xa8, 0x2f, 0x78),
            Self::Graphite => Color32::from_rgb(0x4b, 0x52, 0x60),
        }
    }

    /// As text on the dark ground.
    fn light(self) -> Color32 {
        match self {
            Self::Blue => Color32::from_rgb(0x8d, 0xb4, 0xff),
            Self::Cyan => Color32::from_rgb(0x6c, 0xcb, 0xe4),
            Self::Violet => Color32::from_rgb(0xbd, 0xa6, 0xff),
            Self::Pink => Color32::from_rgb(0xf2, 0x9b, 0xcf),
            Self::Graphite => Color32::from_rgb(0xc6, 0xcb, 0xd5),
        }
    }
}

fn accent_id() -> egui::Id {
    egui::Id::unique("accent")
}

pub fn accent(ctx: &egui::Context) -> Accent {
    ctx.data(|d| d.get_temp(accent_id())).unwrap_or_default()
}

pub fn set_accent(ctx: &egui::Context, accent: Accent) {
    ctx.data_mut(|d| d.insert_temp(accent_id(), accent));
    apply_colors(ctx, accent);
}

pub struct Palette {
    pub ground: Color32,
    pub side: Color32,
    pub field: Color32,
    pub line: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub good: Color32,
    pub bad: Color32,
    pub warn: Color32,
    pub warn_ground: Color32,
    pub accent: Color32,
    /// The accent behind white text.
    pub fill: Color32,
    /// Outline of tick boxes and text fields.
    pub edge: Color32,
}

pub fn palette(dark: bool, accent: Accent) -> Palette {
    let c = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    if dark {
        Palette {
            ground: c(0x17181b),
            side: c(0x1f2125),
            field: c(0x232529),
            line: c(0x303338),
            text: c(0xececee),
            weak: c(0x9ea3ad),
            good: c(0x5fd08e),
            bad: c(0xff9087),
            warn: c(0xf2bd5a),
            warn_ground: c(0x2a2517),
            accent: accent.light(),
            fill: accent.fill(),
            edge: c(0x737985),
        }
    } else {
        Palette {
            ground: c(0xffffff),
            side: c(0xf5f6f8),
            field: c(0xffffff),
            line: c(0xe4e6ea),
            text: c(0x16181d),
            weak: c(0x626977),
            good: c(0x12743c),
            bad: c(0xb42c23),
            warn: c(0x7a4e00),
            warn_ground: c(0xfdf6e6),
            accent: accent.fill(),
            fill: accent.fill(),
            edge: c(0x8b919d),
        }
    }
}

pub fn colors(ui: &Ui) -> Palette {
    palette(ui.visuals().dark_mode, accent(ui.ctx()))
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Behind selected text, which is drawn in the accent.
fn highlight(p: &Palette) -> Color32 {
    let dark = p.ground.r() < 128;
    p.ground
        .lerp_to_gamma(p.accent, if dark { 0.27 } else { 0.12 })
}

pub fn install_style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, data) in [
        (
            "regular",
            &include_bytes!("../../assets/fonts/Geist-Regular.ttf")[..],
        ),
        (
            "bold",
            &include_bytes!("../../assets/fonts/Geist-Medium.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(data)));
    }
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let with = |first: &str| {
        std::iter::once(first.to_string())
            .chain(fallback.clone())
            .collect::<Vec<_>>()
    };
    fonts.families.insert(bold(), with("bold"));
    fonts
        .families
        .insert(FontFamily::Proportional, with("regular"));
    ctx.set_fonts(fonts);
    // Text on a page is there to read. The log and text fields can be selected.
    ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
    set_accent(ctx, Accent::default());
}

fn apply_colors(ctx: &egui::Context, accent: Accent) {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let p = palette(theme == egui::Theme::Dark, accent);
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Heading, FontId::new(16.0, bold())),
                (TextStyle::Body, FontId::proportional(14.0)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(13.0)),
                (TextStyle::Monospace, FontId::proportional(13.0)),
            ]
            .into();
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(12.0, 5.0);
            s.spacing.interact_size.y = 24.0;
            s.spacing.icon_width = 15.0;
            s.spacing.icon_width_inner = 8.0;
            let v = &mut s.visuals;
            v.override_text_color = Some(p.text);
            v.weak_text_color = Some(p.weak);
            v.panel_fill = p.ground;
            v.window_fill = p.ground;
            v.extreme_bg_color = p.field;
            v.hyperlink_color = p.accent;
            v.selection.bg_fill = highlight(&p);
            v.selection.stroke = Stroke::new(2.0, p.accent);
            v.popup_shadow = egui::Shadow::NONE;
            v.window_shadow = egui::Shadow::NONE;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.disabled_alpha = 0.55;
            v.indent_has_left_vline = false;
            let r = CornerRadius::same(5);
            for (w, fill, line) in [
                (&mut v.widgets.noninteractive, p.ground, p.line),
                (&mut v.widgets.inactive, p.field, p.edge),
                (&mut v.widgets.hovered, p.side, p.accent),
                (&mut v.widgets.active, p.line, p.accent),
                (&mut v.widgets.open, p.side, p.accent),
            ] {
                w.bg_fill = fill;
                w.weak_bg_fill = fill;
                w.bg_stroke = Stroke::new(1.0, line);
                w.fg_stroke = Stroke::new(1.5, p.text);
                w.corner_radius = r;
                w.expansion = 0.0;
            }
        });
    }
}

pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold()))
}

pub fn weak(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(colors(ui).weak)
}

/// Keyboard focus, drawn outside so it shows on any fill.
fn focus_ring(ui: &Ui, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(1.0),
            6.0,
            Stroke::new(2.0, colors(ui).accent),
            egui::StrokeKind::Outside,
        );
    }
}

/// A button with its own colours that still reacts to the pointer and keyboard.
pub fn painted(
    ui: &mut Ui,
    button: egui::Button,
    enabled: bool,
    fill: Color32,
    hover: Color32,
    line: Stroke,
) -> Response {
    let response = ui
        .scope(|ui| {
            let v = ui.visuals_mut();
            for (w, fill) in [
                (&mut v.widgets.noninteractive, fill),
                (&mut v.widgets.inactive, fill),
                (&mut v.widgets.hovered, hover),
                (&mut v.widgets.active, hover),
            ] {
                w.weak_bg_fill = fill;
                w.bg_fill = fill;
                w.bg_stroke = line;
            }
            v.selection.bg_fill = fill;
            v.selection.stroke = v.widgets.inactive.fg_stroke;
            ui.add_enabled(enabled, button)
        })
        .inner;
    focus_ring(ui, &response);
    response
}

pub fn darker(fill: Color32) -> Color32 {
    fill.lerp_to_gamma(Color32::BLACK, 0.22)
}

/// The one filled button on a screen.
pub fn primary(ui: &mut Ui, text: &str, fill: Color32, enabled: bool) -> Response {
    let button =
        egui::Button::new(strong(text, 14.0).color(Color32::WHITE)).min_size(vec2(84.0, 30.0));
    painted(ui, button, enabled, fill, darker(fill), Stroke::NONE)
}

pub fn secondary(ui: &mut Ui, text: &str) -> Response {
    secondary_if(ui, text, true)
}

pub fn secondary_if(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let c = colors(ui);
    let button = egui::Button::new(text).min_size(vec2(0.0, 30.0));
    painted(
        ui,
        button,
        enabled,
        c.ground,
        c.side,
        Stroke::new(1.0, c.line),
    )
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Check,
    Cross,
    Warning,
    Plug,
    Right,
    Dot,
}

pub fn icon(ui: &Ui, rect: Rect, icon: Icon, color: Color32) {
    let p = ui.painter();
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let at = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    let stroke = Stroke::new((s / 10.0).max(1.6), color);
    let line = |points: &[(f32, f32)]| {
        p.line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke);
    };
    match icon {
        Icon::Check => line(&[(-0.34, 0.02), (-0.1, 0.26), (0.36, -0.26)]),
        Icon::Cross => {
            line(&[(-0.26, -0.26), (0.26, 0.26)]);
            line(&[(-0.26, 0.26), (0.26, -0.26)]);
        }
        Icon::Warning => {
            line(&[
                (0.0, -0.38),
                (0.42, 0.34),
                (-0.42, 0.34),
                (0.0, -0.38),
                (0.21, -0.02),
            ]);
            line(&[(0.0, -0.12), (0.0, 0.1)]);
            p.circle_filled(at(0.0, 0.22), stroke.width * 0.6, color);
        }
        Icon::Plug => {
            line(&[(-0.16, -0.42), (-0.16, -0.16)]);
            line(&[(0.16, -0.42), (0.16, -0.16)]);
            line(&[
                (-0.3, -0.16),
                (0.3, -0.16),
                (0.3, 0.06),
                (0.14, 0.22),
                (-0.14, 0.22),
                (-0.3, 0.06),
                (-0.3, -0.16),
            ]);
            line(&[(0.0, 0.22), (0.0, 0.44)]);
        }
        Icon::Right => line(&[(-0.12, -0.26), (0.14, 0.0), (-0.12, 0.26)]),
        Icon::Dot => {
            p.circle_stroke(c, s * 0.16, Stroke::new(1.5, color));
        }
    }
}

/// An icon on its own line of text.
pub fn icon_label(ui: &mut Ui, kind: Icon, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    icon(ui, rect, kind, color);
}

pub fn icon_button(ui: &mut Ui, kind: Icon, name: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    response
        .widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Button, ui.is_enabled(), name));
    let c = colors(ui);
    if response.hovered() || response.has_focus() {
        let ring = if response.has_focus() {
            Stroke::new(2.0, c.accent)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, 6.0, c.side, ring, egui::StrokeKind::Inside);
    }
    icon(
        ui,
        rect.shrink(6.0),
        kind,
        if response.hovered() { c.text } else { c.weak },
    );
    response.on_hover_text(name)
}

/// One page of the app, marked by a line under the open one.
pub fn tab(ui: &mut Ui, name: &str, on: bool, enabled: bool) -> Response {
    let c = colors(ui);
    // No fill under the pointer: without side margins it would hug the text.
    // The words brighten and the line previews the choice.
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().button_padding.x = 0.0;
            let v = ui.visuals_mut();
            v.override_text_color = None;
            v.widgets.inactive.fg_stroke.color = if on { c.text } else { c.weak };
            v.widgets.hovered.fg_stroke.color = c.text;
            v.widgets.active.fg_stroke.color = c.text;
            let font = if on { bold() } else { FontFamily::Proportional };
            let text = RichText::new(name).font(FontId::new(14.0, font));
            let button = egui::Button::new(text)
                .selected(on)
                .min_size(vec2(0.0, 34.0));
            let clear = Color32::TRANSPARENT;
            painted(ui, button, true, clear, clear, Stroke::NONE)
        })
        .inner;
    if on || (enabled && response.hovered()) {
        let r = response.rect;
        let line = Stroke::new(2.0, if on { c.accent } else { c.edge });
        ui.painter().hline(r.x_range(), r.bottom() - 1.0, line);
    }
    response
}

/// One of a few choices side by side, with the chosen one outlined and bold.
pub fn choices<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let c = colors(ui);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (option, name) in options {
            let on = *value == *option;
            let text = if on {
                strong(*name, 14.0)
            } else {
                RichText::new(*name).color(c.weak)
            };
            let button = egui::Button::new(text)
                .selected(on)
                .min_size(vec2(0.0, 30.0));
            let (fill, line) = if on {
                (c.side, Stroke::new(1.5, c.accent))
            } else {
                (c.ground, Stroke::new(1.0, c.line))
            };
            if painted(ui, button, true, fill, c.side, line).clicked() && !on {
                *value = *option;
                changed = true;
            }
        }
    });
    changed
}

/// Accent colours. The chosen one has a tick and its name beside the row.
pub fn swatches(ui: &mut Ui, value: &mut Accent) -> bool {
    let c = colors(ui);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for option in Accent::ALL {
            let on = *value == option;
            let (rect, response) = ui.allocate_exact_size(vec2(22.0, 30.0), Sense::click());
            response.widget_info(|| {
                WidgetInfo::selected(egui::accesskit::Role::RadioButton, true, on, option.name())
            });
            let dot = Rect::from_center_size(rect.center(), Vec2::splat(22.0));
            ui.painter().rect_filled(dot, 6.0, option.fill());
            if on {
                icon(ui, dot.shrink(4.0), Icon::Check, Color32::WHITE);
            }
            if response.has_focus() {
                let ring = Stroke::new(2.0, c.accent);
                ui.painter()
                    .rect_stroke(dot.expand(2.0), 8.0, ring, egui::StrokeKind::Outside);
            }
            if response.on_hover_text(option.name()).clicked() && !on {
                *value = option;
                changed = true;
            }
        }
        ui.label(weak(ui, value.name()));
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_text_can_be_read() {
        let light = |c: Color32| {
            let l = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * l(c.r()) + 0.7152 * l(c.g()) + 0.0722 * l(c.b())
        };
        for dark in [false, true] {
            for accent in Accent::ALL {
                let p = palette(dark, accent);
                let (a, b) = (light(p.accent), light(highlight(&p)));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{}, dark {dark}: {contrast}",
                    accent.name()
                );
            }
        }
    }
}
