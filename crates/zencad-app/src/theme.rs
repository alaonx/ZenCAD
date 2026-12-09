//! ZenCAD 高定双主题色板与极简 UI 组件（严格遵守 egui 0.35 规范，无 U+25BE 缺字符）。

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub dark: bool,
    pub surface_bar: Color32,
    pub surface_panel: Color32,
    pub surface_elevated: Color32,
    pub surface_subtle: Color32,
    pub surface_hover: Color32,
    pub canvas_bg: Color32,
    pub grid_minor: Color32,
    pub grid_major: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub accent_border: Color32,
    pub accent_text: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

impl ThemePalette {
    pub fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            surface_bar: Color32::from_rgb(255, 255, 255),
            surface_panel: Color32::from_rgb(248, 250, 252),
            surface_elevated: Color32::from_rgb(255, 255, 255),
            surface_subtle: Color32::from_rgb(239, 243, 248),
            surface_hover: Color32::from_rgb(228, 234, 242),
            canvas_bg: Color32::from_rgb(252, 253, 255),
            grid_minor: Color32::from_rgb(235, 240, 247),
            grid_major: Color32::from_rgb(212, 222, 235),
            border: Color32::from_rgb(226, 232, 240),
            border_strong: Color32::from_rgb(203, 213, 225),
            accent: Color32::from_rgb(37, 99, 235),
            accent_soft: Color32::from_rgb(224, 238, 255),
            accent_border: Color32::from_rgb(147, 197, 253),
            accent_text: Color32::from_rgb(29, 78, 216),
            text_primary: Color32::from_rgb(15, 23, 42),
            text_secondary: Color32::from_rgb(71, 85, 105),
            text_muted: Color32::from_rgb(148, 163, 184),
            success: Color32::from_rgb(16, 185, 129),
            warning: Color32::from_rgb(245, 158, 11),
            danger: Color32::from_rgb(239, 68, 68),
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
            surface_bar: Color32::from_rgb(20, 24, 32),
            surface_panel: Color32::from_rgb(24, 28, 38),
            surface_elevated: Color32::from_rgb(31, 37, 50),
            surface_subtle: Color32::from_rgb(15, 18, 25),
            surface_hover: Color32::from_rgb(41, 49, 65),
            canvas_bg: Color32::from_rgb(14, 18, 25),
            grid_minor: Color32::from_rgb(24, 30, 42),
            grid_major: Color32::from_rgb(36, 46, 64),
            border: Color32::from_rgb(38, 46, 62),
            border_strong: Color32::from_rgb(58, 68, 90),
            accent: Color32::from_rgb(59, 130, 246),
            accent_soft: Color32::from_rgba_unmultiplied(59, 130, 246, 46),
            accent_border: Color32::from_rgba_unmultiplied(96, 165, 250, 135),
            accent_text: Color32::from_rgb(147, 197, 253),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_secondary: Color32::from_rgb(148, 163, 184),
            text_muted: Color32::from_rgb(100, 116, 139),
            success: Color32::from_rgb(52, 211, 153),
            warning: Color32::from_rgb(251, 191, 36),
            danger: Color32::from_rgb(248, 113, 113),
        }
    }
}

pub fn apply_zencad_theme(ctx: &egui::Context, dark: bool) {
    let p = ThemePalette::for_mode(dark);
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = p.surface_panel;
    visuals.window_fill = p.surface_elevated;
    visuals.faint_bg_color = p.surface_subtle;
    visuals.extreme_bg_color = if dark {
        Color32::from_rgb(13, 16, 23)
    } else {
        Color32::from_rgb(255, 255, 255)
    };
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0, p.border_strong);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, if dark { 110 } else { 26 }),
    };
    visuals.window_shadow = visuals.popup_shadow;
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);

    let r6 = CornerRadius::same(6);
    visuals.widgets.noninteractive.bg_fill = p.surface_panel;
    visuals.widgets.noninteractive.weak_bg_fill = p.surface_subtle;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = r6;

    visuals.widgets.inactive.bg_fill = if dark {
        Color32::from_rgb(33, 40, 54)
    } else {
        Color32::from_rgb(241, 245, 249)
    };
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = r6;

    visuals.widgets.hovered.bg_fill = p.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = p.surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent_border);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.corner_radius = r6;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.accent_text);
    visuals.widgets.active.corner_radius = r6;
    visuals.widgets.active.expansion = 0.0;

    let egui_theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(egui_theme);
    ctx.style_mut_of(egui_theme, |s| {
        s.visuals = visuals;
        s.spacing.item_spacing = Vec2::new(6.0, 5.0);
        s.spacing.button_padding = Vec2::new(8.0, 4.0);
        s.spacing.interact_size.y = 25.0;
        s.spacing.scroll.bar_width = 7.0;
        s.spacing.scroll.floating = true;
    });
}

/// 自绘 ZenCAD 旗舰蓝白等轴测徽标
pub fn paint_brand_mark(ui: &mut egui::Ui, p: &ThemePalette, size: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    let r = size * 0.44;
    let dx = r * 0.866;
    let dy = r * 0.50;

    let top = Pos2::new(c.x, c.y - r);
    let tr = Pos2::new(c.x + dx, c.y - dy);
    let br = Pos2::new(c.x + dx, c.y + dy);
    let bot = Pos2::new(c.x, c.y + r);
    let bl = Pos2::new(c.x - dx, c.y + dy);
    let tl = Pos2::new(c.x - dx, c.y - dy);

    painter.add(egui::Shape::convex_polygon(
        vec![top, tr, c, tl],
        Color32::from_rgb(147, 197, 253),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![tl, c, bot, bl],
        p.accent,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![c, tr, br, bot],
        Color32::from_rgb(29, 78, 216),
        Stroke::NONE,
    ));
    let edge = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 190));
    painter.line_segment([tl, c], edge);
    painter.line_segment([tr, c], edge);
    painter.line_segment([c, bot], edge);
    rect
}

