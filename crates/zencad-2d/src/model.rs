//! ZenCAD 2D 核心可编辑数据模型、几何编辑操作、OSNAP 捕捉与闭合轮廓提取器。

use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use serde::{Deserialize, Serialize};

pub const MAX_UNDO_STEPS: usize = 100;

/// 线型样式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Center,
    Dotted,
}

impl LineStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "实线",
            Self::Dashed => "虚线",
            Self::Center => "中心线",
            Self::Dotted => "点线",
        }
    }

    pub fn dxf_name(self) -> &'static str {
        match self {
            Self::Solid => "Continuous",
            Self::Dashed => "DASHED",
            Self::Center => "CENTER",
            Self::Dotted => "DOT",
        }
    }
}

/// 2D 图层定义
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer2D {
    pub id: u32,
    pub name: String,
    pub color: [u8; 4],
    pub visible: bool,
    pub locked: bool,
    pub line_type: LineStyle,
}

/// 2D 可编辑矢量图元类型
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Entity2DKind {
    Line {
        p0: [f64; 2],
        p1: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        radius: f64,
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        /// 起始角（弧度，逆时针）
        start_angle: f64,
        /// 终止角（弧度，逆时针）
        end_angle: f64,
    },
    Polyline {
        points: Vec<[f64; 2]>,
        closed: bool,
    },
    Text {
        pos: [f64; 2],
        content: String,
        height: f64,
        rotation: f64,
    },
    LinearDim {
        p1: [f64; 2],
        p2: [f64; 2],
        dim_line_pos: [f64; 2],
        override_text: Option<String>,
    },
}

/// 单个 2D 图元对象
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity2D {
    pub id: u64,
    pub layer_id: u32,
    pub color_override: Option<[u8; 4]>,
    pub kind: Entity2DKind,
}

