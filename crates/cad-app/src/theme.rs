use eframe::egui::{
    self, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};

use crate::canvas::CanvasCamera;

/// ZenCAD 现代极简视觉色板（Studio Light / Cad Dark 双高定主题）
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub dark: bool,
    pub surface_bar: Color32,
    pub surface_panel: Color32,
    pub surface_elevated: Color32,
    pub surface_subtle: Color32,
    pub surface_hover: Color32,
    pub canvas_bg: Color32,
    pub canvas_dot: Color32,
    pub board_bg: Color32,
    pub board_shadow_outer: Color32,
    pub board_shadow_inner: Color32,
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
    pub danger: Color32,
}

impl ThemePalette {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            surface_bar: Color32::from_rgb(255, 255, 255),
            surface_panel: Color32::from_rgb(248, 250, 252),
            surface_elevated: Color32::from_rgb(255, 255, 255),
            surface_subtle: Color32::from_rgb(239, 243, 248),
            surface_hover: Color32::from_rgb(228, 234, 242),
            canvas_bg: Color32::from_rgb(237, 241, 246),
            canvas_dot: Color32::from_rgba_unmultiplied(100, 116, 139, 54),
            board_bg: Color32::from_rgb(255, 255, 255),
            board_shadow_outer: Color32::from_rgba_unmultiplied(15, 23, 42, 14),
            board_shadow_inner: Color32::from_rgba_unmultiplied(15, 23, 42, 24),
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
            danger: Color32::from_rgb(220, 38, 38),
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
            surface_bar: Color32::from_rgb(22, 26, 34),
            surface_panel: Color32::from_rgb(25, 29, 38),
            surface_elevated: Color32::from_rgb(31, 36, 48),
            surface_subtle: Color32::from_rgb(16, 19, 26),
            surface_hover: Color32::from_rgb(40, 47, 62),
            canvas_bg: Color32::from_rgb(14, 17, 23),
            canvas_dot: Color32::from_rgba_unmultiplied(148, 163, 184, 34),
            board_bg: Color32::from_rgb(11, 14, 20),
            board_shadow_outer: Color32::from_rgba_unmultiplied(0, 0, 0, 58),
            board_shadow_inner: Color32::from_rgba_unmultiplied(0, 0, 0, 96),
            border: Color32::from_rgb(38, 45, 60),
            border_strong: Color32::from_rgb(56, 65, 86),
            accent: Color32::from_rgb(59, 130, 246),
            accent_soft: Color32::from_rgba_unmultiplied(59, 130, 246, 44),
            accent_border: Color32::from_rgba_unmultiplied(96, 165, 250, 125),
            accent_text: Color32::from_rgb(147, 197, 253),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_secondary: Color32::from_rgb(148, 163, 184),
            text_muted: Color32::from_rgb(100, 116, 139),
            success: Color32::from_rgb(52, 211, 153),
            danger: Color32::from_rgb(248, 113, 113),
        }
    }
}

/// 应用 ZenCAD 高定主题至 egui 全局 Visuals 与排版间距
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
        Color32::from_rgb(13, 16, 22)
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
        Color32::from_rgb(33, 39, 52)
    } else {
        Color32::from_rgb(241, 245, 249)
    };
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = r6;

    visuals.widgets.hovered.bg_fill = p.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = p.surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.corner_radius = r6;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.weak_bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.accent_text);
    visuals.widgets.active.corner_radius = r6;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.surface_hover;
    visuals.widgets.open.weak_bg_fill = p.surface_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, p.accent_border);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.open.corner_radius = r6;

    let egui_theme = if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(egui_theme);
    ctx.style_mut_of(egui_theme, |s| {
        s.visuals = visuals;
        s.spacing.item_spacing = Vec2::new(6.0, 5.0);
        s.spacing.button_padding = Vec2::new(9.0, 4.5);
        s.spacing.interact_size.y = 26.0;
        s.spacing.scroll.bar_width = 7.0;
        s.spacing.scroll.floating = true;
        s.visuals.button_frame = true;
    });
}

/// 精致极简顶栏普通按钮（扁平通透，悬停轻底）
pub fn toolbar_btn(ui: &mut egui::Ui, p: &ThemePalette, text: &str, enabled: bool) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(text)
            .size(12.5)
            .color(if enabled { p.text_primary } else { p.text_muted }),
    )
    .fill(Color32::TRANSPARENT)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(6))
    .min_size(Vec2::new(0.0, 26.0));
    ui.add_enabled(enabled, btn)
}

/// 精致顶栏开关胶囊按钮（激活时呈现柔和蓝底 + 品牌蓝字 + 细边框）
pub fn toolbar_toggle(ui: &mut egui::Ui, p: &ThemePalette, active: bool, text: &str) -> egui::Response {
    let (fill, stroke, fg) = if active {
        (p.accent_soft, Stroke::new(1.0, p.accent_border), p.accent_text)
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.text_secondary)
    };
    let btn = egui::Button::new(egui::RichText::new(text).size(12.5).color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(0.0, 26.0));
    ui.add(btn)
}

