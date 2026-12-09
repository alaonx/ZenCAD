//! 统一 3D 场景与网格拓扑数据结构（供参数建模编译输出、外部格式导入、BVH 拾取与 wgpu 渲染共用）。

use std::path::PathBuf;

use glam::{DVec3, Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// 3D 轴对齐包围盒（单位 mm）
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Default for Aabb {
    fn default() -> Self {
        Self::empty()
    }
}

impl Aabb {
    pub fn empty() -> Self {
        Self {
            min: [f32::INFINITY; 3],
            max: [f32::NEG_INFINITY; 3],
        }
    }

    pub fn is_valid(&self) -> bool {
        self.min[0] <= self.max[0] && self.min[1] <= self.max[1] && self.min[2] <= self.max[2]
    }

    pub fn include_point(&mut self, p: [f32; 3]) {
        for i in 0..3 {
            if p[i].is_finite() {
                self.min[i] = self.min[i].min(p[i]);
                self.max[i] = self.max[i].max(p[i]);
            }
        }
    }

    pub fn union(&self, other: &Aabb) -> Aabb {
        if !self.is_valid() {
            return *other;
        }
        if !other.is_valid() {
            return *self;
        }
        Aabb {
            min: [
                self.min[0].min(other.min[0]),
                self.min[1].min(other.min[1]),
                self.min[2].min(other.min[2]),
            ],
            max: [
                self.max[0].max(other.max[0]),
                self.max[1].max(other.max[1]),
                self.max[2].max(other.max[2]),
            ],
        }
    }

    pub fn transform(&self, m: Mat4) -> Aabb {
        if !self.is_valid() {
            return Aabb::empty();
        }
        let mut out = Aabb::empty();
        for &x in &[self.min[0], self.max[0]] {
            for &y in &[self.min[1], self.max[1]] {
                for &z in &[self.min[2], self.max[2]] {
                    let p = m.transform_point3(Vec3::new(x, y, z));
                    out.include_point(p.to_array());
                }
            }
        }
        out
    }

    pub fn center(&self) -> Vec3 {
        if !self.is_valid() {
            return Vec3::ZERO;
        }
        Vec3::new(
            (self.min[0] + self.max[0]) * 0.5,
            (self.min[1] + self.max[1]) * 0.5,
            (self.min[2] + self.max[2]) * 0.5,
        )
    }

    pub fn size(&self) -> Vec3 {
        if !self.is_valid() {
            return Vec3::ZERO;
        }
        Vec3::new(
            (self.max[0] - self.min[0]).max(0.0),
            (self.max[1] - self.min[1]).max(0.0),
            (self.max[2] - self.min[2]).max(0.0),
        )
    }

    pub fn diagonal(&self) -> f32 {
        self.size().length()
    }
}

/// 面的解析几何语义（供点击读取精确孔径、圆心与平面间距）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AnalyticSurface {
    Plane {
        origin: [f64; 3],
        normal: [f64; 3],
    },
    Cylinder {
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
    },
    Cone {
        apex: [f64; 3],
        axis: [f64; 3],
        half_angle: f64,
    },
    Sphere {
        center: [f64; 3],
        radius: f64,
    },
    Torus {
        center: [f64; 3],
        axis: [f64; 3],
        major_radius: f64,
        minor_radius: f64,
    },
    Freeform,
}

impl AnalyticSurface {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Plane { .. } => "平面",
            Self::Cylinder { .. } => "圆柱面",
            Self::Cone { .. } => "圆锥面",
            Self::Sphere { .. } => "球面",
            Self::Torus { .. } => "圆环面",
            Self::Freeform => "自由曲面",
        }
    }

    pub fn transformed(&self, m: Mat4) -> Self {
        let transform_pt = |p: [f64; 3]| -> [f64; 3] {
            let v = m.transform_point3(Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32));
            [v.x as f64, v.y as f64, v.z as f64]
        };
        let transform_dir = |d: [f64; 3]| -> [f64; 3] {
            let v = m
                .transform_vector3(Vec3::new(d[0] as f32, d[1] as f32, d[2] as f32))
                .normalize_or_zero();
            [v.x as f64, v.y as f64, v.z as f64]
        };
        let scale = m.col(0).truncate().length().max(1e-6) as f64;
        match *self {
            Self::Plane { origin, normal } => Self::Plane {
                origin: transform_pt(origin),
                normal: transform_dir(normal),
            },
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => Self::Cylinder {
                origin: transform_pt(origin),
                axis: transform_dir(axis),
                radius: radius * scale,
            },
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => Self::Cone {
                apex: transform_pt(apex),
                axis: transform_dir(axis),
                half_angle,
            },
            Self::Sphere { center, radius } => Self::Sphere {
                center: transform_pt(center),
                radius: radius * scale,
            },
            Self::Torus {
                center,
                axis,
                major_radius,
                minor_radius,
            } => Self::Torus {
                center: transform_pt(center),
                axis: transform_dir(axis),
                major_radius: major_radius * scale,
                minor_radius: minor_radius * scale,
            },
            Self::Freeform => Self::Freeform,
        }
    }
}

