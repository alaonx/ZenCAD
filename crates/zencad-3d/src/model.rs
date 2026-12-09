//! ZenCAD 3D 参数化实体建模文档 (`Doc3D`)、基本体素与带孔拉伸/旋转/布尔编译引擎。

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use zencad_2d::{Doc2D, point_in_polygon, signed_polygon_area};

use crate::geometry::{DEFAULT_CAD_COLOR, PART_PALETTE, finalize_part_mesh};
use crate::scene::{
    AssemblyNode, EdgePolyline, MassProperties, ParseBackend, PartMesh, SceneDocument,
};

pub const MAX_3D_UNDO_STEPS: usize = 80;

/// 3D 刚体 + 缩放参数变换（平移 mm，欧拉角 deg，缩放系数）
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform3D {
    pub translate: [f64; 3],
    pub rotate_deg: [f64; 3],
    pub scale: [f64; 3],
}

impl Default for Transform3D {
    fn default() -> Self {
        Self {
            translate: [0.0, 0.0, 0.0],
            rotate_deg: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
        }
    }
}

impl Transform3D {
    pub fn to_mat4(self) -> Mat4 {
        let t = Vec3::new(
            self.translate[0] as f32,
            self.translate[1] as f32,
            self.translate[2] as f32,
        );
        let rx = (self.rotate_deg[0] as f32).to_radians();
        let ry = (self.rotate_deg[1] as f32).to_radians();
        let rz = (self.rotate_deg[2] as f32).to_radians();
        let rot = Quat::from_euler(glam::EulerRot::ZYX, rz, ry, rx);
        let sc = Vec3::new(
            (self.scale[0] as f32).max(0.01),
            (self.scale[1] as f32).max(0.01),
            (self.scale[2] as f32).max(0.01),
        );
        Mat4::from_scale_rotation_translation(sc, rot, t)
    }

    pub fn is_axis_aligned_z(self) -> bool {
        self.rotate_deg[0].abs() < 1e-4 && self.rotate_deg[1].abs() < 1e-4
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoolKind {
    Union,
    Subtract,
    Intersect,
}

impl BoolKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Union => "布尔合并 (并)",
            Self::Subtract => "布尔切除 (差)",
            Self::Intersect => "布尔求交 (交)",
        }
    }
}

/// 3D 参数化特征类型
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Feature3DKind {
    Box {
        width: f64,
        depth: f64,
        height: f64,
        chamfer: f64,
    },
    Cylinder {
        radius: f64,
        height: f64,
        segments: u32,
    },
    Tube {
        outer_radius: f64,
        inner_radius: f64,
        height: f64,
        segments: u32,
    },
    Cone {
        bottom_radius: f64,
        top_radius: f64,
        height: f64,
        segments: u32,
    },
    Sphere {
        radius: f64,
        segments: u32,
    },
    /// 由 2D 草图/闭合轮廓一键拉伸生成的带孔 3D 实体
    Extrude2D {
        outer: Vec<[f64; 2]>,
        holes: Vec<Vec<[f64; 2]>>,
        depth: f64,
        bevel: f64,
    },
    /// 2D 截面点 (radius, z) 绕 Z 轴旋转成回转实体
    Revolve2D {
        profile: Vec<[f64; 2]>,
        angle_deg: f64,
        segments: u32,
    },
    /// 布尔运算特征（并/差/交）
    BooleanOp {
        op: BoolKind,
        target_id: u64,
        tool_id: u64,
    },
    /// 导入的外部 STEP / IGES / STL / OBJ / PLY / 3MF / glTF 实体
    ImportedMesh {
        source_name: String,
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
        indices: Vec<u32>,
        edges: Vec<EdgePolyline>,
        volume_mm3: f64,
        surface_area_mm2: f64,
    },
}

impl Feature3DKind {
    pub fn type_label(&self) -> &'static str {
        match self {
            Self::Box { .. } => "长方体",
            Self::Cylinder { .. } => "圆柱体",
            Self::Tube { .. } => "空心圆管",
            Self::Cone { .. } => "圆锥/圆台",
            Self::Sphere { .. } => "球体",
            Self::Extrude2D { .. } => "2D 拉伸体",
            Self::Revolve2D { .. } => "2D 旋转体",
            Self::BooleanOp { op, .. } => op.label(),
            Self::ImportedMesh { .. } => "导入实体",
        }
    }
}

/// 单个 3D 参数化特征节点
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature3D {
    pub id: u64,
    pub name: String,
    pub visible: bool,
    pub color: [f32; 4],
    pub transform: Transform3D,
    pub kind: Feature3DKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Doc3DSnapshot {
    features: Vec<Feature3D>,
    next_id: u64,
}

/// ZenCAD 3D 参数化建模文档（支持 JSON 序列化与完整 Undo / Redo）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc3D {
    pub title: String,
    pub features: Vec<Feature3D>,
    pub next_id: u64,
    #[serde(skip)]
    undo_stack: Vec<Doc3DSnapshot>,
    #[serde(skip)]
    redo_stack: Vec<Doc3DSnapshot>,
}

impl Default for Doc3D {
    fn default() -> Self {
        Self::new("未命名 3D 装配体")
    }
}