impl Entity2D {
    pub fn kind_name(&self) -> &'static str {
        match &self.kind {
            Entity2DKind::Line { .. } => "直线",
            Entity2DKind::Circle { .. } => "圆",
            Entity2DKind::Arc { .. } => "圆弧",
            Entity2DKind::Polyline { closed: true, .. } => "闭合多段线",
            Entity2DKind::Polyline { closed: false, .. } => "多段线",
            Entity2DKind::Text { .. } => "文字",
            Entity2DKind::LinearDim { .. } => "线性标注",
        }
    }

    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        match &self.kind {
            Entity2DKind::Line { p0, p1 } => (
                [p0[0].min(p1[0]), p0[1].min(p1[1])],
                [p0[0].max(p1[0]), p0[1].max(p1[1])],
            ),
            Entity2DKind::Circle { center, radius } => {
                let r = radius.abs();
                ([center[0] - r, center[1] - r], [center[0] + r, center[1] + r])
            }
            Entity2DKind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let pts = sample_arc_points(*center, *radius, *start_angle, *end_angle, 24);
                points_bounds(&pts)
            }
            Entity2DKind::Polyline { points, .. } => points_bounds(points),
            Entity2DKind::Text {
                pos,
                content,
                height,
                ..
            } => {
                let h = height.max(1.0);
                let w = (content.chars().count().max(1) as f64) * h * 0.7;
                ([pos[0], pos[1]], [pos[0] + w, pos[1] + h * 1.2])
            }
            Entity2DKind::LinearDim {
                p1,
                p2,
                dim_line_pos,
                ..
            } => points_bounds(&[*p1, *p2, *dim_line_pos]),
        }
    }

    /// 精确点到图元的最短世界距离
    pub fn distance_to_point(&self, pt: [f64; 2]) -> f64 {
        match &self.kind {
            Entity2DKind::Line { p0, p1 } => dist_point_to_segment(pt, *p0, *p1),
            Entity2DKind::Circle { center, radius } => (dist2(pt, *center) - radius.abs()).abs(),
            Entity2DKind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let pts = sample_arc_points(*center, *radius, *start_angle, *end_angle, 32);
                dist_point_to_polyline(pt, &pts, false)
            }
            Entity2DKind::Polyline { points, closed } => dist_point_to_polyline(pt, points, *closed),
            Entity2DKind::Text {
                pos,
                content,
                height,
                ..
            } => {
                let h = height.max(1.0);
                let w = (content.chars().count().max(1) as f64) * h * 0.7;
                let cx = pt[0].clamp(pos[0], pos[0] + w);
                let cy = pt[1].clamp(pos[1], pos[1] + h * 1.1);
                dist2(pt, [cx, cy])
            }
            Entity2DKind::LinearDim {
                p1,
                p2,
                dim_line_pos,
                ..
            } => {
                let (d1, d2, _) = linear_dim_geometry(*p1, *p2, *dim_line_pos);
                let a = dist_point_to_segment(pt, d1, d2);
                let b = dist_point_to_segment(pt, *p1, d1);
                let c = dist_point_to_segment(pt, *p2, d2);
                a.min(b).min(c)
            }
        }
    }

    /// 枚举当前图元提供的所有 OSNAP 几何捕捉特征点
    pub fn snap_points(&self, out: &mut Vec<SnapResult2D>) {
        match &self.kind {
            Entity2DKind::Line { p0, p1 } => {
                out.push(SnapResult2D { pos: *p0, kind: SnapKind2D::Endpoint });
                out.push(SnapResult2D { pos: *p1, kind: SnapKind2D::Endpoint });
                out.push(SnapResult2D {
                    pos: [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1])],
                    kind: SnapKind2D::Midpoint,
                });
            }
            Entity2DKind::Circle { center, radius } => {
                let r = radius.abs();
                out.push(SnapResult2D { pos: *center, kind: SnapKind2D::Center });
                for q in [
                    [center[0] + r, center[1]],
                    [center[0] - r, center[1]],
                    [center[0], center[1] + r],
                    [center[0], center[1] - r],
                ] {
                    out.push(SnapResult2D { pos: q, kind: SnapKind2D::Quadrant });
                }
            }
            Entity2DKind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let r = radius.abs();
                out.push(SnapResult2D { pos: *center, kind: SnapKind2D::Center });
                let p_start = [
                    center[0] + r * start_angle.cos(),
                    center[1] + r * start_angle.sin(),
                ];
                let p_end = [
                    center[0] + r * end_angle.cos(),
                    center[1] + r * end_angle.sin(),
                ];
                let mid_ang = *start_angle + arc_sweep_ccw(*start_angle, *end_angle) * 0.5;
                let p_mid = [center[0] + r * mid_ang.cos(), center[1] + r * mid_ang.sin()];
                out.push(SnapResult2D { pos: p_start, kind: SnapKind2D::Endpoint });
                out.push(SnapResult2D { pos: p_end, kind: SnapKind2D::Endpoint });
                out.push(SnapResult2D { pos: p_mid, kind: SnapKind2D::Midpoint });
            }
            Entity2DKind::Polyline { points, closed } => {
                for &p in points {
                    out.push(SnapResult2D { pos: p, kind: SnapKind2D::Endpoint });
                }
                for w in points.windows(2) {
                    out.push(SnapResult2D {
                        pos: [0.5 * (w[0][0] + w[1][0]), 0.5 * (w[0][1] + w[1][1])],
                        kind: SnapKind2D::Midpoint,
                    });
                }
                if *closed && points.len() >= 3 {
                    let a = points[points.len() - 1];
                    let b = points[0];
                    out.push(SnapResult2D {
                        pos: [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])],
                        kind: SnapKind2D::Midpoint,
                    });
                }
            }
            Entity2DKind::Text { pos, .. } => {
                out.push(SnapResult2D { pos: *pos, kind: SnapKind2D::Endpoint });
            }
            Entity2DKind::LinearDim { p1, p2, .. } => {
                out.push(SnapResult2D { pos: *p1, kind: SnapKind2D::Endpoint });
                out.push(SnapResult2D { pos: *p2, kind: SnapKind2D::Endpoint });
            }
        }
    }

    pub fn translate(&mut self, dx: f64, dy: f64) {
        match &mut self.kind {
            Entity2DKind::Line { p0, p1 } => {
                p0[0] += dx; p0[1] += dy;
                p1[0] += dx; p1[1] += dy;
            }
            Entity2DKind::Circle { center, .. } | Entity2DKind::Arc { center, .. } => {
                center[0] += dx; center[1] += dy;
            }
            Entity2DKind::Polyline { points, .. } => {
                for p in points {
                    p[0] += dx; p[1] += dy;
                }
            }
            Entity2DKind::Text { pos, .. } => {
                pos[0] += dx; pos[1] += dy;
            }
            Entity2DKind::LinearDim { p1, p2, dim_line_pos, .. } => {
                p1[0] += dx; p1[1] += dy;
                p2[0] += dx; p2[1] += dy;
                dim_line_pos[0] += dx; dim_line_pos[1] += dy;
            }
        }
    }

    pub fn rotate(&mut self, pivot: [f64; 2], angle_rad: f64) {
        let rot_pt = |p: &mut [f64; 2]| {
            let x = p[0] - pivot[0];
            let y = p[1] - pivot[1];
            let c = angle_rad.cos();
            let s = angle_rad.sin();
            p[0] = pivot[0] + x * c - y * s;
            p[1] = pivot[1] + x * s + y * c;
        };
        match &mut self.kind {
            Entity2DKind::Line { p0, p1 } => {
                rot_pt(p0);
                rot_pt(p1);
            }
            Entity2DKind::Circle { center, .. } => rot_pt(center),
            Entity2DKind::Arc { center, start_angle, end_angle, .. } => {
                rot_pt(center);
                *start_angle = normalize_angle(*start_angle + angle_rad);
                *end_angle = normalize_angle(*end_angle + angle_rad);
            }
            Entity2DKind::Polyline { points, .. } => {
                for p in points {
                    rot_pt(p);
                }
            }
            Entity2DKind::Text { pos, rotation, .. } => {
                rot_pt(pos);
                *rotation = normalize_angle(*rotation + angle_rad);
            }
            Entity2DKind::LinearDim { p1, p2, dim_line_pos, .. } => {
                rot_pt(p1);
                rot_pt(p2);
                rot_pt(dim_line_pos);
            }
        }
    }

    pub fn mirror(&mut self, a: [f64; 2], b: [f64; 2]) {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len2 = dx * dx + dy * dy;
        if len2 < 1e-12 {
            return;
        }
        let ux = dx / len2.sqrt();
        let uy = dy / len2.sqrt();
        let axis_ang = uy.atan2(ux);
        let mir_pt = |p: &mut [f64; 2]| {
            let vx = p[0] - a[0];
            let vy = p[1] - a[1];
            let proj = vx * ux + vy * uy;
            let foot_x = a[0] + proj * ux;
            let foot_y = a[1] + proj * uy;
            p[0] = 2.0 * foot_x - p[0];
            p[1] = 2.0 * foot_y - p[1];
        };
        match &mut self.kind {
            Entity2DKind::Line { p0, p1 } => {
                mir_pt(p0);
                mir_pt(p1);
            }
            Entity2DKind::Circle { center, .. } => mir_pt(center),
            Entity2DKind::Arc { center, start_angle, end_angle, .. } => {
                mir_pt(center);
                // 镜像反转圆弧旋向，交换起止角以保持逆时针表达
                let new_end = normalize_angle(2.0 * axis_ang - *start_angle);
                let new_start = normalize_angle(2.0 * axis_ang - *end_angle);
                *start_angle = new_start;
                *end_angle = new_end;
            }
            Entity2DKind::Polyline { points, .. } => {
                for p in points {
                    mir_pt(p);
                }
            }
            Entity2DKind::Text { pos, .. } => mir_pt(pos),
            Entity2DKind::LinearDim { p1, p2, dim_line_pos, .. } => {
                mir_pt(p1);
                mir_pt(p2);
                mir_pt(dim_line_pos);
            }
        }
    }

    pub fn scale(&mut self, pivot: [f64; 2], factor: f64) {
        if !factor.is_finite() || factor.abs() < 1e-6 {
            return;
        }
        let f = factor.abs();
        let sc = |p: &mut [f64; 2]| {
            p[0] = pivot[0] + (p[0] - pivot[0]) * f;
            p[1] = pivot[1] + (p[1] - pivot[1]) * f;
        };
        match &mut self.kind {
            Entity2DKind::Line { p0, p1 } => {
                sc(p0);
                sc(p1);
            }
            Entity2DKind::Circle { center, radius } => {
                sc(center);
                *radius = (*radius * f).max(1e-4);
            }
            Entity2DKind::Arc { center, radius, .. } => {
                sc(center);
                *radius = (*radius * f).max(1e-4);
            }
            Entity2DKind::Polyline { points, .. } => {
                for p in points {
                    sc(p);
                }
            }
            Entity2DKind::Text { pos, height, .. } => {
                sc(pos);
                *height = (*height * f).max(0.5);
            }
            Entity2DKind::LinearDim { p1, p2, dim_line_pos, .. } => {
                sc(p1);
                sc(p2);
                sc(dim_line_pos);
            }
        }
    }
}

