//! 无限 2D 矢量 CAD 绘图画布、实时 OSNAP 捕捉、橡皮筋预览与 CAD 命令行解析器。

use std::collections::HashSet;
use std::f64::consts::TAU;

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use zencad_2d::{
    Doc2D, Entity2D, Entity2DKind, LineStyle, SnapKind2D, SnapResult2D, dist2, linear_dim_geometry,
    normalize_angle, sample_arc_points,
};

use crate::theme::ThemePalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool2D {
    Select,
    Line,
    Rect,
    Circle,
    Arc,
    Polyline,
    Text,
    LinearDim,
    Move,
    Copy,
    Rotate,
    Offset,
}

impl Tool2D {
    pub fn label(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Select, false) => "选择 V",
            (Self::Select, true) => "Select V",
            (Self::Line, false) => "直线 L",
            (Self::Line, true) => "Line L",
            (Self::Rect, false) => "矩形 R",
            (Self::Rect, true) => "Rect R",
            (Self::Circle, false) => "圆 C",
            (Self::Circle, true) => "Circle C",
            (Self::Arc, false) => "圆弧 A",
            (Self::Arc, true) => "Arc A",
            (Self::Polyline, false) => "多段线 P",
            (Self::Polyline, true) => "Pline P",
            (Self::Text, false) => "文字 T",
            (Self::Text, true) => "Text T",
            (Self::LinearDim, false) => "标注 D",
            (Self::LinearDim, true) => "Dim D",
            (Self::Move, false) => "移动 M",
            (Self::Move, true) => "Move M",
            (Self::Copy, false) => "复制 CO",
            (Self::Copy, true) => "Copy CO",
            (Self::Rotate, false) => "旋转 RO",
            (Self::Rotate, true) => "Rot RO",
            (Self::Offset, false) => "偏移 O",
            (Self::Offset, true) => "Offset O",
        }
    }

    pub fn prompt(self, step: usize, en: bool) -> &'static str {
        match (self, step, en) {
            (Self::Select, _, false) => "点击选中图元，拖拽框选（右拉窗选 / 左拉交叉选）",
            (Self::Select, _, true) => "Click to select, drag to box-select",
            (Self::Line, 0, false) => "直线: 指定起点，或输入坐标如 0,0",
            (Self::Line, _, false) => "直线: 指定下一点，或输入 @100,0 / 长度，右键结束",
            (Self::Line, 0, true) => "LINE: Pick start point or enter x,y",
            (Self::Line, _, true) => "LINE: Pick next point or enter @dx,dy / length",
            (Self::Rect, 0, false) => "矩形: 指定第一角点",
            (Self::Rect, _, false) => "矩形: 指定对角点或输入 @宽,高",
            (Self::Rect, 0, true) => "RECT: Pick first corner",
            (Self::Rect, _, true) => "RECT: Pick opposite corner or @w,h",
            (Self::Circle, 0, false) => "圆: 指定圆心坐标",
            (Self::Circle, _, false) => "圆: 拖动指定半径，或输入数值如 25",
            (Self::Circle, 0, true) => "CIRCLE: Pick center point",
            (Self::Circle, _, true) => "CIRCLE: Pick radius or enter value",
            (Self::Arc, 0, false) => "圆弧: 指定圆心",
            (Self::Arc, 1, false) => "圆弧: 指定起点（决定半径与起始角）",
            (Self::Arc, _, false) => "圆弧: 指定终点（逆时针扫掠）",
            (Self::Arc, 0, true) => "ARC: Pick center",
            (Self::Arc, 1, true) => "ARC: Pick start point",
            (Self::Arc, _, true) => "ARC: Pick end point (CCW)",
            (Self::Polyline, 0, false) => "多段线: 指定起点",
            (Self::Polyline, _, false) => "多段线: 指定下一点，输入 C 闭合或右键结束",
            (Self::Polyline, 0, true) => "PLINE: Pick first vertex",
            (Self::Polyline, _, true) => "PLINE: Pick next vertex, enter C to close or Right-click",
            (Self::Text, _, false) => "文字: 点击图纸放置文字（可在右侧修改默认文案）",
            (Self::Text, _, true) => "TEXT: Click to place text annotation",
            (Self::LinearDim, 0, false) => "线性标注: 指定第一界线点",
            (Self::LinearDim, 1, false) => "线性标注: 指定第二界线点",
            (Self::LinearDim, _, false) => "线性标注: 指定尺寸线位置",
            (Self::LinearDim, 0, true) => "DIM: Pick first extension point",
            (Self::LinearDim, 1, true) => "DIM: Pick second extension point",
            (Self::LinearDim, _, true) => "DIM: Pick dimension line position",
            (Self::Move, 0, false) => "移动: 指定基点（请先选中图元）",
            (Self::Move, _, false) => "移动: 指定目标点或输入 @dx,dy",
            (Self::Move, _, true) => "MOVE: Pick base point then target point",
            (Self::Copy, 0, false) => "复制: 指定基点（请先选中图元）",
            (Self::Copy, _, false) => "复制: 指定目标点或输入 @dx,dy",
            (Self::Copy, _, true) => "COPY: Pick base point then target point",
            (Self::Rotate, 0, false) => "旋转: 指定旋转中心",
            (Self::Rotate, _, false) => "旋转: 拖动指定角度，或输入角度值(度)如 45",
            (Self::Rotate, _, true) => "ROTATE: Pick pivot then angle (deg)",
            (Self::Offset, 0, false) => "偏移: 点选要偏移的直线/圆/多段线（或输入距离值）",
            (Self::Offset, _, false) => "偏移: 点击要偏移的一侧（内侧/外侧）",
            (Self::Offset, _, true) => "OFFSET: Pick source entity then pick offset side",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Camera2D {
    pub center: [f64; 2],
    /// 像素 / mm
    pub zoom: f64,
}

impl Default for Camera2D {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0],
            zoom: 3.0,
        }
    }
}

