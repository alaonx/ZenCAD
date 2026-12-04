use rstar::AABB;

use crate::loader::polygon_area;
use crate::model::*;

/// 点选命中结果
#[derive(Debug, Clone, Copy)]
pub struct HitResult {
    pub entity_idx: u32,
    pub layer_idx: u16,
    pub distance: f32,
}

/// 捕捉命中结果
#[derive(Debug, Clone, Copy)]
pub struct SnapResult {
    pub pos_local: [f32; 2],
    pub kind: SnapKind,
    pub distance: f32,
}

/// 文字搜索命中条目
#[derive(Debug, Clone)]
pub struct TextMatch {
    pub space_idx: usize,
    pub text_idx: usize,
    pub entity_idx: u32,
    pub layer_idx: u16,
    pub text: String,
    pub center: [f32; 2],
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
}

/// 在指定空间内点选距离 `point` 最近的可见图元（`tolerance` 为世界/局部坐标容差）
pub fn hit_test_space(
    space: &CadSpace,
    layer_visible: &[bool],
    point: [f32; 2],
    tolerance: f32,
) -> Option<HitResult> {
    let env = AABB::from_corners(
        [point[0] - tolerance, point[1] - tolerance],
        [point[0] + tolerance, point[1] + tolerance],
    );

    let mut best: Option<HitResult> = None;

    for item in space.rtree.locate_in_envelope_intersecting(env) {
        if !layer_visible.get(item.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let dist = match item.kind {
            SpatialItemKind::Segment => {
                let seg = &space.segments[item.index as usize];
                point_to_segment_dist(point, seg.p0, seg.p1)
            }
            SpatialItemKind::Text | SpatialItemKind::FillEntity => {
                point_to_aabb_dist(point, item.min, item.max) + tolerance * 0.25
            }
        };

        if dist <= tolerance {
            if best.map(|b| dist < b.distance).unwrap_or(true) {
                best = Some(HitResult {
                    entity_idx: item.entity_idx,
                    layer_idx: item.layer_idx,
                    distance: dist,
                });
            }
        }
    }

    best
}

/// 在指定空间内查询距离 `point` 最近的对象捕捉点（OSNAP：端点 / 中点 / 圆心 / 象限点）
pub fn find_snap_point(
    space: &CadSpace,
    layer_visible: &[bool],
    point: [f32; 2],
    tolerance: f32,
) -> Option<SnapResult> {
    let env = AABB::from_corners(
        [point[0] - tolerance, point[1] - tolerance],
        [point[0] + tolerance, point[1] + tolerance],
    );

    let mut best: Option<SnapResult> = None;
    for s in space.snap_tree.locate_in_envelope_intersecting(env) {
        if !layer_visible.get(s.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let dx = s.pos[0] - point[0];
        let dy = s.pos[1] - point[1];
        let d = (dx * dx + dy * dy).sqrt();
        if d <= tolerance {
            // 同等距离时优先端点/圆心，其次中点/象限点
            let priority = |k: SnapKind| match k {
                SnapKind::Endpoint => 0,
                SnapKind::Center => 1,
                SnapKind::Midpoint => 2,
                SnapKind::Quadrant => 3,
            };
            let better = match best {
                None => true,
                Some(b) => {
                    if (d - b.distance).abs() < tolerance * 0.08 {
                        priority(s.kind) < priority(b.kind)
                    } else {
                        d < b.distance
                    }
                }
            };
            if better {
                best = Some(SnapResult {
                    pos_local: s.pos,
                    kind: s.kind,
                    distance: d,
                });
            }
        }
    }
    best
}

/// 在指定空间内搜索文字（忽略大小写子串匹配，支持中文）
pub fn search_texts_in_space(
    space: &CadSpace,
    space_idx: usize,
    layer_visible: &[bool],
    query: &str,
    include_hidden_layers: bool,
) -> Vec<TextMatch> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut results = Vec::new();
    for (text_idx, item) in space.texts.iter().enumerate() {
        if !include_hidden_layers
            && !layer_visible.get(item.layer_idx as usize).copied().unwrap_or(true)
        {
            continue;
        }
        if item.text.to_lowercase().contains(&q) {
            results.push(TextMatch {
                space_idx,
                text_idx,
                entity_idx: item.entity_idx,
                layer_idx: item.layer_idx,
                text: item.text.clone(),
                center: [
                    0.5 * (item.bounds_min[0] + item.bounds_max[0]),
                    0.5 * (item.bounds_min[1] + item.bounds_max[1]),
                ],
                bounds_min: item.bounds_min,
                bounds_max: item.bounds_max,
            });
        }
    }
    results
}

/// 高精度 f64 两点测距结果
#[derive(Debug, Clone, Copy)]
pub struct DistanceMeasurement {
    pub distance: f64,
    pub dx: f64,
    pub dy: f64,
    pub angle_deg: f64,
}

pub fn measure_distance(space: &CadSpace, p0_local: [f32; 2], p1_local: [f32; 2]) -> DistanceMeasurement {
    let w0 = space.local_to_world(p0_local);
    let w1 = space.local_to_world(p1_local);
    let dx = w1[0] - w0[0];
    let dy = w1[1] - w0[1];
    let distance = (dx * dx + dy * dy).sqrt();
    let angle_deg = dy.atan2(dx).to_degrees();
    DistanceMeasurement {
        distance,
        dx,
        dy,
        angle_deg,
    }
}

/// 高精度 f64 多边形面积与周长结果
#[derive(Debug, Clone, Copy)]
pub struct AreaMeasurement {
    pub area: f64,
    pub perimeter: f64,
}

pub fn measure_polygon_area(space: &CadSpace, pts_local: &[[f32; 2]]) -> AreaMeasurement {
    if pts_local.len() < 2 {
        return AreaMeasurement {
            area: 0.0,
            perimeter: 0.0,
        };
    }
    let world: Vec<[f64; 2]> = pts_local.iter().map(|&p| space.local_to_world(p)).collect();
    let mut perimeter = 0.0;
    let n = world.len();
    for i in 0..n {
        let a = world[i];
        let b = world[(i + 1) % n];
        if n == 2 && i == 1 {
            break;
        }
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        perimeter += (dx * dx + dy * dy).sqrt();
    }
    let area = if n >= 3 {
        polygon_area(&world).abs()
    } else {
        0.0
    };
    AreaMeasurement { area, perimeter }
}

/// 将任意 2D 简单多边形（含凹多边形）三角剖分，返回三角形顶点索引（3 个一组）
pub fn triangulate_polygon_2d(pts: &[[f32; 2]]) -> Vec<usize> {
    if pts.len() < 3 {
        return Vec::new();
    }
    let mut flat = Vec::with_capacity(pts.len() * 2);
    for p in pts {
        flat.push(p[0] as f64);
        flat.push(p[1] as f64);
    }
    earcutr::earcut(&flat, &[], 2).unwrap_or_default()
}

fn point_to_segment_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len2 = abx * abx + aby * aby;
    if len2 < 1e-12 {
        let dx = p[0] - a[0];
        let dy = p[1] - a[1];
        return (dx * dx + dy * dy).sqrt();
    }
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len2).clamp(0.0, 1.0);
    let px = a[0] + t * abx;
    let py = a[1] + t * aby;
    let dx = p[0] - px;
    let dy = p[1] - py;
    (dx * dx + dy * dy).sqrt()
}