/// OSNAP 捕捉类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapKind2D {
    Endpoint,
    Midpoint,
    Center,
    Quadrant,
    Grid,
}

impl SnapKind2D {
    pub fn label(self) -> &'static str {
        match self {
            Self::Endpoint => "端点",
            Self::Midpoint => "中点",
            Self::Center => "圆心",
            Self::Quadrant => "象限点",
            Self::Grid => "网格",
        }
    }
}

/// OSNAP 捕捉结果
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapResult2D {
    pub pos: [f64; 2],
    pub kind: SnapKind2D,
}

/// 供 3D 拉伸使用的标准化闭合轮廓（外环 CCW，内孔 CW）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClosedProfile2D {
    pub outer: Vec<[f64; 2]>,
    pub holes: Vec<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Doc2DSnapshot {
    layers: Vec<Layer2D>,
    entities: Vec<Entity2D>,
    next_entity_id: u64,
    next_layer_id: u32,
}

/// ZenCAD 2D 工程图纸文档（支持无 BOM UTF-8 JSON 序列化、完整图层与 Undo/Redo 栈）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc2D {
    pub title: String,
    pub layers: Vec<Layer2D>,
    pub entities: Vec<Entity2D>,
    pub next_entity_id: u64,
    pub next_layer_id: u32,
    #[serde(skip)]
    undo_stack: Vec<Doc2DSnapshot>,
    #[serde(skip)]
    redo_stack: Vec<Doc2DSnapshot>,
}

impl Default for Doc2D {
    fn default() -> Self {
        Self::new("未命名 2D 图纸")
    }
}