impl Camera2D {
    #[inline]
    pub fn world_to_screen(&self, pt: [f64; 2], rect: Rect) -> Pos2 {
        let c = rect.center();
        Pos2::new(
            c.x + ((pt[0] - self.center[0]) * self.zoom) as f32,
            c.y - ((pt[1] - self.center[1]) * self.zoom) as f32,
        )
    }

    #[inline]
    pub fn screen_to_world(&self, pos: Pos2, rect: Rect) -> [f64; 2] {
        let c = rect.center();
        [
            self.center[0] + ((pos.x - c.x) as f64) / self.zoom,
            self.center[1] - ((pos.y - c.y) as f64) / self.zoom,
        ]
    }

    pub fn fit_bounds(&mut self, bounds: Option<([f64; 2], [f64; 2])>, rect: Rect) {
        let Some((min, max)) = bounds else {
            self.center = [0.0, 0.0];
            self.zoom = 3.0;
            return;
        };
        let w = (max[0] - min[0]).max(10.0);
        let h = (max[1] - min[1]).max(10.0);
        self.center = [0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1])];
        let zx = (rect.width().max(200.0) as f64 * 0.78) / w;
        let zy = (rect.height().max(200.0) as f64 * 0.78) / h;
        self.zoom = zx.min(zy).clamp(0.02, 200.0);
    }
}

pub struct Canvas2dState {
    pub camera: Camera2D,
    pub needs_initial_fit: bool,
    pub tool: Tool2D,
    pub active_layer: u32,
    pub selected: HashSet<u64>,
    pub ortho: bool,
    pub osnap: bool,
    pub show_grid: bool,
    pub draft_points: Vec<[f64; 2]>,
    pub offset_target: Option<u64>,
    pub offset_distance: f64,
    pub text_draft: String,
    pub text_height: f64,
    pub box_select_start: Option<Pos2>,
    pub cursor_world: [f64; 2],
    pub active_snap: Option<SnapResult2D>,
    pub command_input: String,
    pub last_status: String,
}

impl Default for Canvas2dState {
    fn default() -> Self {
        Self {
            camera: Camera2D::default(),
            needs_initial_fit: true,
            tool: Tool2D::Select,
            active_layer: 1,
            selected: HashSet::new(),
            ortho: false,
            osnap: true,
            show_grid: true,
            draft_points: Vec::new(),
            offset_target: None,
            offset_distance: 10.0,
            text_draft: "技术要求".to_string(),
            text_height: 5.0,
            box_select_start: None,
            cursor_world: [0.0, 0.0],
            active_snap: None,
            command_input: String::new(),
            last_status: "就绪".to_string(),
        }
    }
}

impl Canvas2dState {
    pub fn set_tool(&mut self, tool: Tool2D) {
        self.tool = tool;
        self.draft_points.clear();
        self.offset_target = None;
        self.box_select_start = None;
    }

    pub fn cancel_current(&mut self, doc: &mut Doc2D) {
        if self.tool == Tool2D::Polyline && self.draft_points.len() >= 2 {
            let pts = std::mem::take(&mut self.draft_points);
            let id = doc.add_entity(
                self.active_layer,
                Entity2DKind::Polyline {
                    points: pts,
                    closed: false,
                },
            );
            self.selected.clear();
            self.selected.insert(id);
            self.last_status = "已结束多段线绘制".to_string();
        } else {
            self.draft_points.clear();
            self.offset_target = None;
            self.box_select_start = None;
            if self.tool != Tool2D::Select {
                self.tool = Tool2D::Select;
            } else {
                self.selected.clear();
            }
        }
    }

    fn apply_ortho(&self, pt: [f64; 2]) -> [f64; 2] {
        if !self.ortho {
            return pt;
        }
        let Some(&base) = self.draft_points.last() else {
            return pt;
        };
        let dx = (pt[0] - base[0]).abs();
        let dy = (pt[1] - base[1]).abs();
        if dx >= dy { [pt[0], base[1]] } else { [base[0], pt[1]] }
    }