/// 拓扑面片段
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceSpan {
    pub tri_start: u32,
    pub tri_count: u32,
    pub color: [f32; 4],
    pub surface: AnalyticSurface,
    pub area: f64,
}

/// 拓扑棱边类型
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EdgeKind {
    Line,
    Circle {
        center: [f64; 3],
        normal: [f64; 3],
        radius: f64,
    },
    Curve,
}

/// CAD 拓扑特征棱边
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgePolyline {
    pub points: Vec<[f32; 3]>,
    pub kind: EdgeKind,
    pub length: f64,
}

/// 实体物理属性
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct MassProperties {
    pub bounds: Aabb,
    pub volume_mm3: f64,
    pub surface_area_mm2: f64,
    pub center_of_mass: [f64; 3],
    pub is_solid_volume: bool,
}

/// 单个零件网格及拓扑信息
#[derive(Debug, Clone)]
pub struct PartMesh {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub faces: Vec<FaceSpan>,
    pub edges: Vec<EdgePolyline>,
    pub default_color: [f32; 4],
    pub mass: MassProperties,
}

impl PartMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn edge_segment_count(&self) -> usize {
        self.edges
            .iter()
            .map(|e| e.points.len().saturating_sub(1))
            .sum()
    }

    pub fn sync_vertex_colors_from_faces(&mut self) {
        if self.colors.len() != self.positions.len() {
            self.colors = vec![self.default_color; self.positions.len()];
        }
        for face in &self.faces {
            let start = (face.tri_start as usize) * 3;
            let end = start
                .saturating_add((face.tri_count as usize) * 3)
                .min(self.indices.len());
            for &idx in &self.indices[start..end] {
                if let Some(c) = self.colors.get_mut(idx as usize) {
                    *c = face.color;
                }
            }
        }
    }

    pub fn face_index_for_triangle(&self, tri_idx: u32) -> Option<usize> {
        self.faces
            .binary_search_by(|f| {
                if tri_idx < f.tri_start {
                    std::cmp::Ordering::Greater
                } else if tri_idx >= f.tri_start + f.tri_count {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .ok()
            .or_else(|| {
                self.faces
                    .iter()
                    .position(|f| tri_idx >= f.tri_start && tri_idx < f.tri_start + f.tri_count)
            })
    }
}

/// 3D 装配节点（关联可选的 `feature_id` 以便视口点击选中特征树节点）
#[derive(Debug, Clone)]
pub struct AssemblyNode {
    pub id: usize,
    pub feature_id: Option<u64>,
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub local_transform: Mat4,
    pub world_transform: Mat4,
    pub part_index: Option<usize>,
    pub visible: bool,
    pub opacity: f32,
    pub source_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParseBackend {
    PureRustParametric,
    PureRustMesh,
    PureRustStep,
    OcctKernel,
}

impl ParseBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::PureRustParametric => "纯 Rust 参数建模引擎",
            Self::PureRustMesh => "纯 Rust 网格引擎",
            Self::PureRustStep => "纯 Rust STEP 引擎",
            Self::OcctKernel => "OCCT 工业内核",
        }
    }
}

/// 编译后的可渲染 3D 场景文档
#[derive(Debug, Clone)]
pub struct SceneDocument {
    pub title: String,
    pub source_path: Option<PathBuf>,
    pub backend: ParseBackend,
    pub warnings: Vec<String>,
    pub nodes: Vec<AssemblyNode>,
    pub roots: Vec<usize>,
    pub parts: Vec<PartMesh>,
    pub bounds: Aabb,
}

impl Default for SceneDocument {
    fn default() -> Self {
        Self::empty()
    }
}