pub fn toolbar_btn(ui: &mut egui::Ui, p: &ThemePalette, text: &str, enabled: bool) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(text)
            .size(12.2)
            .color(if enabled { p.text_primary } else { p.text_muted }),
    )
    .fill(Color32::TRANSPARENT)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(6))
    .min_size(Vec2::new(0.0, 26.0));
    ui.add_enabled(enabled, btn)
}

pub fn primary_cta_btn(ui: &mut egui::Ui, p: &ThemePalette, text: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(text)
            .size(12.2)
            .strong()
            .color(Color32::WHITE),
    )
    .fill(p.accent)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(6))
    .min_size(Vec2::new(0.0, 26.0));
    ui.add(btn)
}

pub fn toolbar_toggle(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    active: bool,
    text: &str,
) -> egui::Response {
    let (fill, stroke, fg) = if active {
        (p.accent_soft, Stroke::new(1.0, p.accent_border), p.accent_text)
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.text_secondary)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(12.0).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(0.0, 25.0)),
    )
}

pub fn mode_pill_btn(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    active: bool,
    text: &str,
) -> egui::Response {
    let (fill, stroke, fg) = if active {
        (
            p.accent,
            Stroke::NONE,
            Color32::WHITE,
        )
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.text_secondary)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(12.3).strong().color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(0.0, 25.0)),
    )
}

pub fn subtle_vsep(ui: &mut egui::Ui, p: &ThemePalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 18.0), Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [Pos2::new(x, rect.min.y + 1.0), Pos2::new(x, rect.max.y - 1.0)],
        Stroke::new(1.0, p.border),
    );
}

pub fn section_header(ui: &mut egui::Ui, p: &ThemePalette, title: &str, badge: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .size(12.0)
                .strong()
                .color(p.text_secondary),
        );
        if let Some(b) = badge {
            egui::Frame::new()
                .fill(p.surface_subtle)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(6, 1))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(b).size(10.5).color(p.text_secondary));
                });
        }
    });
}

pub fn tiny_check(ui: &mut egui::Ui, p: &ThemePalette, checked: &mut bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(14.5), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
    }
    let painter = ui.painter();
    let box_rect = rect.shrink(0.5);
    if *checked {
        painter.rect_filled(box_rect, CornerRadius::same(4), p.accent);
        let c = box_rect.center();
        let tick = Stroke::new(1.5, Color32::WHITE);
        painter.line_segment([Pos2::new(c.x - 3.2, c.y + 0.1), Pos2::new(c.x - 0.8, c.y + 2.6)], tick);
        painter.line_segment([Pos2::new(c.x - 0.8, c.y + 2.6), Pos2::new(c.x + 3.4, c.y - 2.5)], tick);
    } else {
        let fill = if resp.hovered() { p.surface_hover } else { Color32::TRANSPARENT };
        painter.rect_filled(box_rect, CornerRadius::same(4), fill);
        painter.rect_stroke(
            box_rect,
            CornerRadius::same(4),
            Stroke::new(1.1, p.border_strong),
            StrokeKind::Inside,
        );
    }
    resp
}

pub fn card_frame(p: &ThemePalette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface_elevated)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(8))
}

pub fn floating_bar_frame(p: &ThemePalette) -> egui::Frame {
    egui::Frame::new()
        .fill(if p.dark {
            Color32::from_rgba_unmultiplied(22, 27, 37, 232)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 236)
        })
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 5))
}

pub fn kv_row(ui: &mut egui::Ui, p: &ThemePalette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(11.5).color(p.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(value).size(11.5).strong().color(p.text_primary));
        });
    });
}

/// 分段胶囊槽内的子选项按钮（用于关于/快捷键双标签切换）
pub fn segment_tab(ui: &mut egui::Ui, p: &ThemePalette, active: bool, text: &str) -> egui::Response {
    let (fill, stroke, fg) = if active {
        (
            p.surface_elevated,
            Stroke::new(1.0, if p.dark { p.accent_border } else { p.border_strong }),
            p.accent_text,
        )
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.text_secondary)
    };
    let btn = egui::Button::new(egui::RichText::new(text).size(12.5).color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(5))
        .min_size(Vec2::new(0.0, 23.0));
    ui.add(btn)
}

/// 极简小图标按钮（固定 20×20，用于弹窗右上角关闭）
pub fn mini_icon_btn(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    glyph: &str,
    danger_hover: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        let bg = if danger_hover {
            Color32::from_rgba_unmultiplied(239, 68, 68, if p.dark { 52 } else { 32 })
        } else {
            p.surface_hover
        };
        ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
    }
    let fg = if hovered && danger_hover {
        p.danger
    } else if hovered {
        p.text_primary
    } else {
        p.text_muted
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(12.5),
        fg,
    );
    resp.on_hover_text(tooltip)
}

/// 轻量胶囊徽章（用于版本号与开源协议标识）
pub fn paint_pill(
    ui: &mut egui::Ui,
    fill: Color32,
    border: Option<Color32>,
    fg: Color32,
    text: &str,
) {
    let mut frame = egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 2));
    if let Some(b) = border {
        frame = frame.stroke(Stroke::new(1.0, b));
    }
    frame.show(ui, |ui| {
        ui.label(egui::RichText::new(text).size(11.0).strong().color(fg));
    });
}

/// 立体键帽（用于快捷键速查面板）
pub fn paint_keycap(ui: &mut egui::Ui, p: &ThemePalette, text: &str) {
    egui::Frame::new()
        .fill(p.surface_elevated)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(11.0)
                    .monospace()
                    .color(p.text_primary),
            );
        });
}