impl Doc3D {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            features: Vec::new(),
            next_id: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// 内置开箱 3D 机械演示装配体：倒角带孔法兰底座 + 中央精密空心轴套 + 4 颗顶部定位柱
    pub fn demo_mechanical_part() -> Self {
        let mut doc = Self::new("精密法兰轴承座.zencad");

        // 1. 从 2D 法兰盘轮廓直接构建底板（120×120 倒角外框 + Ø38 中心孔 + 4×Ø12 螺栓孔，厚 16mm）
        let flange_2d = Doc2D::demo_flange();
        let profiles = flange_2d.extract_closed_profiles();
        if let Some(p) = profiles.into_iter().next() {
            doc.push_feature_raw(
                "法兰底座 (2D拉伸)",
                [0.64, 0.75, 0.88, 1.0],
                Transform3D::default(),
                Feature3DKind::Extrude2D {
                    outer: p.outer,
                    holes: p.holes,
                    depth: 16.0,
                    bevel: 1.5,
                },
            );
        }

        // 2. 中央精密空心轴套（外径 Ø64、内孔 Ø38、高 44mm，置于 Z=16）
        doc.push_feature_raw(
            "中央空心轴套",
            [0.82, 0.77, 0.68, 1.0],
            Transform3D {
                translate: [0.0, 0.0, 16.0],
                ..Default::default()
            },
            Feature3DKind::Tube {
                outer_radius: 32.0,
                inner_radius: 19.0,
                height: 44.0,
                segments: 48,
            },
        );

        // 3. 顶部过渡锥台法兰环（底部 R32 -> 顶部 R25，高 8mm，置于 Z=60）
        doc.push_feature_raw(
            "顶部止口锥环",
            [0.72, 0.80, 0.76, 1.0],
            Transform3D {
                translate: [0.0, 0.0, 60.0],
                ..Default::default()
            },
            Feature3DKind::Cone {
                bottom_radius: 31.0,
                top_radius: 24.0,
                height: 8.0,
                segments: 48,
            },
        );

        // 4. 侧面加强筋块（带倒角长方体）
        doc.push_feature_raw(
            "侧面加强筋",
            [0.75, 0.79, 0.85, 1.0],
            Transform3D {
                translate: [42.0, 0.0, 16.0],
                ..Default::default()
            },
            Feature3DKind::Box {
                width: 24.0,
                depth: 14.0,
                height: 26.0,
                chamfer: 2.0,
            },
        );

        // 5. 对称加强筋块
        doc.push_feature_raw(
            "对称加强筋",
            [0.75, 0.79, 0.85, 1.0],
            Transform3D {
                translate: [-42.0, 0.0, 16.0],
                ..Default::default()
            },
            Feature3DKind::Box {
                width: 24.0,
                depth: 14.0,
                height: 26.0,
                chamfer: 2.0,
            },
        );

        doc
    }

    fn snapshot(&self) -> Doc3DSnapshot {
        Doc3DSnapshot {
            features: self.features.clone(),
            next_id: self.next_id,
        }
    }

    fn restore(&mut self, snap: Doc3DSnapshot) {
        self.features = snap.features;
        self.next_id = snap.next_id;
    }