fn point_to_aabb_dist(p: [f32; 2], min: [f32; 2], max: [f32; 2]) -> f32 {
    let dx = (min[0] - p[0]).max(0.0).max(p[0] - max[0]);
    let dy = (min[1] - p[1]).max(0.0).max(p[1] - max[1]);
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstar::RTree;

    fn dummy_space(origin: [f64; 2]) -> CadSpace {
        CadSpace {
            name: "Model".to_string(),
            is_model: true,
            origin,
            bounds_min: [-50.0, -50.0],
            bounds_max: [50.0, 50.0],
            paper_size: None,
            segments: Vec::new(),
            segment_chunks: Vec::new(),
            fill_vertices: Vec::new(),
            texts: Vec::new(),
            entities: Vec::new(),
            viewports: Vec::new(),
            rtree: RTree::new(),
            snap_tree: RTree::new(),
        }
    }

    #[test]
    fn test_large_coord_measurement_precision() {
        let sp = dummy_space([500_000.0, 3_200_000.0]);
        let d = measure_distance(&sp, [0.0, 0.0], [30.0, 40.0]);
        assert!((d.distance - 50.0).abs() < 1e-6);
        assert!((d.dx - 30.0).abs() < 1e-6);
        assert!((d.dy - 40.0).abs() < 1e-6);

        let a = measure_polygon_area(&sp, &[[0.0, 0.0], [100.0, 0.0], [100.0, 50.0], [0.0, 50.0]]);
        assert!((a.area - 5000.0).abs() < 1e-4);
        assert!((a.perimeter - 300.0).abs() < 1e-4);
    }
}