/// 分段胶囊槽内的子选项按钮（带极淡单键快捷键微标，如「测距 D」，兼具极简审美与零成本记忆）
pub fn segment_tab_key(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    active: bool,
    text: &str,
    shortcut: &str,
) -> egui::Response {
    let (fill, stroke, fg, key_fg) = if active {
        (
            p.surface_elevated,
            Stroke::new(1.0, if p.dark { p.accent_border } else { p.border_strong }),
            p.accent_text,
            p.accent_text.gamma_multiply(0.72),
        )
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, p.text_secondary, p.text_muted)
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.5),
            color: fg,
            ..Default::default()
        },
    );
    job.append(
        shortcut,
        4.0,
        egui::TextFormat {
            font_id: FontId::monospace(10.5),
            color: key_fg,
            ..Default::default()
        },
    );
    let btn = egui::Button::new(job)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(5))
        .min_size(Vec2::new(0.0, 23.0));
    ui.add(btn)
}

/// 分段胶囊槽内的子选项按钮（如 Model/Layout）
pub fn segment_tab(ui: &mut egui::Ui, p: &ThemePalette, active: bool, text: &str) -> egui::Response {
    let (fill, stroke, fg) = if active {
        (
            p.surface_elevated,
            Stroke::new(1.0, if p.dark { p.accent_border } else { p.border_strong }),
            if p.dark { p.accent_text } else { p.accent_text },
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

/// 极简竖向微分割线（柔和不刺眼）
pub fn subtle_vsep(ui: &mut egui::Ui, p: &ThemePalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 18.0), Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [Pos2::new(x, rect.min.y + 1.0), Pos2::new(x, rect.max.y - 1.0)],
        Stroke::new(1.0, p.border),
    );
}

/// 侧边栏分区小标题 + 右侧淡色计数徽章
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
                    ui.label(
                        egui::RichText::new(b)
                            .size(10.5)
                            .color(p.text_secondary),
                    );
                });
        }
    });
}

/// 自绘精致 14x14 圆角矢量微复选框（用于图层显隐切换，彻底替代默认臃肿大勾框）
pub fn layer_check(ui: &mut egui::Ui, p: &ThemePalette, checked: &mut bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
    }
    let painter = ui.painter();
    let box_rect = rect.shrink(0.5);
    if *checked {
        painter.rect_filled(box_rect, CornerRadius::same(4), p.accent);
        // 锐利矢量勾选折线
        let c = box_rect.center();
        let p0 = Pos2::new(c.x - 3.4, c.y + 0.1);
        let p1 = Pos2::new(c.x - 0.9, c.y + 2.7);
        let p2 = Pos2::new(c.x + 3.6, c.y - 2.6);
        let tick = Stroke::new(1.6, Color32::WHITE);
        painter.line_segment([p0, p1], tick);
        painter.line_segment([p1, p2], tick);
    } else {
        let fill = if resp.hovered() {
            p.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(box_rect, CornerRadius::same(4), fill);
        painter.rect_stroke(
            box_rect,
            CornerRadius::same(4),
            Stroke::new(1.2, p.border_strong),
            StrokeKind::Inside,
        );
    }
    resp
}

/// 精致极简小图标按钮（用于图纸列表右侧的定位/关闭，固定 20x20 永不挤压文件名）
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

/// 在无限画布底层绘制随缩放自适应的精密点阵（Figma / 工程画布高级质感）
pub fn paint_canvas_dot_grid(
    painter: &egui::Painter,
    viewport: Rect,
    camera: &CanvasCamera,
    p: &ThemePalette,
) {
    // 自动选择合适的世界网格间距，使屏幕点距始终落在 22px..44px 舒适区间
    let mut step_world = 24.0_f64;
    let mut step_px = step_world * camera.zoom;
    while step_px < 22.0 {
        step_world *= 2.0;
        step_px = step_world * camera.zoom;
    }
    while step_px > 48.0 {
        step_world *= 0.5;
        step_px = step_world * camera.zoom;
    }
    if step_px < 12.0 {
        return;
    }

    let c_min = camera.screen_to_canvas(Pos2::new(viewport.min.x, viewport.max.y), viewport);
    let c_max = camera.screen_to_canvas(Pos2::new(viewport.max.x, viewport.min.y), viewport);

    let ix0 = (c_min[0] / step_world).floor() as i64;
    let ix1 = (c_max[0] / step_world).ceil() as i64;
    let iy0 = (c_min[1] / step_world).floor() as i64;
    let iy1 = (c_max[1] / step_world).ceil() as i64;

    // 防御上限（避免异常尺寸下绘制过多点）
    if (ix1 - ix0).saturating_mul(iy1 - iy0) > 12_000 {
        return;
    }

    let r = 1.05_f32;
    for ix in ix0..=ix1 {
        let wx = ix as f64 * step_world;
        let sx = (viewport.center().x as f64 + (wx - camera.center[0]) * camera.zoom) as f32;
        if sx < viewport.min.x - 2.0 || sx > viewport.max.x + 2.0 {
            continue;
        }
        for iy in iy0..=iy1 {
            let wy = iy as f64 * step_world;
            let sy = (viewport.center().y as f64 - (wy - camera.center[1]) * camera.zoom) as f32;
            if sy < viewport.min.y - 2.0 || sy > viewport.max.y + 2.0 {
                continue;
            }
            painter.circle_filled(Pos2::new(sx, sy), r, p.canvas_dot);
        }
    }
}