impl SceneDocument {
    pub fn empty() -> Self {
        Self {
            title: "未命名 3D 场景".to_string(),
            source_path: None,
            backend: ParseBackend::PureRustParametric,
            warnings: Vec::new(),
            nodes: Vec::new(),
            roots: Vec::new(),
            parts: Vec::new(),
            bounds: Aabb::empty(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn total_triangles(&self) -> usize {
        self.parts.iter().map(|p| p.triangle_count()).sum()
    }

    pub fn is_node_effectively_visible(&self, node_id: usize) -> bool {
        let mut cur = Some(node_id);
        while let Some(id) = cur {
            let Some(n) = self.nodes.get(id) else {
                return false;
            };
            if !n.visible {
                return false;
            }
            cur = n.parent;
        }
        true
    }

    pub fn rebuild_transforms_and_bounds(&mut self) {
        let roots = self.roots.clone();
        for root in roots {
            self.update_world_recursive(root, Mat4::IDENTITY);
        }
        let mut total_bounds = Aabb::empty();
        for node in &self.nodes {
            if !self.is_node_effectively_visible(node.id) {
                continue;
            }
            if let Some(pidx) = node.part_index {
                if let Some(part) = self.parts.get(pidx) {
                    let wb = part.mass.bounds.transform(node.world_transform);
                    total_bounds = total_bounds.union(&wb);
                }
            }
        }
        self.bounds = total_bounds;
    }

    fn update_world_recursive(&mut self, node_id: usize, parent_world: Mat4) {
        let (world, children) = {
            let Some(n) = self.nodes.get_mut(node_id) else {
                return;
            };
            n.world_transform = parent_world * n.local_transform;
            (n.world_transform, n.children.clone())
        };
        for c in children {
            self.update_world_recursive(c, world);
        }
    }

    /// 汇总当前可见或指定节点的包络尺寸、总体积、表面积与重心
    pub fn visible_mass_summary(&self, only_node: Option<usize>) -> MassProperties {
        let mut bounds = Aabb::empty();
        let mut vol_sum = 0.0_f64;
        let mut area_sum = 0.0_f64;
        let mut com_weighted = DVec3::ZERO;
        let mut all_solid = true;
        let mut any = false;

        for node in &self.nodes {
            if let Some(target) = only_node {
                if node.id != target {
                    continue;
                }
            } else if !self.is_node_effectively_visible(node.id) {
                continue;
            }
            let Some(pidx) = node.part_index else {
                continue;
            };
            let Some(part) = self.parts.get(pidx) else {
                continue;
            };
            any = true;
            let wb = part.mass.bounds.transform(node.world_transform);
            bounds = bounds.union(&wb);

            let sx = node.world_transform.col(0).truncate().length() as f64;
            let sy = node.world_transform.col(1).truncate().length() as f64;
            let sz = node.world_transform.col(2).truncate().length() as f64;
            let vol_scale = (sx * sy * sz).abs().max(1e-12);
            let area_scale = vol_scale.powf(2.0 / 3.0);

            let v = part.mass.volume_mm3 * vol_scale;
            let a = part.mass.surface_area_mm2 * area_scale;
            vol_sum += v;
            area_sum += a;
            if !part.mass.is_solid_volume {
                all_solid = false;
            }
            let local_com = Vec3::new(
                part.mass.center_of_mass[0] as f32,
                part.mass.center_of_mass[1] as f32,
                part.mass.center_of_mass[2] as f32,
            );
            let wcom = node.world_transform.transform_point3(local_com);
            let weight = if v > 0.0 { v } else { a.max(1.0) };
            com_weighted += DVec3::new(wcom.x as f64, wcom.y as f64, wcom.z as f64) * weight;
        }

        if !any {
            return MassProperties::default();
        }
        let denom = if vol_sum > 0.0 { vol_sum } else { area_sum.max(1.0) };
        let com = com_weighted / denom;
        MassProperties {
            bounds,
            volume_mm3: vol_sum,
            surface_area_mm2: area_sum,
            center_of_mass: [com.x, com.y, com.z],
            is_solid_volume: all_solid && vol_sum > 0.0,
        }
    }
}

/// 机械行业常用 9 种工程材质密度表（g/cm³）
#[derive(Debug, Clone, Copy)]
pub struct MaterialPreset {
    pub name: &'static str,
    pub density_g_cm3: f64,
}

pub const MATERIAL_PRESETS: &[MaterialPreset] = &[
    MaterialPreset { name: "碳钢 Q235 / 45#", density_g_cm3: 7.85 },
    MaterialPreset { name: "不锈钢 SUS304", density_g_cm3: 7.93 },
    MaterialPreset { name: "铝合金 6061 / 5052", density_g_cm3: 2.70 },
    MaterialPreset { name: "黄铜 H62 / 紫铜", density_g_cm3: 8.50 },
    MaterialPreset { name: "钛合金 TC4", density_g_cm3: 4.51 },
    MaterialPreset { name: "POM 赛钢", density_g_cm3: 1.41 },
    MaterialPreset { name: "尼龙 PA6", density_g_cm3: 1.14 },
    MaterialPreset { name: "ABS 工程塑料", density_g_cm3: 1.05 },
    MaterialPreset { name: "亚克力 PMMA", density_g_cm3: 1.18 },
];

pub fn estimate_weight_grams(volume_mm3: f64, density_g_cm3: f64) -> f64 {
    ((volume_mm3 / 1000.0) * density_g_cm3).max(0.0)
}