    /// 供鼠标点击与底部 CAD 命令行共用的精确点提交引擎
    pub fn commit_point(&mut self, doc: &mut Doc2D, raw_pt: [f64; 2]) {
        let pt = self.apply_ortho(raw_pt);
        match self.tool {
            Tool2D::Select => {}
            Tool2D::Line => {
                if let Some(&p0) = self.draft_points.last() {
                    if dist2(p0, pt) > 1e-6 {
                        let id = doc.add_entity(self.active_layer, Entity2DKind::Line { p0, p1: pt });
                        self.selected.clear();
                        self.selected.insert(id);
                        self.draft_points = vec![pt]; // 连续画线体验
                        self.last_status = format!("已绘制直线 (L={:.2} mm)", dist2(p0, pt));
                    }
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Rect => {
                if let Some(&p0) = self.draft_points.first() {
                    if (pt[0] - p0[0]).abs() > 1e-4 && (pt[1] - p0[1]).abs() > 1e-4 {
                        let id = doc.add_entity(
                            self.active_layer,
                            Entity2DKind::Polyline {
                                points: vec![p0, [pt[0], p0[1]], pt, [p0[0], pt[1]]],
                                closed: true,
                            },
                        );
                        self.selected.clear();
                        self.selected.insert(id);
                        self.last_status = format!(
                            "已创建矩形 {:.1} × {:.1} mm",
                            (pt[0] - p0[0]).abs(),
                            (pt[1] - p0[1]).abs()
                        );
                    }
                    self.draft_points.clear();
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Circle => {
                if let Some(&center) = self.draft_points.first() {
                    let r = dist2(center, pt);
                    if r > 1e-4 {
                        let id = doc.add_entity(
                            self.active_layer,
                            Entity2DKind::Circle { center, radius: r },
                        );
                        self.selected.clear();
                        self.selected.insert(id);
                        self.last_status = format!("已创建圆 Ø{:.2} (R={:.2})", r * 2.0, r);
                    }
                    self.draft_points.clear();
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Arc => {
                if self.draft_points.len() < 2 {
                    self.draft_points.push(pt);
                } else {
                    let c = self.draft_points[0];
                    let p_s = self.draft_points[1];
                    let r = dist2(c, p_s);
                    if r > 1e-4 {
                        let sa = normalize_angle((p_s[1] - c[1]).atan2(p_s[0] - c[0]));
                        let ea = normalize_angle((pt[1] - c[1]).atan2(pt[0] - c[0]));
                        let id = doc.add_entity(
                            self.active_layer,
                            Entity2DKind::Arc {
                                center: c,
                                radius: r,
                                start_angle: sa,
                                end_angle: ea,
                            },
                        );
                        self.selected.clear();
                        self.selected.insert(id);
                        self.last_status = format!("已创建圆弧 R={:.2}", r);
                    }
                    self.draft_points.clear();
                }
            }
            Tool2D::Polyline => {
                if self.draft_points.len() >= 3 && dist2(self.draft_points[0], pt) < (8.0 / self.camera.zoom) {
                    let pts = std::mem::take(&mut self.draft_points);
                    let id = doc.add_entity(
                        self.active_layer,
                        Entity2DKind::Polyline { points: pts, closed: true },
                    );
                    self.selected.clear();
                    self.selected.insert(id);
                    self.last_status = "已创建闭合多段线".to_string();
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Text => {
                let txt = if self.text_draft.trim().is_empty() {
                    "注释".to_string()
                } else {
                    self.text_draft.clone()
                };
                let id = doc.add_entity(
                    self.active_layer,
                    Entity2DKind::Text {
                        pos: pt,
                        content: txt,
                        height: self.text_height.max(1.0),
                        rotation: 0.0,
                    },
                );
                self.selected.clear();
                self.selected.insert(id);
                self.last_status = "已放置文字注释".to_string();
            }
            Tool2D::LinearDim => {
                if self.draft_points.len() < 2 {
                    self.draft_points.push(pt);
                } else {
                    let p1 = self.draft_points[0];
                    let p2 = self.draft_points[1];
                    let id = doc.add_entity(
                        3, // 默认放入标注层
                        Entity2DKind::LinearDim {
                            p1,
                            p2,
                            dim_line_pos: pt,
                            override_text: None,
                        },
                    );
                    self.selected.clear();
                    self.selected.insert(id);
                    self.draft_points.clear();
                    self.last_status = "已添加线性尺寸标注".to_string();
                }
            }
            Tool2D::Move => {
                if self.selected.is_empty() {
                    self.last_status = "请先选择需要移动的图元".to_string();
                    return;
                }
                if let Some(&base) = self.draft_points.first() {
                    let ids: Vec<u64> = self.selected.iter().copied().collect();
                    let n = doc.move_entities(&ids, pt[0] - base[0], pt[1] - base[1]);
                    self.draft_points.clear();
                    self.tool = Tool2D::Select;
                    self.last_status = format!("已移动 {n} 个图元");
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Copy => {
                if self.selected.is_empty() {
                    self.last_status = "请先选择需要复制的图元".to_string();
                    return;
                }
                if let Some(&base) = self.draft_points.first() {
                    let ids: Vec<u64> = self.selected.iter().copied().collect();
                    let new_ids = doc.copy_entities(&ids, pt[0] - base[0], pt[1] - base[1]);
                    self.selected = new_ids.into_iter().collect();
                    self.draft_points.clear();
                    self.last_status = format!("已复制 {} 个图元", self.selected.len());
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Rotate => {
                if self.selected.is_empty() {
                    self.last_status = "请先选择需要旋转的图元".to_string();
                    return;
                }
                if let Some(&pivot) = self.draft_points.first() {
                    let ang = (pt[1] - pivot[1]).atan2(pt[0] - pivot[0]);
                    let ids: Vec<u64> = self.selected.iter().copied().collect();
                    let n = doc.rotate_entities(&ids, pivot, ang);
                    self.draft_points.clear();
                    self.tool = Tool2D::Select;
                    self.last_status = format!("已旋转 {n} 个图元 ({:.1}°)", ang.to_degrees());
                } else {
                    self.draft_points.push(pt);
                }
            }
            Tool2D::Offset => {
                let tol = (10.0 / self.camera.zoom).max(0.5);
                if let Some(target_id) = self.offset_target {
                    if let Some(new_id) = doc.offset_entity(target_id, self.offset_distance, pt) {
                        self.selected.clear();
                        self.selected.insert(new_id);
                        self.last_status = format!("已偏移 {:.2} mm", self.offset_distance);
                    } else {
                        self.last_status = "偏移失败（内缩超过尺寸极限或不支持此图元）".to_string();
                    }
                    self.offset_target = None;
                } else if let Some(hit) = doc.hit_test(raw_pt, tol) {
                    self.offset_target = Some(hit);
                    self.selected.clear();
                    self.selected.insert(hit);
                    self.last_status = format!("已选中偏移对象 #{hit}，请点击偏移侧");
                }
            }
        }
    }

    /// 执行底部 CAD 命令框输入（支持命令简码、绝对/相对坐标、单数值半径/长度/角度）
    pub fn execute_command(&mut self, doc: &mut Doc2D, raw: &str, viewport_rect: Rect) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if self.tool == Tool2D::Polyline && self.draft_points.len() >= 2 {
                self.cancel_current(doc);
            }
            return;
        }
        let upper = trimmed.to_ascii_uppercase();
        match upper.as_str() {
            "V" | "SEL" | "SELECT" => { self.set_tool(Tool2D::Select); self.last_status = "已切换至选择工具".into(); return; }
            "L" | "LINE" => { self.set_tool(Tool2D::Line); self.last_status = "命令: 直线 LINE".into(); return; }
            "R" | "REC" | "RECT" => { self.set_tool(Tool2D::Rect); self.last_status = "命令: 矩形 RECT".into(); return; }
            "C" | "CL" | "CLOSE" if self.tool == Tool2D::Polyline && self.draft_points.len() >= 3 => {
                let pts = std::mem::take(&mut self.draft_points);
                let id = doc.add_entity(self.active_layer, Entity2DKind::Polyline { points: pts, closed: true });
                self.selected.clear();
                self.selected.insert(id);
                self.last_status = "已闭合多段线".into();
                return;
            }
            "C" | "CIR" | "CIRCLE" => { self.set_tool(Tool2D::Circle); self.last_status = "命令: 圆 CIRCLE".into(); return; }
            "A" | "ARC" => { self.set_tool(Tool2D::Arc); self.last_status = "命令: 圆弧 ARC".into(); return; }
            "P" | "PL" | "PLINE" => { self.set_tool(Tool2D::Polyline); self.last_status = "命令: 多段线 PLINE".into(); return; }
            "T" | "TEXT" => { self.set_tool(Tool2D::Text); self.last_status = "命令: 文字 TEXT".into(); return; }
            "D" | "DIM" => { self.set_tool(Tool2D::LinearDim); self.last_status = "命令: 线性标注 DIM".into(); return; }
            "M" | "MOVE" => { self.set_tool(Tool2D::Move); self.last_status = "命令: 移动 MOVE".into(); return; }
            "CO" | "CP" | "COPY" => { self.set_tool(Tool2D::Copy); self.last_status = "命令: 复制 COPY".into(); return; }
            "RO" | "ROT" | "ROTATE" => { self.set_tool(Tool2D::Rotate); self.last_status = "命令: 旋转 ROTATE".into(); return; }
            "O" | "OFF" | "OFFSET" => { self.set_tool(Tool2D::Offset); self.last_status = format!("命令: 偏移 OFFSET (距离 {:.1} mm)", self.offset_distance); return; }
            "F" | "FIT" | "Z" => { self.camera.fit_bounds(doc.bounds(), viewport_rect); self.last_status = "视图已适应全部图元".into(); return; }
            "ESC" => { self.cancel_current(doc); return; }
            _ => {}
        }

        // 1. 解析相对坐标 @dx,dy 或绝对坐标 x,y
        let (is_rel, coord_str) = if let Some(rest) = trimmed.strip_prefix('@') {
            (true, rest)
        } else {
            (false, trimmed)
        };
        if let Some((xs, ys)) = coord_str.split_once(',') {
            if let (Ok(x), Ok(y)) = (xs.trim().parse::<f64>(), ys.trim().parse::<f64>()) {
                let pt = if is_rel {
                    let base = self.draft_points.last().copied().unwrap_or([0.0, 0.0]);
                    [base[0] + x, base[1] + y]
                } else {
                    [x, y]
                };
                self.commit_point(doc, pt);
                return;
            }
        }

        // 2. 解析单数值（圆半径 / 沿光标方向定长线段 / 旋转角度 / 偏移距离）
        if let Ok(val) = trimmed.parse::<f64>() {
            match self.tool {
                Tool2D::Circle if self.draft_points.len() == 1 && val > 1e-4 => {
                    let c = self.draft_points[0];
                    self.commit_point(doc, [c[0] + val, c[1]]);
                    return;
                }
                Tool2D::Line | Tool2D::Polyline if !self.draft_points.is_empty() && val.abs() > 1e-4 => {
                    let base = *self.draft_points.last().unwrap();
                    let dx = self.cursor_world[0] - base[0];
                    let dy = self.cursor_world[1] - base[1];
                    let len = (dx * dx + dy * dy).sqrt();
                    let (ux, uy) = if len > 1e-6 { (dx / len, dy / len) } else { (1.0, 0.0) };
                    self.commit_point(doc, [base[0] + ux * val, base[1] + uy * val]);
                    return;
                }
                Tool2D::Rotate if !self.selected.is_empty() => {
                    let pivot = self.draft_points.first().copied().unwrap_or([0.0, 0.0]);
                    let ids: Vec<u64> = self.selected.iter().copied().collect();
                    let n = doc.rotate_entities(&ids, pivot, val.to_radians());
                    self.draft_points.clear();
                    self.tool = Tool2D::Select;
                    self.last_status = format!("已旋转 {n} 个图元 ({val:.1}°)");
                    return;
                }
                Tool2D::Offset if val > 1e-4 => {
                    self.offset_distance = val;
                    self.last_status = format!("偏移距离已设为 {val:.2} mm");
                    return;
                }
                _ => {}
            }
        }

        self.last_status = format!("未识别命令或参数: {trimmed}");
    }

    /// 渲染无限 2D 矢量画布并处理鼠标平移/缩放/捕捉/绘图/框选
    pub fn draw_canvas(&mut self, ui: &mut egui::Ui, doc: &mut Doc2D, p: &ThemePalette, en: bool) -> Rect {
        let rect = ui.available_rect_before_wrap();
        if self.needs_initial_fit && rect.width() > 50.0 && rect.height() > 50.0 {
            self.camera.fit_bounds(doc.bounds(), rect);
            self.needs_initial_fit = false;
        }

        let resp = ui.interact(rect, ui.id().with("zencad_2d_canvas"), Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        // 1. 背景与自适应工程网格
        painter.rect_filled(rect, 0.0, p.canvas_bg);
        let grid_step = if self.show_grid {
            draw_adaptive_grid(&painter, rect, &self.camera, p)
        } else {
            10.0
        };
        draw_origin_crosshair(&painter, rect, &self.camera, p);

        // 2. 滚轮以鼠标为中心缩放 + 中键/右键平移
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.1 {
                let mouse_pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
                let before = self.camera.screen_to_world(mouse_pos, rect);
                let factor = (scroll * 0.0022).exp().clamp(0.75, 1.35);
                self.camera.zoom = (self.camera.zoom * factor as f64).clamp(0.02, 400.0);
                let after = self.camera.screen_to_world(mouse_pos, rect);
                self.camera.center[0] += before[0] - after[0];
                self.camera.center[1] += before[1] - after[1];
            }
        }
        if resp.dragged_by(egui::PointerButton::Middle) || resp.dragged_by(egui::PointerButton::Secondary) {
            let d = resp.drag_delta();
            self.camera.center[0] -= (d.x as f64) / self.camera.zoom;
            self.camera.center[1] += (d.y as f64) / self.camera.zoom;
        }
        if resp.secondary_clicked() {
            self.cancel_current(doc);
        }

        // 3. 光标世界坐标与实时 OSNAP 捕捉
        if let Some(hp) = resp.hover_pos() {
            let raw_w = self.camera.screen_to_world(hp, rect);
            let snap_tol = (11.0 / self.camera.zoom).max(0.25);
            if self.osnap && self.tool != Tool2D::Select {
                self.active_snap = doc.snap_point(raw_w, snap_tol, Some(grid_step));
                self.cursor_world = self
                    .active_snap
                    .map(|s| s.pos)
                    .unwrap_or(raw_w);
            } else {
                self.active_snap = None;
                self.cursor_world = raw_w;
            }
            self.cursor_world = self.apply_ortho(self.cursor_world);
        } else {
            self.active_snap = None;
        }

        // 4. 左键点击与框选交互
        if self.tool == Tool2D::Select {
            if resp.drag_started_by(egui::PointerButton::Primary) {
                self.box_select_start = resp.interact_pointer_pos();
            }
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                if let (Some(s0), Some(s1)) = (self.box_select_start.take(), ui.input(|i| i.pointer.interact_pos())) {
                    if (s1 - s0).length() > 5.0 {
                        let crossing = s1.x < s0.x; // CAD 惯例：从右向左拖为绿色交叉框选
                        let w0 = self.camera.screen_to_world(s0, rect);
                        let w1 = self.camera.screen_to_world(s1, rect);
                        let hits = doc.box_select(w0, w1, crossing);
                        if !ui.input(|i| i.modifiers.shift) {
                            self.selected.clear();
                        }
                        self.selected.extend(hits);
                        self.last_status = format!("已选中 {} 个图元", self.selected.len());
                    }
                }
            }
            if resp.clicked_by(egui::PointerButton::Primary) {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let w = self.camera.screen_to_world(pos, rect);
                    let tol = (8.5 / self.camera.zoom).max(0.4);
                    let shift = ui.input(|i| i.modifiers.shift);
                    if let Some(id) = doc.hit_test(w, tol) {
                        if shift {
                            if !self.selected.remove(&id) {
                                self.selected.insert(id);
                            }
                        } else {
                            self.selected.clear();
                            self.selected.insert(id);
                        }
                    } else if !shift {
                        self.selected.clear();
                    }
                }
            }
        } else if resp.clicked_by(egui::PointerButton::Primary) {
            self.commit_point(doc, self.cursor_world);
        }

        // 5. 绘制全部可见 2D 矢量图元
        for ent in &doc.entities {
            if !doc.is_layer_visible(ent.layer_id) {
                continue;
            }
            let is_sel = self.selected.contains(&ent.id);
            let base_rgba = doc.effective_color(ent);
            let col = if is_sel {
                p.accent
            } else {
                adapt_entity_color(base_rgba, p.dark)
            };
            let stroke_w = if is_sel { 2.4 } else { 1.5 };
            let style = doc.effective_line_style(ent);
            draw_entity_2d(&painter, rect, &self.camera, ent, col, stroke_w, style);
        }

        // 6. 橡皮筋实时动态预览
        draw_rubberband_preview(&painter, rect, self, p);

        // 7. 框选矩形渲染
        if let (Some(s0), Some(s1)) = (self.box_select_start, ui.input(|i| i.pointer.hover_pos())) {
            let sel_rect = Rect::from_two_pos(s0, s1);
            let crossing = s1.x < s0.x;
            let (fill, stroke) = if crossing {
                (Color32::from_rgba_unmultiplied(16, 185, 129, 36), Stroke::new(1.2, p.success))
            } else {
                (Color32::from_rgba_unmultiplied(37, 99, 235, 36), Stroke::new(1.2, p.accent))
            };
            painter.rect_filled(sel_rect, 0.0, fill);
            painter.rect_stroke(sel_rect, 0.0, stroke, StrokeKind::Inside);
        }

        // 8. 实时 OSNAP 捕捉绿色标识
        if let Some(snap) = self.active_snap {
            draw_snap_marker(&painter, rect, &self.camera, snap);
        }

        // 9. 顶部轻量状态浮条
        let badge_text = if en {
            format!(
                "2D  |  Entities: {}  |  X: {:.1}  Y: {:.1}  |  Zoom: {:.0}%  |  {}{}",
                doc.entities.len(),
                self.cursor_world[0],
                self.cursor_world[1],
                self.camera.zoom * 33.3,
                if self.osnap { "OSNAP " } else { "" },
                if self.ortho { "ORTHO" } else { "" }
            )
        } else {
            format!(
                "2D 图纸  |  图元: {}  |  坐标 ({:.1}, {:.1}) mm  |  {}{}",
                doc.entities.len(),
                self.cursor_world[0],
                self.cursor_world[1],
                if self.osnap { "捕捉开 " } else { "捕捉关 " },
                if self.ortho { "正交开" } else { "自由角" }
            )
        };
        let badge_pos = Pos2::new(rect.min.x + 12.0, rect.min.y + 10.0);
        let galley = painter.layout_no_wrap(badge_text, FontId::monospace(11.5), p.text_secondary);
        let bg_rect = Rect::from_min_size(badge_pos, galley.size() + Vec2::new(16.0, 8.0));
        painter.rect_filled(
            bg_rect,
            egui::CornerRadius::same(6),
            if p.dark {
                Color32::from_rgba_unmultiplied(20, 25, 35, 218)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 224)
            },
        );
        painter.rect_stroke(bg_rect, egui::CornerRadius::same(6), Stroke::new(1.0, p.border_strong), StrokeKind::Inside);
        painter.galley(badge_pos + Vec2::new(8.0, 4.0), galley, p.text_secondary);

        rect
    }
}

fn adapt_entity_color(rgba: [u8; 4], dark: bool) -> Color32 {
    let luma = 0.299 * rgba[0] as f32 + 0.587 * rgba[1] as f32 + 0.114 * rgba[2] as f32;
    if !dark && luma > 205.0 {
        Color32::from_rgb(30, 41, 59)
    } else if dark && luma < 40.0 {
        Color32::from_rgb(226, 232, 240)
    } else {
        Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3])
    }
}

fn draw_adaptive_grid(painter: &egui::Painter, rect: Rect, cam: &Camera2D, p: &ThemePalette) -> f64 {
    let target_world = 42.0 / cam.zoom;
    let exp = target_world.log10().floor();
    let base = 10.0_f64.powf(exp);
    let step = if target_world / base > 5.0 {
        base * 5.0
    } else if target_world / base > 2.0 {
        base * 2.0
    } else {
        base
    };

    let tl = cam.screen_to_world(rect.min, rect);
    let br = cam.screen_to_world(rect.max, rect);
    let x0 = (tl[0].min(br[0]) / step).floor() as i64;
    let x1 = (tl[0].max(br[0]) / step).ceil() as i64;
    let y0 = (tl[1].min(br[1]) / step).floor() as i64;
    let y1 = (tl[1].max(br[1]) / step).ceil() as i64;

    if (x1 - x0) < 240 {
        for xi in x0..=x1 {
            let x = xi as f64 * step;
            let sx = cam.world_to_screen([x, 0.0], rect).x;
            let col = if xi % 5 == 0 { p.grid_major } else { p.grid_minor };
            painter.line_segment([Pos2::new(sx, rect.min.y), Pos2::new(sx, rect.max.y)], Stroke::new(1.0, col));
        }
    }
    if (y1 - y0) < 240 {
        for yi in y0..=y1 {
            let y = yi as f64 * step;
            let sy = cam.world_to_screen([0.0, y], rect).y;
            let col = if yi % 5 == 0 { p.grid_major } else { p.grid_minor };
            painter.line_segment([Pos2::new(rect.min.x, sy), Pos2::new(rect.max.x, sy)], Stroke::new(1.0, col));
        }
    }
    step
}

fn draw_origin_crosshair(painter: &egui::Painter, rect: Rect, cam: &Camera2D, p: &ThemePalette) {
    let o = cam.world_to_screen([0.0, 0.0], rect);
    let alpha = if p.dark { 150 } else { 140 };
    if o.y >= rect.min.y && o.y <= rect.max.y {
        painter.line_segment(
            [Pos2::new(rect.min.x, o.y), Pos2::new(rect.max.x, o.y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(239, 68, 68, alpha / 3)),
        );
    }
    if o.x >= rect.min.x && o.x <= rect.max.x {
        painter.line_segment(
            [Pos2::new(o.x, rect.min.y), Pos2::new(o.x, rect.max.y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(34, 197, 94, alpha / 3)),
        );
    }
    if rect.contains(o) {
        painter.line_segment([o, Pos2::new(o.x + 24.0, o.y)], Stroke::new(1.8, Color32::from_rgb(239, 68, 68)));
        painter.line_segment([o, Pos2::new(o.x, o.y - 24.0)], Stroke::new(1.8, Color32::from_rgb(34, 197, 94)));
        painter.circle_stroke(o, 3.0, Stroke::new(1.2, p.text_secondary));
    }
}

fn draw_styled_segment(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, style: LineStyle) {
    if style == LineStyle::Solid {
        painter.line_segment([a, b], stroke);
        return;
    }
    let delta = b - a;
    let total = delta.length();
    if total < 1.0 {
        return;
    }
    let dir = delta / total;
    let pattern: &[f32] = match style {
        LineStyle::Solid => &[1000.0, 0.0],
        LineStyle::Dashed => &[8.0, 5.0],
        LineStyle::Center => &[14.0, 4.0, 3.0, 4.0],
        LineStyle::Dotted => &[2.0, 4.0],
    };
    let mut dist = 0.0_f32;
    let mut idx = 0usize;
    while dist < total {
        let seg_len = pattern[idx % pattern.len()].min(total - dist);
        if idx % 2 == 0 && seg_len > 0.2 {
            painter.line_segment([a + dir * dist, a + dir * (dist + seg_len)], stroke);
        }
        dist += seg_len;
        idx += 1;
    }
}

fn draw_entity_2d(
    painter: &egui::Painter,
    rect: Rect,
    cam: &Camera2D,
    ent: &Entity2D,
    col: Color32,
    width: f32,
    style: LineStyle,
) {
    let stroke = Stroke::new(width, col);
    match &ent.kind {
        Entity2DKind::Line { p0, p1 } => {
            draw_styled_segment(
                painter,
                cam.world_to_screen(*p0, rect),
                cam.world_to_screen(*p1, rect),
                stroke,
                style,
            );
        }
        Entity2DKind::Circle { center, radius } => {
            let c = cam.world_to_screen(*center, rect);
            let r_px = (*radius * cam.zoom) as f32;
            if style == LineStyle::Solid {
                painter.circle_stroke(c, r_px, stroke);
            } else {
                let segs = 48usize;
                for i in 0..segs {
                    let a0 = TAU * (i as f64) / (segs as f64);
                    let a1 = TAU * ((i + 1) as f64) / (segs as f64);
                    let p0 = cam.world_to_screen([center[0] + radius * a0.cos(), center[1] + radius * a0.sin()], rect);
                    let p1 = cam.world_to_screen([center[0] + radius * a1.cos(), center[1] + radius * a1.sin()], rect);
                    draw_styled_segment(painter, p0, p1, stroke, style);
                }
            }
        }
        Entity2DKind::Arc { center, radius, start_angle, end_angle } => {
            let pts = sample_arc_points(*center, *radius, *start_angle, *end_angle, 36);
            for w in pts.windows(2) {
                draw_styled_segment(
                    painter,
                    cam.world_to_screen(w[0], rect),
                    cam.world_to_screen(w[1], rect),
                    stroke,
                    style,
                );
            }
        }
        Entity2DKind::Polyline { points, closed } => {
            for w in points.windows(2) {
                draw_styled_segment(
                    painter,
                    cam.world_to_screen(w[0], rect),
                    cam.world_to_screen(w[1], rect),
                    stroke,
                    style,
                );
            }
            if *closed && points.len() >= 3 {
                draw_styled_segment(
                    painter,
                    cam.world_to_screen(points[points.len() - 1], rect),
                    cam.world_to_screen(points[0], rect),
                    stroke,
                    style,
                );
            }
        }
        Entity2DKind::Text { pos, content, height, .. } => {
            let sp = cam.world_to_screen(*pos, rect);
            let px_h = ((*height * cam.zoom) as f32).clamp(9.0, 42.0);
            painter.text(sp, egui::Align2::LEFT_BOTTOM, content, FontId::proportional(px_h), col);
        }
        Entity2DKind::LinearDim { p1, p2, dim_line_pos, override_text } => {
            let (d1, d2, val) = linear_dim_geometry(*p1, *p2, *dim_line_pos);
            let s_p1 = cam.world_to_screen(*p1, rect);
            let s_p2 = cam.world_to_screen(*p2, rect);
            let s_d1 = cam.world_to_screen(d1, rect);
            let s_d2 = cam.world_to_screen(d2, rect);
            let thin = Stroke::new((width * 0.72).max(1.0), col);
            painter.line_segment([s_p1, s_d1], thin);
            painter.line_segment([s_p2, s_d2], thin);
            painter.line_segment([s_d1, s_d2], stroke);

            // 双向实心工程箭头
            let dir = (s_d2 - s_d1).normalized();
            if dir.length_sq() > 0.5 {
                let perp = Vec2::new(-dir.y, dir.x);
                let al = 7.5;
                let aw = 2.6;
                painter.add(egui::Shape::convex_polygon(
                    vec![s_d1, s_d1 + dir * al + perp * aw, s_d1 + dir * al - perp * aw],
                    col,
                    Stroke::NONE,
                ));
                painter.add(egui::Shape::convex_polygon(
                    vec![s_d2, s_d2 - dir * al + perp * aw, s_d2 - dir * al - perp * aw],
                    col,
                    Stroke::NONE,
                ));
            }
            let mid = Pos2::new(0.5 * (s_d1.x + s_d2.x), 0.5 * (s_d1.y + s_d2.y) - 9.0);
            let label = override_text.clone().unwrap_or_else(|| format!("{val:.1}"));
            painter.text(mid, egui::Align2::CENTER_CENTER, label, FontId::monospace(11.5), col);
        }
    }
}

fn draw_rubberband_preview(painter: &egui::Painter, rect: Rect, st: &Canvas2dState, p: &ThemePalette) {
    if st.draft_points.is_empty() {
        return;
    }
    let preview_stroke = Stroke::new(1.5, p.accent);
    let cur = st.cursor_world;
    let s_cur = st.camera.world_to_screen(cur, rect);

    match st.tool {
        Tool2D::Line => {
            let p0 = *st.draft_points.last().unwrap();
            let s0 = st.camera.world_to_screen(p0, rect);
            draw_styled_segment(painter, s0, s_cur, preview_stroke, LineStyle::Dashed);
            let len = dist2(p0, cur);
            painter.text(
                Pos2::new(0.5 * (s0.x + s_cur.x), 0.5 * (s0.y + s_cur.y) - 10.0),
                egui::Align2::CENTER_CENTER,
                format!("L = {len:.2} mm"),
                FontId::monospace(11.0),
                p.accent_text,
            );
        }
        Tool2D::Rect => {
            let p0 = st.draft_points[0];
            let s0 = st.camera.world_to_screen(p0, rect);
            let r = Rect::from_two_pos(s0, s_cur);
            painter.rect_stroke(r, 0.0, preview_stroke, StrokeKind::Middle);
            painter.text(
                Pos2::new(r.center().x, r.min.y - 10.0),
                egui::Align2::CENTER_CENTER,
                format!("{:.1} × {:.1}", (cur[0] - p0[0]).abs(), (cur[1] - p0[1]).abs()),
                FontId::monospace(11.0),
                p.accent_text,
            );
        }
        Tool2D::Circle => {
            let c = st.draft_points[0];
            let sc = st.camera.world_to_screen(c, rect);
            let r_w = dist2(c, cur);
            let r_px = (r_w * st.camera.zoom) as f32;
            painter.circle_stroke(sc, r_px, preview_stroke);
            draw_styled_segment(painter, sc, s_cur, Stroke::new(1.0, p.accent_border), LineStyle::Dashed);
            painter.text(
                Pos2::new(s_cur.x + 12.0, s_cur.y - 10.0),
                egui::Align2::LEFT_CENTER,
                format!("R={r_w:.2} (Ø{:.2})", r_w * 2.0),
                FontId::monospace(11.0),
                p.accent_text,
            );
        }
        Tool2D::Arc => {
            let c = st.draft_points[0];
            let sc = st.camera.world_to_screen(c, rect);
            if st.draft_points.len() == 1 {
                let r_px = (dist2(c, cur) * st.camera.zoom) as f32;
                painter.circle_stroke(sc, r_px, Stroke::new(1.0, p.accent_border));
                draw_styled_segment(painter, sc, s_cur, preview_stroke, LineStyle::Dashed);
            } else {
                let p_s = st.draft_points[1];
                let r = dist2(c, p_s);
                let sa = normalize_angle((p_s[1] - c[1]).atan2(p_s[0] - c[0]));
                let ea = normalize_angle((cur[1] - c[1]).atan2(cur[0] - c[0]));
                let pts = sample_arc_points(c, r, sa, ea, 32);
                for w in pts.windows(2) {
                    painter.line_segment(
                        [st.camera.world_to_screen(w[0], rect), st.camera.world_to_screen(w[1], rect)],
                        preview_stroke,
                    );
                }
            }
        }
        Tool2D::Polyline => {
            for w in st.draft_points.windows(2) {
                painter.line_segment(
                    [st.camera.world_to_screen(w[0], rect), st.camera.world_to_screen(w[1], rect)],
                    preview_stroke,
                );
            }
            let last = st.camera.world_to_screen(*st.draft_points.last().unwrap(), rect);
            draw_styled_segment(painter, last, s_cur, preview_stroke, LineStyle::Dashed);
        }
        Tool2D::LinearDim => {
            let s0 = st.camera.world_to_screen(st.draft_points[0], rect);
            if st.draft_points.len() == 1 {
                draw_styled_segment(painter, s0, s_cur, preview_stroke, LineStyle::Dashed);
            } else {
                let preview_ent = Entity2D {
                    id: 0,
                    layer_id: 3,
                    color_override: None,
                    kind: Entity2DKind::LinearDim {
                        p1: st.draft_points[0],
                        p2: st.draft_points[1],
                        dim_line_pos: cur,
                        override_text: None,
                    },
                };
                draw_entity_2d(painter, rect, &st.camera, &preview_ent, p.accent, 1.4, LineStyle::Solid);
            }
        }
        Tool2D::Move | Tool2D::Copy | Tool2D::Rotate => {
            let base = st.camera.world_to_screen(st.draft_points[0], rect);
            draw_styled_segment(painter, base, s_cur, preview_stroke, LineStyle::Dashed);
        }
        _ => {}
    }
}

fn draw_snap_marker(painter: &egui::Painter, rect: Rect, cam: &Camera2D, snap: SnapResult2D) {
    let sp = cam.world_to_screen(snap.pos, rect);
    let col = Color32::from_rgb(16, 185, 129);
    let stroke = Stroke::new(1.8, col);
    match snap.kind {
        SnapKind2D::Endpoint => {
            painter.rect_stroke(Rect::from_center_size(sp, Vec2::splat(10.0)), 1.0, stroke, StrokeKind::Middle);
        }
        SnapKind2D::Midpoint => {
            let pts = vec![
                Pos2::new(sp.x, sp.y - 6.0),
                Pos2::new(sp.x + 5.5, sp.y + 4.5),
                Pos2::new(sp.x - 5.5, sp.y + 4.5),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        SnapKind2D::Center => {
            painter.circle_stroke(sp, 5.5, stroke);
            painter.circle_filled(sp, 1.8, col);
        }
        SnapKind2D::Quadrant => {
            let pts = vec![
                Pos2::new(sp.x, sp.y - 6.0),
                Pos2::new(sp.x + 6.0, sp.y),
                Pos2::new(sp.x, sp.y + 6.0),
                Pos2::new(sp.x - 6.0, sp.y),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        SnapKind2D::Grid => {
            painter.line_segment([Pos2::new(sp.x - 4.0, sp.y), Pos2::new(sp.x + 4.0, sp.y)], stroke);
            painter.line_segment([Pos2::new(sp.x, sp.y - 4.0), Pos2::new(sp.x, sp.y + 4.0)], stroke);
        }
    }
    painter.text(
        Pos2::new(sp.x + 10.0, sp.y - 10.0),
        egui::Align2::LEFT_CENTER,
        snap.kind.label(),
        FontId::proportional(10.5),
        col,
    );
}