impl Doc2D {
    pub fn new(title: impl Into<String>) -> Self {
        let layers = vec![
            Layer2D {
                id: 0,
                name: "0".to_string(),
                color: [226, 232, 240, 255],
                visible: true,
                locked: false,
                line_type: LineStyle::Solid,
            },
            Layer2D {
                id: 1,
                name: "轮廓层".to_string(),
                color: [59, 130, 246, 255],
                visible: true,
                locked: false,
                line_type: LineStyle::Solid,
            },
            Layer2D {
                id: 2,
                name: "中心线".to_string(),
                color: [239, 68, 68, 255],
                visible: true,
                locked: false,
                line_type: LineStyle::Center,
            },
            Layer2D {
                id: 3,
                name: "标注层".to_string(),
                color: [16, 185, 129, 255],
                visible: true,
                locked: false,
                line_type: LineStyle::Solid,
            },
        ];
        Self {
            title: title.into(),
            layers,
            entities: Vec::new(),
            next_entity_id: 1,
            next_layer_id: 4,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// 开箱即用的机械法兰盘演示图纸（120×120 倒角外框 + Ø38 中心通孔 + 4×Ø12 均布螺栓孔 + 中心线 + 线性标注）
    pub fn demo_flange() -> Self {
        let mut doc = Self::new("机械法兰底座.zencad");
        // 外轮廓：120×120 带 12mm 四角倒角闭合多段线
        let h = 60.0;
        let c = 12.0;
        doc.push_entity_raw(
            1,
            None,
            Entity2DKind::Polyline {
                points: vec![
                    [-h + c, -h],
                    [h - c, -h],
                    [h, -h + c],
                    [h, h - c],
                    [h - c, h],
                    [-h + c, h],
                    [-h, h - c],
                    [-h, -h + c],
                ],
                closed: true,
            },
        );
        // 中心主轴通孔 Ø38 (R=19)
        doc.push_entity_raw(
            1,
            None,
            Entity2DKind::Circle {
                center: [0.0, 0.0],
                radius: 19.0,
            },
        );
        // 4 个均布 M12 螺栓孔 (位置 ±40, ±40, R=6)
        for &(bx, by) in &[(-40.0, -40.0), (40.0, -40.0), (40.0, 40.0), (-40.0, 40.0)] {
            doc.push_entity_raw(
                1,
                None,
                Entity2DKind::Circle {
                    center: [bx, by],
                    radius: 6.0,
                },
            );
        }
        // 中心线十字
        doc.push_entity_raw(
            2,
            None,
            Entity2DKind::Line {
                p0: [-72.0, 0.0],
                p1: [72.0, 0.0],
            },
        );
        doc.push_entity_raw(
            2,
            None,
            Entity2DKind::Line {
                p0: [0.0, -72.0],
                p1: [0.0, 72.0],
            },
        );
        // 线性标注与技术注释
        doc.push_entity_raw(
            3,
            None,
            Entity2DKind::LinearDim {
                p1: [-60.0, -60.0],
                p2: [60.0, -60.0],
                dim_line_pos: [0.0, -82.0],
                override_text: None,
            },
        );
        doc.push_entity_raw(
            3,
            None,
            Entity2DKind::LinearDim {
                p1: [60.0, -60.0],
                p2: [60.0, 60.0],
                dim_line_pos: [84.0, 0.0],
                override_text: None,
            },
        );
        doc.push_entity_raw(
            3,
            None,
            Entity2DKind::LinearDim {
                p1: [-40.0, 40.0],
                p2: [40.0, 40.0],
                dim_line_pos: [0.0, 78.0],
                override_text: Some("孔距 80.0".to_string()),
            },
        );
        doc.push_entity_raw(
            3,
            None,
            Entity2DKind::Text {
                pos: [-58.0, -100.0],
                content: "法兰底座 120×120  中心孔 Ø38  4-Ø12 通孔".to_string(),
                height: 5.5,
                rotation: 0.0,
            },
        );
        doc
    }

    fn snapshot(&self) -> Doc2DSnapshot {
        Doc2DSnapshot {
            layers: self.layers.clone(),
            entities: self.entities.clone(),
            next_entity_id: self.next_entity_id,
            next_layer_id: self.next_layer_id,
        }
    }

    fn restore(&mut self, snap: Doc2DSnapshot) {
        self.layers = snap.layers;
        self.entities = snap.entities;
        self.next_entity_id = snap.next_entity_id;
        self.next_layer_id = snap.next_layer_id;
    }

    pub fn push_undo(&mut self) {
        let snap = self.snapshot();
        self.undo_stack.push(snap);
        if self.undo_stack.len() > MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let cur = self.snapshot();
        self.redo_stack.push(cur);
        self.restore(prev);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let cur = self.snapshot();
        self.undo_stack.push(cur);
        self.restore(next);
        true
    }

    pub fn layer_by_id(&self, id: u32) -> Option<&Layer2D> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_by_id_mut(&mut self, id: u32) -> Option<&mut Layer2D> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    pub fn is_layer_visible(&self, layer_id: u32) -> bool {
        self.layer_by_id(layer_id).map(|l| l.visible).unwrap_or(true)
    }

    pub fn is_layer_locked(&self, layer_id: u32) -> bool {
        self.layer_by_id(layer_id).map(|l| l.locked).unwrap_or(false)
    }

    pub fn ensure_layer(
        &mut self,
        name: &str,
        color: [u8; 4],
        line_type: LineStyle,
    ) -> u32 {
        if let Some(existing) = self
            .layers
            .iter()
            .find(|l| l.name.eq_ignore_ascii_case(name))
        {
            return existing.id;
        }
        let id = self.next_layer_id;
        self.next_layer_id += 1;
        self.layers.push(Layer2D {
            id,
            name: name.to_string(),
            color,
            visible: true,
            locked: false,
            line_type,
        });
        id
    }

    pub fn add_layer(&mut self, name: impl Into<String>, color: [u8; 4], line_type: LineStyle) -> u32 {
        self.push_undo();
        let id = self.next_layer_id;
        self.next_layer_id += 1;
        self.layers.push(Layer2D {
            id,
            name: name.into(),
            color,
            visible: true,
            locked: false,
            line_type,
        });
        id
    }

    pub(crate) fn push_entity_raw(
        &mut self,
        layer_id: u32,
        color_override: Option<[u8; 4]>,
        kind: Entity2DKind,
    ) -> u64 {
        let id = self.next_entity_id;
        self.next_entity_id += 1;
        self.entities.push(Entity2D {
            id,
            layer_id,
            color_override,
            kind,
        });
        id
    }

    pub fn add_entity(&mut self, layer_id: u32, kind: Entity2DKind) -> u64 {
        self.push_undo();
        self.push_entity_raw(layer_id, None, kind)
    }

    pub fn add_entity_with_color(
        &mut self,
        layer_id: u32,
        color_override: Option<[u8; 4]>,
        kind: Entity2DKind,
    ) -> u64 {
        self.push_undo();
        self.push_entity_raw(layer_id, color_override, kind)
    }

    pub fn get_entity(&self, id: u64) -> Option<&Entity2D> {
        self.entities.iter().find(|e| e.id == id)
    }

    pub fn replace_entity(&mut self, updated: Entity2D) -> bool {
        if let Some(pos) = self.entities.iter().position(|e| e.id == updated.id) {
            if self.is_layer_locked(self.entities[pos].layer_id) {
                return false;
            }
            self.push_undo();
            self.entities[pos] = updated;
            true
        } else {
            false
        }
    }

    pub fn remove_entities(&mut self, ids: &[u64]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        let removable: HashSet<u64> = self
            .entities
            .iter()
            .filter(|e| set.contains(&e.id) && !self.is_layer_locked(e.layer_id))
            .map(|e| e.id)
            .collect();
        if removable.is_empty() {
            return 0;
        }
        self.push_undo();
        let before = self.entities.len();
        self.entities.retain(|e| !removable.contains(&e.id));
        before - self.entities.len()
    }

    pub fn move_entities(&mut self, ids: &[u64], dx: f64, dy: f64) -> usize {
        if ids.is_empty() || (dx.abs() < 1e-12 && dy.abs() < 1e-12) {
            return 0;
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        let locked: HashSet<u32> = self
            .layers
            .iter()
            .filter(|l| l.locked)
            .map(|l| l.id)
            .collect();
        if !self
            .entities
            .iter()
            .any(|e| set.contains(&e.id) && !locked.contains(&e.layer_id))
        {
            return 0;
        }
        self.push_undo();
        let mut moved = 0;
        for e in &mut self.entities {
            if set.contains(&e.id) && !locked.contains(&e.layer_id) {
                e.translate(dx, dy);
                moved += 1;
            }
        }
        moved
    }

    pub fn copy_entities(&mut self, ids: &[u64], dx: f64, dy: f64) -> Vec<u64> {
        if ids.is_empty() {
            return Vec::new();
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        let clones: Vec<Entity2D> = self
            .entities
            .iter()
            .filter(|e| set.contains(&e.id))
            .cloned()
            .collect();
        if clones.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let mut new_ids = Vec::with_capacity(clones.len());
        for mut e in clones {
            e.translate(dx, dy);
            let nid = self.next_entity_id;
            self.next_entity_id += 1;
            e.id = nid;
            self.entities.push(e);
            new_ids.push(nid);
        }
        new_ids
    }

    pub fn rotate_entities(&mut self, ids: &[u64], pivot: [f64; 2], angle_rad: f64) -> usize {
        if ids.is_empty() || angle_rad.abs() < 1e-12 {
            return 0;
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        let locked: HashSet<u32> = self
            .layers
            .iter()
            .filter(|l| l.locked)
            .map(|l| l.id)
            .collect();
        if !self
            .entities
            .iter()
            .any(|e| set.contains(&e.id) && !locked.contains(&e.layer_id))
        {
            return 0;
        }
        self.push_undo();
        let mut count = 0;
        for e in &mut self.entities {
            if set.contains(&e.id) && !locked.contains(&e.layer_id) {
                e.rotate(pivot, angle_rad);
                count += 1;
            }
        }
        count
    }

    pub fn mirror_entities(
        &mut self,
        ids: &[u64],
        a: [f64; 2],
        b: [f64; 2],
        keep_source: bool,
    ) -> Vec<u64> {
        if ids.is_empty() || dist2(a, b) < 1e-9 {
            return Vec::new();
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        let locked: HashSet<u32> = self
            .layers
            .iter()
            .filter(|l| l.locked)
            .map(|l| l.id)
            .collect();
        if keep_source {
            let clones: Vec<Entity2D> = self
                .entities
                .iter()
                .filter(|e| set.contains(&e.id))
                .cloned()
                .collect();
            if clones.is_empty() {
                return Vec::new();
            }
            self.push_undo();
            let mut out = Vec::with_capacity(clones.len());
            for mut e in clones {
                e.mirror(a, b);
                let nid = self.next_entity_id;
                self.next_entity_id += 1;
                e.id = nid;
                self.entities.push(e);
                out.push(nid);
            }
            out
        } else {
            if !self
                .entities
                .iter()
                .any(|e| set.contains(&e.id) && !locked.contains(&e.layer_id))
            {
                return Vec::new();
            }
            self.push_undo();
            let mut out = Vec::new();
            for e in &mut self.entities {
                if set.contains(&e.id) && !locked.contains(&e.layer_id) {
                    e.mirror(a, b);
                    out.push(e.id);
                }
            }
            out
        }
    }

    pub fn scale_entities(&mut self, ids: &[u64], pivot: [f64; 2], factor: f64) -> usize {
        if ids.is_empty() || !factor.is_finite() || factor.abs() < 1e-6 {
            return 0;
        }
        let set: HashSet<u64> = ids.iter().copied().collect();
        let locked: HashSet<u32> = self
            .layers
            .iter()
            .filter(|l| l.locked)
            .map(|l| l.id)
            .collect();
        if !self
            .entities
            .iter()
            .any(|e| set.contains(&e.id) && !locked.contains(&e.layer_id))
        {
            return 0;
        }
        self.push_undo();
        let mut count = 0;
        for e in &mut self.entities {
            if set.contains(&e.id) && !locked.contains(&e.layer_id) {
                e.scale(pivot, factor);
                count += 1;
            }
        }
        count
    }

    /// 专业 CAD 偏移命令：支持直线平行偏移、圆/圆弧同心偏移、闭合/开放多段线等距偏移。
    pub fn offset_entity(&mut self, id: u64, dist: f64, side_pt: [f64; 2]) -> Option<u64> {
        let d = dist.abs();
        if !d.is_finite() || d < 1e-6 {
            return None;
        }
        let src = self.get_entity(id)?.clone();
        let new_kind = match &src.kind {
            Entity2DKind::Line { p0, p1 } => {
                let dx = p1[0] - p0[0];
                let dy = p1[1] - p0[1];
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1e-9 {
                    return None;
                }
                let nx = -dy / len;
                let ny = dx / len;
                let side = (side_pt[0] - p0[0]) * nx + (side_pt[1] - p0[1]) * ny;
                let sign = if side >= 0.0 { 1.0 } else { -1.0 };
                Entity2DKind::Line {
                    p0: [p0[0] + nx * d * sign, p0[1] + ny * d * sign],
                    p1: [p1[0] + nx * d * sign, p1[1] + ny * d * sign],
                }
            }
            Entity2DKind::Circle { center, radius } => {
                let outward = dist2(side_pt, *center) >= *radius;
                let new_r = if outward { radius + d } else { radius - d };
                if new_r <= 1e-4 {
                    return None;
                }
                Entity2DKind::Circle {
                    center: *center,
                    radius: new_r,
                }
            }
            Entity2DKind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let outward = dist2(side_pt, *center) >= *radius;
                let new_r = if outward { radius + d } else { radius - d };
                if new_r <= 1e-4 {
                    return None;
                }
                Entity2DKind::Arc {
                    center: *center,
                    radius: new_r,
                    start_angle: *start_angle,
                    end_angle: *end_angle,
                }
            }
            Entity2DKind::Polyline { points, closed } => {
                let offset_pts = offset_polyline_points(points, *closed, d, side_pt)?;
                Entity2DKind::Polyline {
                    points: offset_pts,
                    closed: *closed,
                }
            }
            _ => return None,
        };

        self.push_undo();
        let nid = self.push_entity_raw(src.layer_id, src.color_override, new_kind);
        Some(nid)
    }

    /// OSNAP 高精度几何捕捉（优先捕捉端点/中点/圆心/象限点，未命中时按需吸附网格）
    pub fn snap_point(
        &self,
        world_pos: [f64; 2],
        tol: f64,
        grid_step: Option<f64>,
    ) -> Option<SnapResult2D> {
        let mut best: Option<(f64, SnapResult2D)> = None;
        let mut buf = Vec::with_capacity(16);
        for ent in &self.entities {
            if !self.is_layer_visible(ent.layer_id) {
                continue;
            }
            buf.clear();
            ent.snap_points(&mut buf);
            for s in &buf {
                let d = dist2(world_pos, s.pos);
                if d <= tol {
                    let priority_bias = match s.kind {
                        SnapKind2D::Endpoint | SnapKind2D::Center => 0.92,
                        SnapKind2D::Midpoint => 0.96,
                        SnapKind2D::Quadrant => 1.0,
                        SnapKind2D::Grid => 1.2,
                    };
                    let score = d * priority_bias;
                    if best.map(|(bd, _)| score < bd).unwrap_or(true) {
                        best = Some((score, *s));
                    }
                }
            }
        }
        if let Some((_, snap)) = best {
            return Some(snap);
        }
        if let Some(step) = grid_step {
            if step > 1e-6 {
                let gx = (world_pos[0] / step).round() * step;
                let gy = (world_pos[1] / step).round() * step;
                if dist2(world_pos, [gx, gy]) <= tol {
                    return Some(SnapResult2D {
                        pos: [gx, gy],
                        kind: SnapKind2D::Grid,
                    });
                }
            }
        }
        None
    }

    /// 精确点选命中测试
    pub fn hit_test(&self, world_pos: [f64; 2], tol: f64) -> Option<u64> {
        let mut best: Option<(f64, u64)> = None;
        for ent in &self.entities {
            if !self.is_layer_visible(ent.layer_id) {
                continue;
            }
            let d = ent.distance_to_point(world_pos);
            if d <= tol && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, ent.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// 框选 / 窗选：`crossing = false` 要求实体完全在选框内；`crossing = true` 相交即选中
    pub fn box_select(&self, min: [f64; 2], max: [f64; 2], crossing: bool) -> Vec<u64> {
        let bmin = [min[0].min(max[0]), min[1].min(max[1])];
        let bmax = [min[0].max(max[0]), min[1].max(max[1])];
        let mut out = Vec::new();
        for ent in &self.entities {
            if !self.is_layer_visible(ent.layer_id) {
                continue;
            }
            let (emin, emax) = ent.bounds();
            let hit = if crossing {
                emax[0] >= bmin[0] && emin[0] <= bmax[0] && emax[1] >= bmin[1] && emin[1] <= bmax[1]
            } else {
                emin[0] >= bmin[0] && emax[0] <= bmax[0] && emin[1] >= bmin[1] && emax[1] <= bmax[1]
            };
            if hit {
                out.push(ent.id);
            }
        }
        out
    }

    /// 计算所有可见图元的联合外包围盒
    pub fn bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        let mut min = [f64::INFINITY, f64::INFINITY];
        let mut max = [f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut any = false;
        for ent in &self.entities {
            if !self.is_layer_visible(ent.layer_id) {
                continue;
            }
            let (emin, emax) = ent.bounds();
            if emin[0].is_finite() && emax[0].is_finite() {
                min[0] = min[0].min(emin[0]);
                min[1] = min[1].min(emin[1]);
                max[0] = max[0].max(emax[0]);
                max[1] = max[1].max(emax[1]);
                any = true;
            }
        }
        any.then_some((min, max))
    }

    /// 自动提取当前 2D 文档中的闭合轮廓并区分外轮廓与嵌套内孔（Shoelace + 射线法）。
    /// 自动跳过隐藏图层与中心线/虚线辅助图层，输出可直接送入 `zencad-3d` 一键拉伸！
    pub fn extract_closed_profiles(&self) -> Vec<ClosedProfile2D> {
        struct RawLoop {
            pts: Vec<[f64; 2]>,
            abs_area: f64,
        }

        let mut loops: Vec<RawLoop> = Vec::new();
        for ent in &self.entities {
            let Some(layer) = self.layer_by_id(ent.layer_id) else {
                continue;
            };
            if !layer.visible || layer.line_type == LineStyle::Center {
                continue;
            }
            match &ent.kind {
                Entity2DKind::Circle { center, radius } if *radius > 1e-4 => {
                    let segs = 48usize;
                    let mut pts = Vec::with_capacity(segs);
                    for i in 0..segs {
                        let ang = TAU * (i as f64) / (segs as f64);
                        pts.push([center[0] + radius * ang.cos(), center[1] + radius * ang.sin()]);
                    }
                    let area = signed_polygon_area(&pts).abs();
                    if area > 1e-4 {
                        loops.push(RawLoop { pts, abs_area: area });
                    }
                }
                Entity2DKind::Polyline { points, closed } if points.len() >= 3 => {
                    let implicitly_closed =
                        points.len() >= 4 && dist2(points[0], *points.last().unwrap()) < 1e-3;
                    if !*closed && !implicitly_closed {
                        continue;
                    }
                    let mut pts = clean_ring_points(points);
                    if pts.len() >= 3 {
                        let area = signed_polygon_area(&pts);
                        if area.abs() > 1e-4 {
                            if area < 0.0 {
                                pts.reverse();
                            }
                            loops.push(RawLoop {
                                pts,
                                abs_area: area.abs(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        if loops.is_empty() {
            return Vec::new();
        }

        // 按面积从大到小排序，确保父环必然排在子环前面
        loops.sort_by(|a, b| {
            b.abs_area
                .partial_cmp(&a.abs_area)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let n = loops.len();
        let mut parent: Vec<Option<usize>> = vec![None; n];
        let mut depth: Vec<usize> = vec![0; n];

        for i in 0..n {
            let probe = loops[i].pts[0];
            // 找包含当前环的最小父环（从大到小排，因此最后一个包含它的即是最小父环）
            for j in (0..i).rev() {
                if point_in_polygon(probe, &loops[j].pts) {
                    parent[i] = Some(j);
                    depth[i] = depth[j] + 1;
                    break;
                }
            }
        }

        let mut profiles = Vec::new();
        for i in 0..n {
            if depth[i] % 2 == 0 {
                let mut outer = loops[i].pts.clone();
                if signed_polygon_area(&outer) < 0.0 {
                    outer.reverse();
                }
                let mut holes = Vec::new();
                for j in (i + 1)..n {
                    if parent[j] == Some(i) {
                        let mut hole = loops[j].pts.clone();
                        if signed_polygon_area(&hole) > 0.0 {
                            hole.reverse();
                        }
                        holes.push(hole);
                    }
                }
                profiles.push(ClosedProfile2D { outer, holes });
            }
        }

        profiles
    }

    pub fn effective_color(&self, ent: &Entity2D) -> [u8; 4] {
        ent.color_override.unwrap_or_else(|| {
            self.layer_by_id(ent.layer_id)
                .map(|l| l.color)
                .unwrap_or([226, 232, 240, 255])
        })
    }

    pub fn effective_line_style(&self, ent: &Entity2D) -> LineStyle {
        self.layer_by_id(ent.layer_id)
            .map(|l| l.line_type)
            .unwrap_or(LineStyle::Solid)
    }
}

// ───────────────────── 几何辅助函数 ─────────────────────

#[inline]
pub fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

#[inline]
pub fn normalize_angle(mut rad: f64) -> f64 {
    rad %= TAU;
    if rad < 0.0 {
        rad += TAU;
    }
    rad
}

#[inline]
pub fn arc_sweep_ccw(start: f64, end: f64) -> f64 {
    let mut s = (end - start) % TAU;
    if s <= 1e-9 {
        s += TAU;
    }
    s
}

pub fn sample_arc_points(
    center: [f64; 2],
    radius: f64,
    start_angle: f64,
    end_angle: f64,
    segs: usize,
) -> Vec<[f64; 2]> {
    let r = radius.abs();
    let sweep = arc_sweep_ccw(start_angle, end_angle);
    let steps = segs.max(4);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start_angle + sweep * (i as f64) / (steps as f64);
        pts.push([center[0] + r * a.cos(), center[1] + r * a.sin()]);
    }
    pts
}

pub fn dist_point_to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let len2 = vx * vx + vy * vy;
    if len2 < 1e-12 {
        return dist2(p, a);
    }
    let t = (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / len2).clamp(0.0, 1.0);
    dist2(p, [a[0] + vx * t, a[1] + vy * t])
}

fn dist_point_to_polyline(p: [f64; 2], pts: &[[f64; 2]], closed: bool) -> f64 {
    if pts.is_empty() {
        return f64::INFINITY;
    }
    if pts.len() == 1 {
        return dist2(p, pts[0]);
    }
    let mut best = f64::INFINITY;
    for w in pts.windows(2) {
        best = best.min(dist_point_to_segment(p, w[0], w[1]));
    }
    if closed && pts.len() >= 3 {
        best = best.min(dist_point_to_segment(p, pts[pts.len() - 1], pts[0]));
    }
    best
}

fn points_bounds(pts: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    let mut min = [f64::INFINITY, f64::INFINITY];
    let mut max = [f64::NEG_INFINITY, f64::NEG_INFINITY];
    for &p in pts {
        min[0] = min[0].min(p[0]);
        min[1] = min[1].min(p[1]);
        max[0] = max[0].max(p[0]);
        max[1] = max[1].max(p[1]);
    }
    if !min[0].is_finite() {
        ([0.0, 0.0], [0.0, 0.0])
    } else {
        (min, max)
    }
}

/// 计算线性标注的两条尺寸界线终点 `(d1, d2)` 以及测量数值（自动按尺寸线位置选择水平/垂直/对齐投影）。
pub fn linear_dim_geometry(
    p1: [f64; 2],
    p2: [f64; 2],
    dim_line_pos: [f64; 2],
) -> ([f64; 2], [f64; 2], f64) {
    let dx = (p2[0] - p1[0]).abs();
    let dy = (p2[1] - p1[1]).abs();
    let mid_x = 0.5 * (p1[0] + p2[0]);
    let mid_y = 0.5 * (p1[1] + p2[1]);
    let off_x = (dim_line_pos[0] - mid_x).abs();
    let off_y = (dim_line_pos[1] - mid_y).abs();

    if dy < 1e-6 || (dx >= 1e-6 && off_y >= off_x) {
        // 水平尺寸标注
        let y = dim_line_pos[1];
        ([p1[0], y], [p2[0], y], dx)
    } else if dx < 1e-6 || off_x > off_y {
        // 垂直尺寸标注
        let x = dim_line_pos[0];
        ([x, p1[1]], [x, p2[1]], dy)
    } else {
        // 对齐标注
        let v = [p2[0] - p1[0], p2[1] - p1[1]];
        let len = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-9);
        let n = [-v[1] / len, v[0] / len];
        let proj = (dim_line_pos[0] - p1[0]) * n[0] + (dim_line_pos[1] - p1[1]) * n[1];
        (
            [p1[0] + n[0] * proj, p1[1] + n[1] * proj],
            [p2[0] + n[0] * proj, p2[1] + n[1] * proj],
            len,
        )
    }
}

/// Shoelace 有向多边形面积（逆时针为正，顺时针为负）。
pub fn signed_polygon_area(pts: &[[f64; 2]]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

/// 射线法判定点是否在闭合多边形内部。
pub fn point_in_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        let intersects = ((pi[1] > pt[1]) != (pj[1] > pt[1]))
            && (pt[0] < (pj[0] - pi[0]) * (pt[1] - pi[1]) / (pj[1] - pi[1] + 1e-18) + pi[0]);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn clean_ring_points(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &p in points {
        if out.last().map(|&l| dist2(l, p) > 1e-6).unwrap_or(true) {
            out.push(p);
        }
    }
    if out.len() >= 3 && dist2(out[0], *out.last().unwrap()) < 1e-6 {
        out.pop();
    }
    out
}

/// 多段线等距偏移（支持闭合多边形内外扩缩与开放多段线左右平行偏移）。
fn offset_polyline_points(
    points: &[[f64; 2]],
    closed: bool,
    dist: f64,
    side_pt: [f64; 2],
) -> Option<Vec<[f64; 2]>> {
    let pts = if closed {
        clean_ring_points(points)
    } else {
        points.to_vec()
    };
    let n = pts.len();
    if (closed && n < 3) || (!closed && n < 2) {
        return None;
    }

    // 计算每条边的左法向量：CCW 多边形的左法向朝内、右法向朝外
    let sign = if closed {
        let is_ccw = signed_polygon_area(&pts) >= 0.0;
        let inside = point_in_polygon(side_pt, &pts);
        // 如果点击在内部，向内缩；点击在外部，向外扩
        match (is_ccw, inside) {
            (true, true) => 1.0,
            (true, false) => -1.0,
            (false, true) => -1.0,
            (false, false) => 1.0,
        }
    } else {
        // 开放多段线：看点击点相对于最近边是在左侧还是右侧
        let mut best_d = f64::INFINITY;
        let mut best_side = 1.0;
        for w in pts.windows(2) {
            let d = dist_point_to_segment(side_pt, w[0], w[1]);
            if d < best_d {
                best_d = d;
                let dx = w[1][0] - w[0][0];
                let dy = w[1][1] - w[0][1];
                let cross = dx * (side_pt[1] - w[0][1]) - dy * (side_pt[0] - w[0][0]);
                best_side = if cross >= 0.0 { 1.0 } else { -1.0 };
            }
        }
        best_side
    };

    let seg_count = if closed { n } else { n - 1 };
    let mut offset_lines: Vec<([f64; 2], [f64; 2])> = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-9 {
            return None;
        }
        let nx = (-dy / len) * sign * dist;
        let ny = (dx / len) * sign * dist;
        offset_lines.push(([a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny]));
    }

    let mut result = Vec::with_capacity(n);
    if closed {
        for i in 0..n {
            let prev = offset_lines[(i + n - 1) % n];
            let cur = offset_lines[i];
            if let Some(inter) = line_line_intersection(prev.0, prev.1, cur.0, cur.1) {
                // 防止极端锐角 miter 爆冲
                if dist2(inter, pts[i]) <= dist * 8.0 {
                    result.push(inter);
                } else {
                    result.push([0.5 * (prev.1[0] + cur.0[0]), 0.5 * (prev.1[1] + cur.0[1])]);
                }
            } else {
                result.push(cur.0);
            }
        }
        // 检查向内缩是否自翻转为负面积
        let orig_area = signed_polygon_area(&pts);
        let new_area = signed_polygon_area(&result);
        if orig_area * new_area <= 0.0 || new_area.abs() < 1e-4 {
            return None;
        }
    } else {
        result.push(offset_lines[0].0);
        for i in 1..(n - 1) {
            let prev = offset_lines[i - 1];
            let cur = offset_lines[i];
            if let Some(inter) = line_line_intersection(prev.0, prev.1, cur.0, cur.1) {
                if dist2(inter, pts[i]) <= dist * 8.0 {
                    result.push(inter);
                } else {
                    result.push([0.5 * (prev.1[0] + cur.0[0]), 0.5 * (prev.1[1] + cur.0[1])]);
                }
            } else {
                result.push(cur.0);
            }
        }
        result.push(offset_lines[seg_count - 1].1);
    }

    Some(result)
}

fn line_line_intersection(
    p1: [f64; 2],
    p2: [f64; 2],
    p3: [f64; 2],
    p4: [f64; 2],
) -> Option<[f64; 2]> {
    let x1 = p1[0];
    let y1 = p1[1];
    let x2 = p2[0];
    let y2 = p2[1];
    let x3 = p3[0];
    let y3 = p3[1];
    let x4 = p4[0];
    let y4 = p4[1];
    let denom = (x1 - x2) * (y3 - y4) - (y1 - y2) * (x3 - x4);
    if denom.abs() < 1e-10 {
        return None;
    }
    let t = ((x1 - x3) * (y3 - y4) - (y1 - y3) * (x3 - x4)) / denom;
    Some([x1 + t * (x2 - x1), y1 + t * (y2 - y1)])
}

#[allow(dead_code)]
fn _keep_consts() {
    let _ = (PI, FRAC_PI_2);
}