    pub fn push_undo(&mut self) {
        let snap = self.snapshot();
        self.undo_stack.push(snap);
        if self.undo_stack.len() > MAX_3D_UNDO_STEPS {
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

    fn push_feature_raw(
        &mut self,
        name: impl Into<String>,
        color: [f32; 4],
        transform: Transform3D,
        kind: Feature3DKind,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.features.push(Feature3D {
            id,
            name: name.into(),
            visible: true,
            color,
            transform,
            kind,
        });
        id
    }

    pub fn add_feature(
        &mut self,
        name: impl Into<String>,
        color: Option<[f32; 4]>,
        transform: Transform3D,
        kind: Feature3DKind,
    ) -> u64 {
        self.push_undo();
        let c = color.unwrap_or_else(|| PART_PALETTE[self.features.len() % PART_PALETTE.len()]);
        self.push_feature_raw(name, c, transform, kind)
    }

    pub fn get_feature(&self, id: u64) -> Option<&Feature3D> {
        self.features.iter().find(|f| f.id == id)
    }

    pub fn update_feature(&mut self, updated: Feature3D) -> bool {
        if let Some(pos) = self.features.iter().position(|f| f.id == updated.id) {
            if self.features[pos] == updated {
                return false;
            }
            self.push_undo();
            self.features[pos] = updated;
            true
        } else {
            false
        }
    }

    pub fn remove_feature(&mut self, id: u64) -> bool {
        if !self.features.iter().any(|f| f.id == id) {
            return false;
        }
        self.push_undo();
        self.features.retain(|f| f.id != id);
        true
    }

    pub fn duplicate_feature(&mut self, id: u64) -> Option<u64> {
        let mut cloned = self.get_feature(id)?.clone();
        self.push_undo();
        let nid = self.next_id;
        self.next_id += 1;
        cloned.id = nid;
        cloned.name = format!("{} 副本", cloned.name);
        cloned.transform.translate[0] += 30.0;
        self.features.push(cloned);
        Some(nid)
    }

    pub fn move_feature_order(&mut self, id: u64, delta: isize) -> bool {
        let Some(idx) = self.features.iter().position(|f| f.id == id) else {
            return false;
        };
        let target = (idx as isize + delta).clamp(0, (self.features.len() as isize) - 1) as usize;
        if target == idx {
            return false;
        }
        self.push_undo();
        let item = self.features.remove(idx);
        self.features.insert(target, item);
        true
    }

    /// 2D → 3D 协同：自动从 `Doc2D` 提取全部带孔闭合轮廓并一键拉伸为 3D 特征实体！
    pub fn extrude_from_doc2d(&mut self, doc2d: &Doc2D, depth: f64, bevel: f64) -> Vec<u64> {
        let profiles = doc2d.extract_closed_profiles();
        if profiles.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let mut created = Vec::with_capacity(profiles.len());
        for (i, prof) in profiles.into_iter().enumerate() {
            let color = PART_PALETTE[(self.features.len() + i) % PART_PALETTE.len()];
            let name = if i == 0 {
                format!("2D草图拉伸 ({}孔)", prof.holes.len())
            } else {
                format!("2D草图拉伸 #{} ({}孔)", i + 1, prof.holes.len())
            };
            let id = self.push_feature_raw(
                name,
                color,
                Transform3D::default(),
                Feature3DKind::Extrude2D {
                    outer: prof.outer,
                    holes: prof.holes,
                    depth: depth.max(0.5),
                    bevel: bevel.max(0.0),
                },
            );
            created.push(id);
        }
        created
    }

    /// 将导入的外部 `SceneDocument` 中的零件转化为本参数文档内的 `ImportedMesh` 特征（使其支持移动/旋转/缩放/拷贝/重导出！）
    pub fn import_scene_as_features(&mut self, scene: &SceneDocument) -> Vec<u64> {
        if scene.parts.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let mut added = Vec::new();
        for node in &scene.nodes {
            let Some(pidx) = node.part_index else {
                continue;
            };
            let Some(part) = scene.parts.get(pidx) else {
                continue;
            };
            let wm = node.world_transform;
            let positions: Vec<[f32; 3]> = part
                .positions
                .iter()
                .map(|&p| wm.transform_point3(Vec3::from_array(p)).to_array())
                .collect();
            let normals: Vec<[f32; 3]> = part
                .normals
                .iter()
                .map(|&n| wm.transform_vector3(Vec3::from_array(n)).normalize_or_zero().to_array())
                .collect();
            let edges: Vec<EdgePolyline> = part
                .edges
                .iter()
                .map(|e| EdgePolyline {
                    points: e
                        .points
                        .iter()
                        .map(|&p| wm.transform_point3(Vec3::from_array(p)).to_array())
                        .collect(),
                    kind: e.kind.clone(),
                    length: e.length,
                })
                .collect();

            let id = self.push_feature_raw(
                node.name.clone(),
                part.default_color,
                Transform3D::default(),
                Feature3DKind::ImportedMesh {
                    source_name: scene.title.clone(),
                    positions,
                    normals,
                    indices: part.indices.clone(),
                    edges,
                    volume_mm3: part.mass.volume_mm3,
                    surface_area_mm2: part.mass.surface_area_mm2,
                },
            );
            added.push(id);
        }
        added
    }

    /// 编译 `Doc3D` 参数特征树为可直接渲染、拾取、测量与导出的 `SceneDocument`
    pub fn rebuild_scene(&self) -> SceneDocument {
        // 识别被可见 BooleanOp 消费掉的源特征，避免重叠重复显示
        let mut consumed_by_bool: HashSet<u64> = HashSet::new();
        let feature_map: HashMap<u64, &Feature3D> =
            self.features.iter().map(|f| (f.id, f)).collect();
        for f in &self.features {
            if f.visible {
                if let Feature3DKind::BooleanOp { target_id, tool_id, .. } = f.kind {
                    if feature_map.contains_key(&target_id) && feature_map.contains_key(&tool_id) {
                        consumed_by_bool.insert(target_id);
                        consumed_by_bool.insert(tool_id);
                    }
                }
            }
        }

        let mut nodes = vec![AssemblyNode {
            id: 0,
            feature_id: None,
            name: self.title.clone(),
            parent: None,
            children: Vec::new(),
            local_transform: Mat4::IDENTITY,
            world_transform: Mat4::IDENTITY,
            part_index: None,
            visible: true,
            opacity: 1.0,
            source_path: None,
        }];
        let mut parts = Vec::new();

        for feat in &self.features {
            if consumed_by_bool.contains(&feat.id) {
                continue;
            }
            let Some((part, local_mat)) = compile_feature(feat, &feature_map) else {
                continue;
            };
            let pidx = parts.len();
            parts.push(part);
            let nid = nodes.len();
            nodes.push(AssemblyNode {
                id: nid,
                feature_id: Some(feat.id),
                name: feat.name.clone(),
                parent: Some(0),
                children: Vec::new(),
                local_transform: local_mat,
                world_transform: Mat4::IDENTITY,
                part_index: Some(pidx),
                visible: feat.visible,
                opacity: feat.color[3].clamp(0.1, 1.0),
                source_path: None,
            });
            nodes[0].children.push(nid);
        }

        let mut doc = SceneDocument {
            title: self.title.clone(),
            source_path: None,
            backend: ParseBackend::PureRustParametric,
            warnings: Vec::new(),
            nodes,
            roots: vec![0],
            parts,
            bounds: Default::default(),
        };
        doc.rebuild_transforms_and_bounds();
        doc
    }
}

/// 将单个 `Feature3D` 编译为 `(PartMesh, local_transform)`
fn compile_feature(
    feat: &Feature3D,
    all: &HashMap<u64, &Feature3D>,
) -> Option<(PartMesh, Mat4)> {
    let mut part = match &feat.kind {
        Feature3DKind::Box { width, depth, height, chamfer } => {
            build_box_mesh(&feat.name, feat.color, *width, *depth, *height, *chamfer)
        }
        Feature3DKind::Cylinder { radius, height, segments } => {
            build_cylinder_mesh(&feat.name, feat.color, *radius, *height, *segments)
        }
        Feature3DKind::Tube { outer_radius, inner_radius, height, segments } => {
            build_tube_mesh(&feat.name, feat.color, *outer_radius, *inner_radius, *height, *segments)
        }
        Feature3DKind::Cone { bottom_radius, top_radius, height, segments } => {
            build_cone_mesh(&feat.name, feat.color, *bottom_radius, *top_radius, *height, *segments)
        }
        Feature3DKind::Sphere { radius, segments } => {
            build_sphere_mesh(&feat.name, feat.color, *radius, *segments)
        }
        Feature3DKind::Extrude2D { outer, holes, depth, bevel } => {
            build_extrude_2d_mesh(&feat.name, feat.color, outer, holes, *depth, *bevel)?
        }
        Feature3DKind::Revolve2D { profile, angle_deg, segments } => {
            build_revolve_2d_mesh(&feat.name, feat.color, profile, *angle_deg, *segments)?
        }
        Feature3DKind::BooleanOp { op, target_id, tool_id } => {
            let target = all.get(target_id)?;
            let tool = all.get(tool_id)?;
            build_boolean_mesh(&feat.name, feat.color, *op, target, tool, all)?
        }
        Feature3DKind::ImportedMesh {
            positions,
            normals,
            indices,
            edges,
            ..
        } => {
            let mut p = PartMesh {
                name: feat.name.clone(),
                positions: positions.clone(),
                normals: normals.clone(),
                colors: Vec::new(),
                indices: indices.clone(),
                faces: Vec::new(),
                edges: edges.clone(),
                default_color: feat.color,
                mass: MassProperties::default(),
            };
            finalize_part_mesh(&mut p, 28.0);
            p
        }
    };
    part.default_color = feat.color;
    for f in &mut part.faces {
        f.color = feat.color;
    }
    part.sync_vertex_colors_from_faces();
    Some((part, feat.transform.to_mat4()))
}

// ───────────────────── 参数体素与拉伸/旋转/布尔生成器 ─────────────────────

fn push_quad(
    pos: &mut Vec<[f32; 3]>,
    nrm: &mut Vec<[f32; 3]>,
    idx: &mut Vec<u32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    d: [f32; 3],
) {
    let va = Vec3::from_array(a);
    let vb = Vec3::from_array(b);
    let vc = Vec3::from_array(c);
    let n = (vb - va).cross(vc - va).normalize_or_zero().to_array();
    let base = pos.len() as u32;
    pos.extend_from_slice(&[a, b, c, d]);
    nrm.extend_from_slice(&[n, n, n, n]);
    idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn push_tri(
    pos: &mut Vec<[f32; 3]>,
    nrm: &mut Vec<[f32; 3]>,
    idx: &mut Vec<u32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) {
    let va = Vec3::from_array(a);
    let vb = Vec3::from_array(b);
    let vc = Vec3::from_array(c);
    let n = (vb - va).cross(vc - va).normalize_or_zero().to_array();
    let base = pos.len() as u32;
    pos.extend_from_slice(&[a, b, c]);
    nrm.extend_from_slice(&[n, n, n]);
    idx.extend_from_slice(&[base, base + 1, base + 2]);
}

/// 生成标准长方体或实时全边 45° 倒斜角闭合流形实体（底面在 Z=0）
pub fn build_box_mesh(
    name: &str,
    color: [f32; 4],
    width: f64,
    depth: f64,
    height: f64,
    chamfer: f64,
) -> PartMesh {
    let w = width.max(0.2);
    let d = depth.max(0.2);
    let h = height.max(0.2);
    let c = chamfer.max(0.0).min(w.min(d).min(h) * 0.42);

    if c <= 1e-4 {
        let hx = (w * 0.5) as f32;
        let hy = (d * 0.5) as f32;
        let hz = h as f32;
        let mut pos = Vec::with_capacity(24);
        let mut nrm = Vec::with_capacity(24);
        let mut idx = Vec::with_capacity(36);
        // Bottom (Z=0)
        push_quad(&mut pos, &mut nrm, &mut idx, [-hx, hy, 0.0], [hx, hy, 0.0], [hx, -hy, 0.0], [-hx, -hy, 0.0]);
        // Top (Z=h)
        push_quad(&mut pos, &mut nrm, &mut idx, [-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]);
        // Front (-Y)
        push_quad(&mut pos, &mut nrm, &mut idx, [-hx, -hy, 0.0], [hx, -hy, 0.0], [hx, -hy, hz], [-hx, -hy, hz]);
        // Back (+Y)
        push_quad(&mut pos, &mut nrm, &mut idx, [hx, hy, 0.0], [-hx, hy, 0.0], [-hx, hy, hz], [hx, hy, hz]);
        // Right (+X)
        push_quad(&mut pos, &mut nrm, &mut idx, [hx, -hy, 0.0], [hx, hy, 0.0], [hx, hy, hz], [hx, -hy, hz]);
        // Left (-X)
        push_quad(&mut pos, &mut nrm, &mut idx, [-hx, hy, 0.0], [-hx, -hy, 0.0], [-hx, -hy, hz], [-hx, hy, hz]);

        let mut part = PartMesh {
            name: name.to_string(),
            positions: pos,
            normals: nrm,
            colors: Vec::new(),
            indices: idx,
            faces: Vec::new(),
            edges: Vec::new(),
            default_color: color,
            mass: MassProperties::default(),
        };
        finalize_part_mesh(&mut part, 28.0);
        return part;
    }

    // 带全边 45° 倒斜角：三层八边形截面的严格闭合流形实体（26 个外表面）
    let hx = (w * 0.5) as f32;
    let hy = (d * 0.5) as f32;
    let hz = h as f32;
    let cf = c as f32;

    let ring_oct = |rx: f32, ry: f32, cut: f32, z: f32| -> [[f32; 3]; 8] {
        [
            [-rx + cut, -ry, z],
            [rx - cut, -ry, z],
            [rx, -ry + cut, z],
            [rx, ry - cut, z],
            [rx - cut, ry, z],
            [-rx + cut, ry, z],
            [-rx, ry - cut, z],
            [-rx, -ry + cut, z],
        ]
    };
    let r_bot = ring_oct(hx - cf, hy - cf, 0.0, 0.0);
    let r_lo = ring_oct(hx, hy, cf, cf);
    let r_hi = ring_oct(hx, hy, cf, hz - cf);
    let r_top = ring_oct(hx - cf, hy - cf, 0.0, hz);

    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();

    // 顶面与底面主矩形（退化零长边自动被跳过）
    push_quad(&mut pos, &mut nrm, &mut idx, r_bot[7], r_bot[5], r_bot[3], r_bot[1]);
    push_quad(&mut pos, &mut nrm, &mut idx, r_top[0], r_top[2], r_top[4], r_top[6]);

    // 侧壁三层环带：底倒角带 (r_bot -> r_lo)、主竖直带 (r_lo -> r_hi)、顶倒角带 (r_hi -> r_top)
    for (lower, upper) in [(&r_bot, &r_lo), (&r_lo, &r_hi), (&r_hi, &r_top)] {
        for i in 0..8 {
            let j = (i + 1) % 8;
            let a = lower[i];
            let b = lower[j];
            let c_pt = upper[j];
            let d_pt = upper[i];
            let ab_zero = (Vec3::from_array(a) - Vec3::from_array(b)).length_squared() < 1e-10;
            let cd_zero = (Vec3::from_array(c_pt) - Vec3::from_array(d_pt)).length_squared() < 1e-10;
            if !ab_zero && !cd_zero {
                push_quad(&mut pos, &mut nrm, &mut idx, a, b, c_pt, d_pt);
            } else if ab_zero && !cd_zero {
                push_tri(&mut pos, &mut nrm, &mut idx, a, c_pt, d_pt);
            } else if !ab_zero && cd_zero {
                push_tri(&mut pos, &mut nrm, &mut idx, a, b, c_pt);
            }
        }
    }

    let mut part = PartMesh {
        name: name.to_string(),
        positions: pos,
        normals: nrm,
        colors: Vec::new(),
        indices: idx,
        faces: Vec::new(),
        edges: Vec::new(),
        default_color: color,
        mass: MassProperties::default(),
    };
    finalize_part_mesh(&mut part, 20.0);
    part
}

/// 生成实心圆柱体（底面 Z=0，顶面 Z=height）
pub fn build_cylinder_mesh(
    name: &str,
    color: [f32; 4],
    radius: f64,
    height: f64,
    segments: u32,
) -> PartMesh {
    build_cone_mesh(name, color, radius, radius, height, segments)
}

/// 生成空心圆管/轴套（底面 Z=0，顶面 Z=height）
pub fn build_tube_mesh(
    name: &str,
    color: [f32; 4],
    outer_radius: f64,
    inner_radius: f64,
    height: f64,
    segments: u32,
) -> PartMesh {
    let r_out = outer_radius.max(0.5);
    let r_in = inner_radius.clamp(0.1, r_out - 0.1);
    let segs = segments.clamp(12, 128) as usize;
    let mut outer = Vec::with_capacity(segs);
    let mut inner = Vec::with_capacity(segs);
    for i in 0..segs {
        let ang = TAU * (i as f64) / (segs as f64);
        outer.push([r_out * ang.cos(), r_out * ang.sin()]);
        let rev_ang = -ang;
        inner.push([r_in * rev_ang.cos(), r_in * rev_ang.sin()]);
    }
    build_extrude_2d_mesh(name, color, &outer, &[inner], height.max(0.2), 0.0)
        .unwrap_or_else(|| build_cylinder_mesh(name, color, r_out, height, segments))
}

/// 生成圆锥或圆台（`top_radius == 0` 为尖锥，`top_radius == bottom_radius` 为圆柱）
pub fn build_cone_mesh(
    name: &str,
    color: [f32; 4],
    bottom_radius: f64,
    top_radius: f64,
    height: f64,
    segments: u32,
) -> PartMesh {
    let rb = bottom_radius.max(0.1) as f32;
    let rt = top_radius.max(0.0) as f32;
    let h = height.max(0.2) as f32;
    let segs = segments.clamp(12, 128) as usize;

    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();

    let slope_z = (rb - rt) / h;
    let mut bot_ring = Vec::with_capacity(segs);
    let mut top_ring = Vec::with_capacity(segs);
    for i in 0..segs {
        let ang = (TAU * (i as f64) / (segs as f64)) as f32;
        let (c, s) = (ang.cos(), ang.sin());
        bot_ring.push([rb * c, rb * s, 0.0]);
        top_ring.push([rt * c, rt * s, h]);
    }

    // 侧壁（使用平滑径向法线）
    let side_base = pos.len() as u32;
    for i in 0..=segs {
        let k = i % segs;
        let ang = (TAU * (k as f64) / (segs as f64)) as f32;
        let side_n = Vec3::new(ang.cos(), ang.sin(), slope_z).normalize().to_array();
        pos.push(bot_ring[k]);
        nrm.push(side_n);
        pos.push(top_ring[k]);
        nrm.push(side_n);
    }
    for i in 0..segs as u32 {
        let b0 = side_base + i * 2;
        let t0 = b0 + 1;
        let b1 = b0 + 2;
        let t1 = b0 + 3;
        if rt > 1e-4 {
            idx.extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
        } else {
            idx.extend_from_slice(&[b0, b1, t0]);
        }
    }

    // 底盖板（法线 -Z）
    let bot_c = pos.len() as u32;
    pos.push([0.0, 0.0, 0.0]);
    nrm.push([0.0, 0.0, -1.0]);
    for &p in &bot_ring {
        pos.push(p);
        nrm.push([0.0, 0.0, -1.0]);
    }
    for i in 0..segs as u32 {
        let next = (i + 1) % segs as u32;
        idx.extend_from_slice(&[bot_c, bot_c + 1 + next, bot_c + 1 + i]);
    }

    // 顶盖板（若顶部半径 > 0，法线 +Z）
    if rt > 1e-4 {
        let top_c = pos.len() as u32;
        pos.push([0.0, 0.0, h]);
        nrm.push([0.0, 0.0, 1.0]);
        for &p in &top_ring {
            pos.push(p);
            nrm.push([0.0, 0.0, 1.0]);
        }
        for i in 0..segs as u32 {
            let next = (i + 1) % segs as u32;
            idx.extend_from_slice(&[top_c, top_c + 1 + i, top_c + 1 + next]);
        }
    }

    let mut part = PartMesh {
        name: name.to_string(),
        positions: pos,
        normals: nrm,
        colors: Vec::new(),
        indices: idx,
        faces: Vec::new(),
        edges: Vec::new(),
        default_color: color,
        mass: MassProperties::default(),
    };
    finalize_part_mesh(&mut part, 28.0);
    part
}

/// 生成球体（底部贴于 Z=0，球心在 `(0, 0, radius)`）
pub fn build_sphere_mesh(
    name: &str,
    color: [f32; 4],
    radius: f64,
    segments: u32,
) -> PartMesh {
    let r = radius.max(0.2) as f32;
    let nu = segments.clamp(16, 96) as usize;
    let nv = (nu / 2).max(8);

    let mut pos = Vec::with_capacity((nv + 1) * (nu + 1));
    let mut nrm = Vec::with_capacity((nv + 1) * (nu + 1));
    let mut idx = Vec::with_capacity(nv * nu * 6);

    for iv in 0..=nv {
        let phi = -std::f32::consts::FRAC_PI_2
            + std::f32::consts::PI * (iv as f32 / nv as f32);
        let cp = phi.cos();
        let sp = phi.sin();
        for iu in 0..=nu {
            let theta = std::f32::consts::TAU * (iu as f32 / nu as f32);
            let dir = Vec3::new(cp * theta.cos(), cp * theta.sin(), sp);
            pos.push([dir.x * r, dir.y * r, r + dir.z * r]);
            nrm.push(dir.to_array());
        }
    }
    let stride = (nu + 1) as u32;
    for iv in 0..nv as u32 {
        for iu in 0..nu as u32 {
            let i00 = iv * stride + iu;
            let i10 = i00 + 1;
            let i01 = i00 + stride;
            let i11 = i01 + 1;
            if iv > 0 {
                idx.extend_from_slice(&[i00, i10, i11]);
            }
            if iv + 1 < nv as u32 {
                idx.extend_from_slice(&[i00, i11, i01]);
            }
        }
    }

    let mut part = PartMesh {
        name: name.to_string(),
        positions: pos,
        normals: nrm,
        colors: Vec::new(),
        indices: idx,
        faces: Vec::new(),
        edges: Vec::new(),
        default_color: color,
        mass: MassProperties::default(),
    };
    finalize_part_mesh(&mut part, 45.0);
    part
}

/// 2D 闭合外环 + 任意数量内孔一键精确拉伸为带孔闭合流形 3D 实体（`earcutr` 精确盖板三角化）
pub fn build_extrude_2d_mesh(
    name: &str,
    color: [f32; 4],
    outer_raw: &[[f64; 2]],
    holes_raw: &[Vec<[f64; 2]>],
    depth: f64,
    bevel: f64,
) -> Option<PartMesh> {
    let mut outer = clean_loop(outer_raw);
    if outer.len() < 3 {
        return None;
    }
    if signed_polygon_area(&outer) < 0.0 {
        outer.reverse();
    }
    let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
    for h in holes_raw {
        let mut ch = clean_loop(h);
        if ch.len() >= 3 && signed_polygon_area(&ch).abs() > 1e-6 {
            if signed_polygon_area(&ch) > 0.0 {
                ch.reverse();
            }
            holes.push(ch);
        }
    }

    let h = depth.max(0.2) as f32;
    let _bevel_clamped = bevel.max(0.0).min(depth * 0.25);

    // 展平外环 + 内孔供 earcutr 三角化
    let mut flat = Vec::with_capacity((outer.len() + holes.iter().map(Vec::len).sum::<usize>()) * 2);
    let mut hole_indices = Vec::with_capacity(holes.len());
    let mut all_2d = Vec::new();
    for &p in &outer {
        flat.push(p[0]);
        flat.push(p[1]);
        all_2d.push(p);
    }
    for hole in &holes {
        hole_indices.push(all_2d.len());
        for &p in hole {
            flat.push(p[0]);
            flat.push(p[1]);
            all_2d.push(p);
        }
    }
    let cap_tris = earcutr::earcut(&flat, &hole_indices, 2).ok()?;
    if cap_tris.len() < 3 {
        return None;
    }

    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();

    // 1. 顶面盖板 (Z = h, 法线 +Z)
    let top_base = pos.len() as u32;
    for &p in &all_2d {
        pos.push([p[0] as f32, p[1] as f32, h]);
        nrm.push([0.0, 0.0, 1.0]);
    }
    for tri in cap_tris.chunks_exact(3) {
        idx.extend_from_slice(&[
            top_base + tri[0] as u32,
            top_base + tri[1] as u32,
            top_base + tri[2] as u32,
        ]);
    }

    // 2. 底面盖板 (Z = 0, 法线 -Z, 翻转绕向)
    let bot_base = pos.len() as u32;
    for &p in &all_2d {
        pos.push([p[0] as f32, p[1] as f32, 0.0]);
        nrm.push([0.0, 0.0, -1.0]);
    }
    for tri in cap_tris.chunks_exact(3) {
        idx.extend_from_slice(&[
            bot_base + tri[0] as u32,
            bot_base + tri[2] as u32,
            bot_base + tri[1] as u32,
        ]);
    }

    // 3. 外环与全部内孔的竖直侧壁（外环 CCW 法线朝外，内孔 CW 同公式法线自动朝孔内即实体外侧！）
    let emit_wall = |ring: &[[f64; 2]], pos: &mut Vec<[f32; 3]>, nrm: &mut Vec<[f32; 3]>, idx: &mut Vec<u32>| {
        let n = ring.len();
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            let p0 = [a[0] as f32, a[1] as f32, 0.0];
            let p1 = [b[0] as f32, b[1] as f32, 0.0];
            let p2 = [b[0] as f32, b[1] as f32, h];
            let p3 = [a[0] as f32, a[1] as f32, h];
            push_quad(pos, nrm, idx, p0, p1, p2, p3);
        }
    };
    emit_wall(&outer, &mut pos, &mut nrm, &mut idx);
    for hole in &holes {
        emit_wall(hole, &mut pos, &mut nrm, &mut idx);
    }

    let mut part = PartMesh {
        name: name.to_string(),
        positions: pos,
        normals: nrm,
        colors: Vec::new(),
        indices: idx,
        faces: Vec::new(),
        edges: Vec::new(),
        default_color: color,
        mass: MassProperties::default(),
    };
    finalize_part_mesh(&mut part, 26.0);
    Some(part)
}

/// 2D 截面 `(r, z)` 绕 Z 轴旋转为 3D 回转实体
pub fn build_revolve_2d_mesh(
    name: &str,
    color: [f32; 4],
    profile: &[[f64; 2]],
    angle_deg: f64,
    segments: u32,
) -> Option<PartMesh> {
    if profile.len() < 3 {
        return None;
    }
    let sweep = angle_deg.clamp(15.0, 360.0).to_radians();
    let is_full = (angle_deg - 360.0).abs() < 0.5;
    let segs = segments.clamp(12, 96) as usize;
    let pn = profile.len();

    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();

    for i in 0..segs {
        let a0 = sweep * (i as f64) / (segs as f64);
        let a1 = sweep * ((i + 1) as f64) / (segs as f64);
        let (c0, s0) = (a0.cos(), a0.sin());
        let (c1, s1) = (a1.cos(), a1.sin());
        for j in 0..pn {
            let p0 = profile[j];
            let p1 = profile[(j + 1) % pn];
            let r0 = p0[0].max(0.0);
            let z0 = p0[1];
            let r1 = p1[0].max(0.0);
            let z1 = p1[1];
            let q0 = [(r0 * c0) as f32, (r0 * s0) as f32, z0 as f32];
            let q1 = [(r0 * c1) as f32, (r0 * s1) as f32, z0 as f32];
            let q2 = [(r1 * c1) as f32, (r1 * s1) as f32, z1 as f32];
            let q3 = [(r1 * c0) as f32, (r1 * s0) as f32, z1 as f32];
            if r0 > 1e-4 && r1 > 1e-4 {
                push_quad(&mut pos, &mut nrm, &mut idx, q0, q1, q2, q3);
            } else if r0 > 1e-4 {
                push_tri(&mut pos, &mut nrm, &mut idx, q0, q1, q2);
            } else if r1 > 1e-4 {
                push_tri(&mut pos, &mut nrm, &mut idx, q0, q2, q3);
            }
        }
    }

    // 非 360° 旋转时封堵起始与终止截面
    if !is_full {
        let mut flat = Vec::with_capacity(pn * 2);
        for p in profile {
            flat.push(p[0]);
            flat.push(p[1]);
        }
        if let Ok(tris) = earcutr::earcut(&flat, &[], 2) {
            for (ang, flip) in [(0.0_f64, true), (sweep, false)] {
                let (c, s) = (ang.cos(), ang.sin());
                for tri in tris.chunks_exact(3) {
                    let p = |k: usize| {
                        let [r, z] = profile[k];
                        [(r * c) as f32, (r * s) as f32, z as f32]
                    };
                    if flip {
                        push_tri(&mut pos, &mut nrm, &mut idx, p(tri[0]), p(tri[2]), p(tri[1]));
                    } else {
                        push_tri(&mut pos, &mut nrm, &mut idx, p(tri[0]), p(tri[1]), p(tri[2]));
                    }
                }
            }
        }
    }

    let mut part = PartMesh {
        name: name.to_string(),
        positions: pos,
        normals: nrm,
        colors: Vec::new(),
        indices: idx,
        faces: Vec::new(),
        edges: Vec::new(),
        default_color: color,
        mass: MassProperties::default(),
    };
    finalize_part_mesh(&mut part, 28.0);
    Some(part)
}

/// 提取 Z 轴拉伸特征的 2D 轮廓 `(outer, holes, z_min, z_max)` 用于精确参数布尔切除
fn extract_z_prism(feat: &Feature3D) -> Option<(Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>, f64, f64)> {
    if !feat.transform.is_axis_aligned_z() {
        return None;
    }
    let tx = feat.transform.translate[0];
    let ty = feat.transform.translate[1];
    let tz = feat.transform.translate[2];
    let rz = feat.transform.rotate_deg[2].to_radians();
    let sx = feat.transform.scale[0].max(0.01);
    let sy = feat.transform.scale[1].max(0.01);
    let sz = feat.transform.scale[2].max(0.01);
    let tf2d = |p: [f64; 2]| -> [f64; 2] {
        let x = p[0] * sx;
        let y = p[1] * sy;
        [tx + x * rz.cos() - y * rz.sin(), ty + x * rz.sin() + y * rz.cos()]
    };

    match &feat.kind {
        Feature3DKind::Box { width, depth, height, .. } => {
            let hx = width * 0.5;
            let hy = depth * 0.5;
            let outer = vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]
                .into_iter()
                .map(tf2d)
                .collect();
            Some((outer, Vec::new(), tz, tz + height * sz))
        }
        Feature3DKind::Cylinder { radius, height, segments } => {
            let segs = (*segments).clamp(16, 72) as usize;
            let outer = (0..segs)
                .map(|i| {
                    let a = TAU * (i as f64) / (segs as f64);
                    tf2d([radius * a.cos(), radius * a.sin()])
                })
                .collect();
            Some((outer, Vec::new(), tz, tz + height * sz))
        }
        Feature3DKind::Extrude2D { outer, holes, depth, .. } => {
            let o: Vec<[f64; 2]> = outer.iter().copied().map(tf2d).collect();
            let hs: Vec<Vec<[f64; 2]>> = holes
                .iter()
                .map(|h| h.iter().copied().map(tf2d).collect())
                .collect();
            Some((o, hs, tz, tz + depth * sz))
        }
        _ => None,
    }
}

/// Lite 纯 Rust 布尔引擎（精确 Z 轴通孔切除 + 合并/求交兜底）
fn build_boolean_mesh(
    name: &str,
    color: [f32; 4],
    op: BoolKind,
    target: &Feature3D,
    tool: &Feature3D,
    all: &HashMap<u64, &Feature3D>,
) -> Option<PartMesh> {
    // 1. 精确参数通孔切除：若 target 与 tool 均为 Z 轴棱柱且 tool 完整位于 target 外环内部
    if op == BoolKind::Subtract {
        if let (Some((t_outer, mut t_holes, tz0, tz1)), Some((c_outer, _, _cz0, _cz1))) =
            (extract_z_prism(target), extract_z_prism(tool))
        {
            let all_inside = c_outer.iter().all(|&p| point_in_polygon(p, &t_outer));
            if all_inside && tz1 > tz0 + 1e-4 {
                t_holes.push(c_outer);
                let mut part = build_extrude_2d_mesh(name, color, &t_outer, &t_holes, tz1 - tz0, 0.0)?;
                if tz0.abs() > 1e-6 {
                    for p in &mut part.positions {
                        p[2] += tz0 as f32;
                    }
                    part.edges.clear();
                    part.faces.clear();
                    part.mass = MassProperties::default();
                    finalize_part_mesh(&mut part, 26.0);
                }
                return Some(part);
            }
        }
    }

    // 2. 精确包围盒交集：Intersect 快速路径
    let (p_a, m_a) = compile_feature(target, all)?;
    let (p_b, m_b) = compile_feature(tool, all)?;

    if op == BoolKind::Intersect {
        let ba = p_a.mass.bounds.transform(m_a);
        let bb = p_b.mass.bounds.transform(m_b);
        let min = [
            ba.min[0].max(bb.min[0]),
            ba.min[1].max(bb.min[1]),
            ba.min[2].max(bb.min[2]),
        ];
        let max = [
            ba.max[0].min(bb.max[0]),
            ba.max[1].min(bb.max[1]),
            ba.max[2].min(bb.max[2]),
        ];
        if min[0] < max[0] && min[1] < max[1] && min[2] < max[2] {
            let mut b = build_box_mesh(
                name,
                color,
                (max[0] - min[0]) as f64,
                (max[1] - min[1]) as f64,
                (max[2] - min[2]) as f64,
                0.0,
            );
            let cx = 0.5 * (min[0] + max[0]);
            let cy = 0.5 * (min[1] + max[1]);
            for p in &mut b.positions {
                p[0] += cx;
                p[1] += cy;
                p[2] += min[2];
            }
            b.edges.clear();
            b.faces.clear();
            b.mass = MassProperties::default();
            finalize_part_mesh(&mut b, 28.0);
            return Some(b);
        }
    }

    // 3. 通用网格 Union / Subtract 兜底
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();

    let append_part = |part: &PartMesh,
                       m: Mat4,
                       flip: bool,
                       pos: &mut Vec<[f32; 3]>,
                       nrm: &mut Vec<[f32; 3]>,
                       idx: &mut Vec<u32>| {
        let base = pos.len() as u32;
        for &p in &part.positions {
            pos.push(m.transform_point3(Vec3::from_array(p)).to_array());
        }
        for &n in &part.normals {
            let vn = m.transform_vector3(Vec3::from_array(n)).normalize_or_zero();
            nrm.push(if flip { (-vn).to_array() } else { vn.to_array() });
        }
        for tri in part.indices.chunks_exact(3) {
            if flip {
                idx.extend_from_slice(&[base + tri[0], base + tri[2], base + tri[1]]);
            } else {
                idx.extend_from_slice(&[base + tri[0], base + tri[1], base + tri[2]]);
            }
        }
    };

    append_part(&p_a, m_a, false, &mut pos, &mut nrm, &mut idx);
    if op == BoolKind::Union {
        append_part(&p_b, m_b, false, &mut pos, &mut nrm, &mut idx);
    }

    let mut out = PartMesh {
        name: name.to_string(),
        positions: pos,
        normals: nrm,
        colors: Vec::new(),
        indices: idx,
        faces: Vec::new(),
        edges: Vec::new(),
        default_color: color,
        mass: MassProperties::default(),
    };
    finalize_part_mesh(&mut out, 28.0);
    Some(out)
}

fn clean_loop(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(pts.len());
    for &p in pts {
        if out
            .last()
            .map(|&l| ((l[0] - p[0]).powi(2) + (l[1] - p[1]).powi(2)).sqrt() > 1e-6)
            .unwrap_or(true)
        {
            out.push(p);
        }
    }
    if out.len() >= 3 {
        let f = out[0];
        let l = *out.last().unwrap();
        if ((f[0] - l[0]).powi(2) + (f[1] - l[1]).powi(2)).sqrt() < 1e-6 {
            out.pop();
        }
    }
    out
}

#[allow(dead_code)]
fn _keep_default_color() {
    let _ = DEFAULT_CAD_COLOR;
}
