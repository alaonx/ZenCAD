//! 3D → 2D 三视图自动工程投影（GB/T 第一角法：主视图、俯视图、左视图 + 视图标题与外包标注）。

use std::collections::HashSet;

use glam::Vec3;
use zencad_2d::{Doc2D, Entity2DKind};

use crate::scene::SceneDocument;

/// 将 3D 场景中的可见实体特征棱边自动投影生成标准三视图 `Doc2D`（长对正、高平齐、宽相等）。
pub fn project_scene_to_doc2d(scene: &SceneDocument) -> Doc2D {
    let mut doc = Doc2D::new(format!("{} - 三视图工程图", scene.title));
    if !scene.bounds.is_valid() {
        return doc;
    }

    let bmin = scene.bounds.min;
    let bmax = scene.bounds.max;
    let size_x = (bmax[0] - bmin[0]).max(1.0) as f64;
    let size_y = (bmax[1] - bmin[1]).max(1.0) as f64;
    let size_z = (bmax[2] - bmin[2]).max(1.0) as f64;
    let gap = size_x.max(size_y).max(size_z) * 0.38;
    let gap = gap.max(24.0);

    // 收集世界空间全部可见特征棱边线段
    let mut segs_3d: Vec<(Vec3, Vec3)> = Vec::new();
    for node in &scene.nodes {
        let Some(pidx) = node.part_index else {
            continue;
        };
        if !scene.is_node_effectively_visible(node.id) {
            continue;
        }
        let Some(part) = scene.parts.get(pidx) else {
            continue;
        };
        let wm = node.world_transform;
        for edge in &part.edges {
            for w in edge.points.windows(2) {
                let a = wm.transform_point3(Vec3::from_array(w[0]));
                let b = wm.transform_point3(Vec3::from_array(w[1]));
                if (b - a).length_squared() > 1e-6 {
                    segs_3d.push((a, b));
                }
            }
        }
    }

    // 视图原点排布（规范对齐：主视图在左上，俯视图在主视图正下方，左视图在主视图正右侧）
    // 1. 主视图 (Front): u = x - x0, v = z - z0
    let front_origin = [0.0, 0.0];
    // 2. 俯视图 (Top): u = x - x0, v = -(y - y0) - gap
    let top_origin = [0.0, -gap - size_y];
    // 3. 左视图 (Left): u = size_x + gap + (y1 - y), v = z - z0
    let left_origin = [size_x + gap, 0.0];

    let mut seen_front: HashSet<([i64; 2], [i64; 2])> = HashSet::new();
    let mut seen_top: HashSet<([i64; 2], [i64; 2])> = HashSet::new();
    let mut seen_left: HashSet<([i64; 2], [i64; 2])> = HashSet::new();

    let add_proj_seg = |a: [f64; 2], b: [f64; 2], seen: &mut HashSet<([i64; 2], [i64; 2])>, doc: &mut Doc2D| {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        if dx * dx + dy * dy < 1e-4 {
            return;
        }
        let qa = [(a[0] * 100.0).round() as i64, (a[1] * 100.0).round() as i64];
        let qb = [(b[0] * 100.0).round() as i64, (b[1] * 100.0).round() as i64];
        if qa == qb {
            return;
        }
        let key = if qa < qb { (qa, qb) } else { (qb, qa) };
        if seen.insert(key) {
            doc.add_entity(1, Entity2DKind::Line { p0: a, p1: b });
        }
    };

    for (va, vb) in &segs_3d {
        // 主视图 (+X, +Z)
        let fa = [front_origin[0] + (va.x - bmin[0]) as f64, front_origin[1] + (va.z - bmin[2]) as f64];
        let fb = [front_origin[0] + (vb.x - bmin[0]) as f64, front_origin[1] + (vb.z - bmin[2]) as f64];
        add_proj_seg(fa, fb, &mut seen_front, &mut doc);

        // 俯视图 (+X, +Y 向上翻转映射为 -Y，保持严格长对正)
        let ta = [top_origin[0] + (va.x - bmin[0]) as f64, top_origin[1] + (bmax[1] - va.y) as f64];
        let tb = [top_origin[0] + (vb.x - bmin[0]) as f64, top_origin[1] + (bmax[1] - vb.y) as f64];
        add_proj_seg(ta, tb, &mut seen_top, &mut doc);

        // 左视图 (-Y -> +u, +Z -> +v，保持严格高平齐)
        let la = [left_origin[0] + (bmax[1] - va.y) as f64, left_origin[1] + (va.z - bmin[2]) as f64];
        let lb = [left_origin[0] + (bmax[1] - vb.y) as f64, left_origin[1] + (vb.z - bmin[2]) as f64];
        add_proj_seg(la, lb, &mut seen_left, &mut doc);
    }

    // 视图辅助中心线（图层 2）
    let f_cx = front_origin[0] + size_x * 0.5;
    let f_cy = front_origin[1] + size_z * 0.5;
    doc.add_entity(
        2,
        Entity2DKind::Line {
            p0: [f_cx, top_origin[1] - 8.0],
            p1: [f_cx, front_origin[1] + size_z + 8.0],
        },
    );
    doc.add_entity(
        2,
        Entity2DKind::Line {
            p0: [front_origin[0] - 8.0, f_cy],
            p1: [left_origin[0] + size_y + 8.0, f_cy],
        },
    );

    // 视图标签文字与外包三向尺寸标注（图层 3）
    let txt_h = (size_x.max(size_y).max(size_z) * 0.055).clamp(4.0, 12.0);
    doc.add_entity(
        3,
        Entity2DKind::Text {
            pos: [front_origin[0], front_origin[1] + size_z + txt_h * 1.4],
            content: "主视图 (FRONT)".to_string(),
            height: txt_h,
            rotation: 0.0,
        },
    );
    doc.add_entity(
        3,
        Entity2DKind::Text {
            pos: [top_origin[0], top_origin[1] - txt_h * 2.2],
            content: "俯视图 (TOP)".to_string(),
            height: txt_h,
            rotation: 0.0,
        },
    );
    doc.add_entity(
        3,
        Entity2DKind::Text {
            pos: [left_origin[0], left_origin[1] + size_z + txt_h * 1.4],
            content: "左视图 (LEFT)".to_string(),
            height: txt_h,
            rotation: 0.0,
        },
    );

    // 外包长 L (主视图顶部)、高 H (主视图左侧)、宽 W (俯视图右侧)
    doc.add_entity(
        3,
        Entity2DKind::LinearDim {
            p1: [front_origin[0], front_origin[1] + size_z],
            p2: [front_origin[0] + size_x, front_origin[1] + size_z],
            dim_line_pos: [front_origin[0] + size_x * 0.5, front_origin[1] + size_z + gap * 0.42],
            override_text: None,
        },
    );
    doc.add_entity(
        3,
        Entity2DKind::LinearDim {
            p1: [front_origin[0], front_origin[1]],
            p2: [front_origin[0], front_origin[1] + size_z],
            dim_line_pos: [front_origin[0] - gap * 0.45, front_origin[1] + size_z * 0.5],
            override_text: None,
        },
    );
    doc.add_entity(
        3,
        Entity2DKind::LinearDim {
            p1: [top_origin[0] + size_x, top_origin[1]],
            p2: [top_origin[0] + size_x, top_origin[1] + size_y],
            dim_line_pos: [top_origin[0] + size_x + gap * 0.45, top_origin[1] + size_y * 0.5],
            override_text: None,
        },
    );

    doc
}
