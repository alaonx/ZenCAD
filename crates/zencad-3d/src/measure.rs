//! 3D 精密测量与单面几何速览（点选圆柱读取直径 Ø、两点测距、平行面间距与孔心距）。

use glam::DVec3;

use crate::bvh::{PickHit, SnapKind};
use crate::scene::{AnalyticSurface, EdgeKind, SceneDocument};

#[derive(Debug, Clone)]
pub struct SingleElementInfo {
    pub part_name: String,
    pub surface_label: String,
    pub face_area_mm2: Option<f64>,
    pub diameter_mm: Option<f64>,
    pub radius_mm: Option<f64>,
    pub edge_length_mm: Option<f64>,
    pub snap_kind: SnapKind,
    pub point_mm: [f64; 3],
}

#[derive(Debug, Clone)]
pub struct PairMeasurement {
    pub p1: [f64; 3],
    pub p2: [f64; 3],
    pub point_distance_mm: f64,
    pub delta_xyz_mm: [f64; 3],
    pub relation_label: Option<String>,
    pub relation_value: Option<String>,
}

pub fn inspect_single_hit(doc: &SceneDocument, hit: &PickHit) -> Option<SingleElementInfo> {
    let part = doc.parts.get(hit.part_index)?;
    let world_m = doc.nodes.get(hit.node_id)?.world_transform;

    let mut surface_label = "自由曲面".to_string();
    let mut face_area_mm2 = None;
    let mut diameter_mm = None;
    let mut radius_mm = None;

    if let Some(fidx) = hit.face_index {
        if let Some(face) = part.faces.get(fidx) {
            let ws = face.surface.transformed(world_m);
            surface_label = ws.kind_label().to_string();
            if face.area > 0.0 {
                face_area_mm2 = Some(face.area);
            }
            match ws {
                AnalyticSurface::Cylinder { radius, .. } | AnalyticSurface::Sphere { radius, .. } => {
                    radius_mm = Some(radius);
                    diameter_mm = Some(radius * 2.0);
                }
                _ => {}
            }
        }
    }

    let mut edge_length_mm = None;
    if let Some(eidx) = hit.edge_index {
        if let Some(edge) = part.edges.get(eidx) {
            edge_length_mm = Some(edge.length);
            if radius_mm.is_none() {
                if let EdgeKind::Circle { radius, .. } = edge.kind {
                    radius_mm = Some(radius);
                    diameter_mm = Some(radius * 2.0);
                }
            }
        }
    }

    Some(SingleElementInfo {
        part_name: part.name.clone(),
        surface_label,
        face_area_mm2,
        diameter_mm,
        radius_mm,
        edge_length_mm,
        snap_kind: hit.snap_kind,
        point_mm: [
            hit.snapped_point.x as f64,
            hit.snapped_point.y as f64,
            hit.snapped_point.z as f64,
        ],
    })
}

pub fn measure_pair_hits(doc: &SceneDocument, a: &PickHit, b: &PickHit) -> PairMeasurement {
    let p1 = DVec3::new(
        a.snapped_point.x as f64,
        a.snapped_point.y as f64,
        a.snapped_point.z as f64,
    );
    let p2 = DVec3::new(
        b.snapped_point.x as f64,
        b.snapped_point.y as f64,
        b.snapped_point.z as f64,
    );
    let diff = p2 - p1;

    let surf_a = a.face_index.and_then(|fi| {
        let part = doc.parts.get(a.part_index)?;
        let wm = doc.nodes.get(a.node_id)?.world_transform;
        Some(part.faces.get(fi)?.surface.transformed(wm))
    });
    let surf_b = b.face_index.and_then(|fi| {
        let part = doc.parts.get(b.part_index)?;
        let wm = doc.nodes.get(b.node_id)?.world_transform;
        Some(part.faces.get(fi)?.surface.transformed(wm))
    });

    let mut relation_label = None;
    let mut relation_value = None;
    if let (
        Some(AnalyticSurface::Plane { origin: oa, normal: na }),
        Some(AnalyticSurface::Plane { origin: ob, normal: nb }),
    ) = (surf_a.as_ref(), surf_b.as_ref())
    {
        let n1 = DVec3::from_array(*na).normalize_or_zero();
        let n2 = DVec3::from_array(*nb).normalize_or_zero();
        let deg = n1.dot(n2).clamp(-1.0, 1.0).abs().acos().to_degrees();
        if deg < 0.25 {
            let perp = (DVec3::from_array(*ob) - DVec3::from_array(*oa)).dot(n1).abs();
            relation_label = Some("平行面间距".to_string());
            relation_value = Some(format!("{perp:.3} mm"));
        } else {
            relation_label = Some("两面夹角".to_string());
            relation_value = Some(format!("{deg:.2}°"));
        }
    } else if let (
        Some(AnalyticSurface::Cylinder { origin: oa, axis: aa, radius: ra }),
        Some(AnalyticSurface::Cylinder { origin: ob, axis: ab, radius: rb }),
    ) = (surf_a.as_ref(), surf_b.as_ref())
    {
        let d1 = DVec3::from_array(*aa).normalize_or_zero();
        let d2 = DVec3::from_array(*ab).normalize_or_zero();
        if d1.dot(d2).abs() > 0.9995 {
            let delta = DVec3::from_array(*ob) - DVec3::from_array(*oa);
            let c2c = (delta - d1 * delta.dot(d1)).length();
            relation_label = Some("两孔中心距".to_string());
            relation_value = Some(format!("{c2c:.3} mm (Ø{:.1}/Ø{:.1})", ra * 2.0, rb * 2.0));
        }
    }

    PairMeasurement {
        p1: [p1.x, p1.y, p1.z],
        p2: [p2.x, p2.y, p2.z],
        point_distance_mm: diff.length(),
        delta_xyz_mm: [diff.x.abs(), diff.y.abs(), diff.z.abs()],
        relation_label,
        relation_value,
    }
}
