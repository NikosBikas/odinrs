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
    /// Outline of tick boxes and text fields.
    pub edge: Color32,
}

pub fn palette(dark: bool) -> Palette {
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
            accent: c(0x8db4ff),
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
            accent: c(0x1d5bd8),
            edge: c(0x8b919d),
        }
    }
}

pub fn colors(ui: &Ui) -> Palette {
    palette(ui.visuals().dark_mode)
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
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

    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let p = palette(theme == egui::Theme::Dark);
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
            v.selection.bg_fill = BLUE;
            v.selection.stroke = Stroke::new(2.0, p.accent);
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
    let c = colors(ui);
    let button = egui::Button::new(text).min_size(vec2(0.0, 30.0));
    painted(ui, button, true, c.ground, c.side, Stroke::new(1.0, c.line))
}

/// Plain text that acts as a button. The chosen one is dark, the rest are quiet.
pub fn quiet(ui: &mut Ui, text: &str, on: bool) -> Response {
    let c = colors(ui);
    let text = if on {
        strong(text, 14.0)
    } else {
        RichText::new(text).color(c.weak)
    };
    let button = egui::Button::new(text)
        .selected(on)
        .min_size(vec2(0.0, 28.0));
    let clear = Color32::TRANSPARENT;
    painted(ui, button, true, clear, c.side, Stroke::NONE)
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

/// A choice between views, marked by a line under the chosen one.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let accent = colors(ui).accent;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        ui.spacing_mut().button_padding.x = 0.0;
        for (option, name) in options {
            let on = *value == *option;
            let response = quiet(ui, name, on);
            if on {
                let r = response.rect;
                let line = Stroke::new(2.0, accent);
                ui.painter().hline(r.x_range(), r.bottom() + 1.0, line);
            }
            if response.clicked() {
                *value = *option;
            }
        }
    });
}
