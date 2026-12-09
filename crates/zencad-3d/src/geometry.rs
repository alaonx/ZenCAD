//! 网格法线补全、闭合流形体积计算、二面角锐边提取与解析面聚类（支持点击网格读圆柱直径 Ø）。

use std::collections::HashMap;

use glam::{DVec3, Vec3};

use crate::scene::{
    Aabb, AnalyticSurface, EdgeKind, EdgePolyline, FaceSpan, MassProperties, PartMesh,
};

pub const DEFAULT_CAD_COLOR: [f32; 4] = [0.76, 0.79, 0.84, 1.0];

pub const PART_PALETTE: &[[f32; 4]] = &[
    [0.75, 0.79, 0.85, 1.0],
    [0.58, 0.72, 0.88, 1.0],
    [0.68, 0.80, 0.74, 1.0],
    [0.86, 0.76, 0.64, 1.0],
    [0.78, 0.72, 0.84, 1.0],
    [0.64, 0.78, 0.82, 1.0],
];

pub fn finalize_part_mesh(part: &mut PartMesh, crease_angle_deg: f32) {
    if part.positions.is_empty() || part.indices.len() < 3 {
        part.mass = MassProperties::default();
        return;
    }
    let rem = part.indices.len() % 3;
    if rem != 0 {
        part.indices.truncate(part.indices.len() - rem);
    }
    if part.normals.len() != part.positions.len() {
        part.normals = compute_vertex_normals(&part.positions, &part.indices);
    }
    if !part.mass.bounds.is_valid() || part.mass.surface_area_mm2 <= 0.0 {
        part.mass = compute_mesh_mass_properties(&part.positions, &part.indices);
    }
    if part.edges.is_empty() {
        part.edges = extract_crease_edges(&part.positions, &part.indices, crease_angle_deg);
    }
    if part.faces.is_empty() {
        let (reordered, faces) =
            segment_mesh_into_analytic_faces(&part.positions, &part.indices, part.default_color);
        if !faces.is_empty() {
            part.indices = reordered;
            part.faces = faces;
        } else {
            part.faces.push(FaceSpan {
                tri_start: 0,
                tri_count: (part.indices.len() / 3) as u32,
                color: part.default_color,
                surface: AnalyticSurface::Freeform,
                area: part.mass.surface_area_mm2,
            });
        }
    }
    part.sync_vertex_colors_from_faces();
}

pub fn compute_vertex_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![Vec3::ZERO; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
            continue;
        }
        let p0 = Vec3::from_array(positions[i0]);
        let p1 = Vec3::from_array(positions[i1]);
        let p2 = Vec3::from_array(positions[i2]);
        let n = (p1 - p0).cross(p2 - p0);
        acc[i0] += n;
        acc[i1] += n;
        acc[i2] += n;
    }
    acc.into_iter()
        .map(|n| {
            let l = n.length();
            if l > 1e-12 { (n / l).to_array() } else { [0.0, 0.0, 1.0] }
        })
        .collect()
}

fn quantize_pos(p: [f32; 3], scale: f64) -> [i64; 3] {
    [
        (p[0] as f64 * scale).round() as i64,
        (p[1] as f64 * scale).round() as i64,
        (p[2] as f64 * scale).round() as i64,
    ]
}

pub fn compute_mesh_mass_properties(positions: &[[f32; 3]], indices: &[u32]) -> MassProperties {
    let mut bounds = Aabb::empty();
    for &p in positions {
        bounds.include_point(p);
    }
    if !bounds.is_valid() || indices.len() < 3 {
        return MassProperties::default();
    }

    let origin = DVec3::new(
        bounds.center().x as f64,
        bounds.center().y as f64,
        bounds.center().z as f64,
    );
    let mut signed_vol6 = 0.0_f64;
    let mut area_sum = 0.0_f64;
    let mut com_num = DVec3::ZERO;
    let mut area_com_num = DVec3::ZERO;

    let diag = bounds.diagonal().max(1e-3) as f64;
    let q_scale = (1e5 / diag).clamp(10.0, 1e5);
    let mut edge_counts: HashMap<([i64; 3], [i64; 3]), u32> =
        HashMap::with_capacity(indices.len());

    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
            continue;
        }
        let v0 = DVec3::new(
            positions[i0][0] as f64,
            positions[i0][1] as f64,
            positions[i0][2] as f64,
        ) - origin;
        let v1 = DVec3::new(
            positions[i1][0] as f64,
            positions[i1][1] as f64,
            positions[i1][2] as f64,
        ) - origin;
        let v2 = DVec3::new(
            positions[i2][0] as f64,
            positions[i2][1] as f64,
            positions[i2][2] as f64,
        ) - origin;

        let cross = (v1 - v0).cross(v2 - v0);
        let tri_area = 0.5 * cross.length();
        area_sum += tri_area;
        area_com_num += (v0 + v1 + v2) * (tri_area / 3.0);

        let tet_v6 = v0.dot(v1.cross(v2));
        signed_vol6 += tet_v6;
        com_num += (v0 + v1 + v2) * (tet_v6 * 0.25);

        let q = [
            quantize_pos(positions[i0], q_scale),
            quantize_pos(positions[i1], q_scale),
            quantize_pos(positions[i2], q_scale),
        ];
        for (a, b) in [(q[0], q[1]), (q[1], q[2]), (q[2], q[0])] {
            if a == b {
                continue;
            }
            let key = if a < b { (a, b) } else { (b, a) };
            *edge_counts.entry(key).or_insert(0) += 1;
        }
    }

    let open_edges = edge_counts.values().filter(|&&c| c == 1).count();
    let is_closed = !edge_counts.is_empty() && open_edges == 0;
    let volume_mm3 = (signed_vol6 / 6.0).abs();

    let center_of_mass = if is_closed && signed_vol6.abs() > 1e-12 {
        origin + com_num / signed_vol6
    } else if area_sum > 1e-12 {
        origin + area_com_num / area_sum
    } else {
        origin
    };

    MassProperties {
        bounds,
        volume_mm3: if is_closed { volume_mm3 } else { 0.0 },
        surface_area_mm2: area_sum,
        center_of_mass: [center_of_mass.x, center_of_mass.y, center_of_mass.z],
        is_solid_volume: is_closed,
    }
}

pub fn extract_crease_edges(
    positions: &[[f32; 3]],
    indices: &[u32],
    crease_angle_deg: f32,
) -> Vec<EdgePolyline> {
    let mut bounds = Aabb::empty();
    for &p in positions {
        bounds.include_point(p);
    }
    if !bounds.is_valid() || indices.len() < 3 {
        return Vec::new();
    }
    let diag = bounds.diagonal().max(1e-3) as f64;
    let q_scale = (1e5 / diag).clamp(10.0, 1e5);
    let cos_thresh = crease_angle_deg.to_radians().cos();

    struct EdgeAdj {
        p0: [f32; 3],
        p1: [f32; 3],
        n0: Vec3,
        n1: Option<Vec3>,
        count: u32,
    }

    let mut map: HashMap<([i64; 3], [i64; 3]), EdgeAdj> = HashMap::with_capacity(indices.len());
    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
            continue;
        }
        let p = [positions[i0], positions[i1], positions[i2]];
        let v0 = Vec3::from_array(p[0]);
        let v1 = Vec3::from_array(p[1]);
        let v2 = Vec3::from_array(p[2]);
        let fnrm = (v1 - v0).cross(v2 - v0).normalize_or_zero();
        if fnrm.length_squared() < 1e-8 {
            continue;
        }
        let q = [
            quantize_pos(p[0], q_scale),
            quantize_pos(p[1], q_scale),
            quantize_pos(p[2], q_scale),
        ];
        for (a_idx, b_idx) in [(0, 1), (1, 2), (2, 0)] {
            if q[a_idx] == q[b_idx] {
                continue;
            }
            let (ka, kb, pa, pb) = if q[a_idx] < q[b_idx] {
                (q[a_idx], q[b_idx], p[a_idx], p[b_idx])
            } else {
                (q[b_idx], q[a_idx], p[b_idx], p[a_idx])
            };
            map.entry((ka, kb))
                .and_modify(|e| {
                    if e.n1.is_none() {
                        e.n1 = Some(fnrm);
                    }
                    e.count += 1;
                })
                .or_insert(EdgeAdj {
                    p0: pa,
                    p1: pb,
                    n0: fnrm,
                    n1: None,
                    count: 1,
                });
        }
    }

    let mut sharp_segs = Vec::new();
    for ((ka, kb), e) in map {
        let is_feature = match e.n1 {
            None => true,
            Some(n1) => e.count > 2 || e.n0.dot(n1) < cos_thresh,
        };
        if is_feature {
            sharp_segs.push((ka, kb, e.p0, e.p1));
        }
    }

    chain_edge_segments(&sharp_segs)
}

fn chain_edge_segments(
    segs: &[([i64; 3], [i64; 3], [f32; 3], [f32; 3])],
) -> Vec<EdgePolyline> {
    if segs.is_empty() {
        return Vec::new();
    }
    let mut adj: HashMap<[i64; 3], Vec<usize>> = HashMap::with_capacity(segs.len());
    for (idx, &(ka, kb, _, _)) in segs.iter().enumerate() {
        adj.entry(ka).or_default().push(idx);
        adj.entry(kb).or_default().push(idx);
    }

    let mut visited = vec![false; segs.len()];
    let mut polylines = Vec::new();

    for start_idx in 0..segs.len() {
        if visited[start_idx] {
            continue;
        }
        visited[start_idx] = true;
        let (ka, kb, pa, pb) = segs[start_idx];
        let mut keys = vec![ka, kb];
        let mut pts = vec![pa, pb];

        for _dir in 0..2 {
            loop {
                let tail = *keys.last().unwrap();
                let Some(inc) = adj.get(&tail) else { break };
                if inc.len() != 2 {
                    break;
                }
                let Some(si) = inc.iter().copied().find(|&si| !visited[si]) else {
                    break;
                };
                visited[si] = true;
                let (sa, sb, spa, spb) = segs[si];
                if sa == tail {
                    keys.push(sb);
                    pts.push(spb);
                } else {
                    keys.push(sa);
                    pts.push(spa);
                }
            }
            keys.reverse();
            pts.reverse();
        }

        let length: f64 = pts
            .windows(2)
            .map(|w| (Vec3::from_array(w[1]) - Vec3::from_array(w[0])).length() as f64)
            .sum();
        let kind = classify_polyline_edge(&pts);
        polylines.push(EdgePolyline {
            points: pts,
            kind,
            length,
        });
    }
    polylines
}

fn classify_polyline_edge(pts: &[[f32; 3]]) -> EdgeKind {
    if pts.len() <= 2 {
        return EdgeKind::Line;
    }
    let p0 = DVec3::new(pts[0][0] as f64, pts[0][1] as f64, pts[0][2] as f64);
    let pn = DVec3::new(
        pts.last().unwrap()[0] as f64,
        pts.last().unwrap()[1] as f64,
        pts.last().unwrap()[2] as f64,
    );
    let chord = pn - p0;
    if chord.length() > 1e-6 {
        let dir = chord.normalize();
        let max_dev = pts
            .iter()
            .map(|p| {
                let v = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) - p0;
                (v - dir * v.dot(dir)).length()
            })
            .fold(0.0_f64, f64::max);
        if max_dev < chord.length() * 1e-3 {
            return EdgeKind::Line;
        }
    }
    if pts.len() >= 6 {
        if let Some((center, normal, radius)) = fit_3d_circle(pts) {
            return EdgeKind::Circle {
                center: [center.x, center.y, center.z],
                normal: [normal.x, normal.y, normal.z],
                radius,
            };
        }
    }
    EdgeKind::Curve
}

fn fit_3d_circle(pts: &[[f32; 3]]) -> Option<(DVec3, DVec3, f64)> {
    let n = pts.len();
    let unique_n = if (Vec3::from_array(pts[0]) - Vec3::from_array(pts[n - 1])).length() < 1e-4 {
        n - 1
    } else {
        n
    };
    if unique_n < 5 {
        return None;
    }
    let a = DVec3::new(pts[0][0] as f64, pts[0][1] as f64, pts[0][2] as f64);
    let b = DVec3::new(
        pts[unique_n / 3][0] as f64,
        pts[unique_n / 3][1] as f64,
        pts[unique_n / 3][2] as f64,
    );
    let c = DVec3::new(
        pts[(2 * unique_n) / 3][0] as f64,
        pts[(2 * unique_n) / 3][1] as f64,
        pts[(2 * unique_n) / 3][2] as f64,
    );
    let ab = b - a;
    let ac = c - a;
    let normal_raw = ab.cross(ac);
    let area2 = normal_raw.length();
    if area2 < 1e-8 {
        return None;
    }
    let normal = normal_raw / area2;
    let ab2 = ab.length_squared();
    let ac2 = ac.length_squared();
    let denom = 2.0 * normal_raw.length_squared();
    let center = a + (normal_raw.cross(ab) * ac2 + ac.cross(normal_raw) * ab2) / denom;
    let radius = (a - center).length();
    if !radius.is_finite() || radius < 1e-4 || radius > 1e6 {
        return None;
    }
    let tol_plane = (radius * 0.01).max(1e-3);
    let tol_rad = (radius * 0.015).max(1e-3);
    for p in &pts[..unique_n] {
        let v = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) - center;
        if v.dot(normal).abs() > tol_plane || (v.length() - radius).abs() > tol_rad {
            return None;
        }
    }
    Some((center, normal, radius))
}

fn segment_mesh_into_analytic_faces(
    positions: &[[f32; 3]],
    indices: &[u32],
    default_color: [f32; 4],
) -> (Vec<u32>, Vec<FaceSpan>) {
    let tri_count = indices.len() / 3;
    if tri_count == 0 || tri_count > 120_000 {
        return (
            indices.to_vec(),
            vec![FaceSpan {
                tri_start: 0,
                tri_count: tri_count as u32,
                color: default_color,
                surface: AnalyticSurface::Freeform,
                area: 0.0,
            }],
        );
    }

    let mut bounds = Aabb::empty();
    for &p in positions {
        bounds.include_point(p);
    }
    let diag = bounds.diagonal().max(1e-3) as f64;
    let q_scale = (1e5 / diag).clamp(10.0, 1e5);

    let mut tri_normals = Vec::with_capacity(tri_count);
    let mut tri_areas = Vec::with_capacity(tri_count);
    let mut edge_to_tris: HashMap<([i64; 3], [i64; 3]), Vec<usize>> =
        HashMap::with_capacity(tri_count * 2);

    for (t, tri) in indices.chunks_exact(3).enumerate() {
        let p0 = Vec3::from_array(positions[tri[0] as usize]);
        let p1 = Vec3::from_array(positions[tri[1] as usize]);
        let p2 = Vec3::from_array(positions[tri[2] as usize]);
        let cr = (p1 - p0).cross(p2 - p0);
        let len = cr.length();
        tri_areas.push((0.5 * len) as f64);
        tri_normals.push(if len > 1e-12 { cr / len } else { Vec3::Z });

        let q = [
            quantize_pos(positions[tri[0] as usize], q_scale),
            quantize_pos(positions[tri[1] as usize], q_scale),
            quantize_pos(positions[tri[2] as usize], q_scale),
        ];
        for (a, b) in [(q[0], q[1]), (q[1], q[2]), (q[2], q[0])] {
            if a == b {
                continue;
            }
            let key = if a < b { (a, b) } else { (b, a) };
            edge_to_tris.entry(key).or_default().push(t);
        }
    }

    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); tri_count];
    for list in edge_to_tris.values() {
        if list.len() == 2 {
            neighbors[list[0]].push(list[1]);
            neighbors[list[1]].push(list[0]);
        }
    }

    let smooth_cos = 26.0_f32.to_radians().cos();
    let mut visited = vec![false; tri_count];
    let mut reordered = Vec::with_capacity(indices.len());
    let mut faces = Vec::new();
    let mut stack = Vec::new();

    for start in 0..tri_count {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        stack.clear();
        stack.push(start);
        let mut group = Vec::new();
        let mut area_sum = 0.0_f64;

        while let Some(t) = stack.pop() {
            group.push(t);
            area_sum += tri_areas[t];
            let nt = tri_normals[t];
            for &nb in &neighbors[t] {
                if !visited[nb] && nt.dot(tri_normals[nb]) >= smooth_cos {
                    visited[nb] = true;
                    stack.push(nb);
                }
            }
        }

        let surface = fit_group_surface(positions, indices, &tri_normals, &tri_areas, &group);
        let tri_start = (reordered.len() / 3) as u32;
        for &t in &group {
            reordered.push(indices[t * 3]);
            reordered.push(indices[t * 3 + 1]);
            reordered.push(indices[t * 3 + 2]);
        }
        faces.push(FaceSpan {
            tri_start,
            tri_count: group.len() as u32,
            color: default_color,
            surface,
            area: area_sum,
        });
    }

    (reordered, faces)
}

fn fit_group_surface(
    positions: &[[f32; 3]],
    indices: &[u32],
    tri_normals: &[Vec3],
    tri_areas: &[f64],
    group: &[usize],
) -> AnalyticSurface {
    if group.is_empty() {
        return AnalyticSurface::Freeform;
    }

    let mut avg_n = DVec3::ZERO;
    let mut avg_p = DVec3::ZERO;
    let mut area_total = 0.0_f64;
    for &t in group {
        let a = tri_areas[t].max(1e-9);
        let n = tri_normals[t];
        avg_n += DVec3::new(n.x as f64, n.y as f64, n.z as f64) * a;
        let p0 = positions[indices[t * 3] as usize];
        let p1 = positions[indices[t * 3 + 1] as usize];
        let p2 = positions[indices[t * 3 + 2] as usize];
        let c = DVec3::new(
            (p0[0] + p1[0] + p2[0]) as f64 / 3.0,
            (p0[1] + p1[1] + p2[1]) as f64 / 3.0,
            (p0[2] + p1[2] + p2[2]) as f64 / 3.0,
        );
        avg_p += c * a;
        area_total += a;
    }

    if avg_n.length() > 1e-12 && area_total > 1e-12 {
        let n_unit = avg_n.normalize();
        let origin = avg_p / area_total;
        let cos_plane = 1.5_f64.to_radians().cos();
        let all_parallel = group.iter().all(|&t| {
            let tn = tri_normals[t];
            DVec3::new(tn.x as f64, tn.y as f64, tn.z as f64).dot(n_unit) >= cos_plane
        });
        if all_parallel {
            let max_dist = group
                .iter()
                .flat_map(|&t| {
                    [
                        positions[indices[t * 3] as usize],
                        positions[indices[t * 3 + 1] as usize],
                        positions[indices[t * 3 + 2] as usize],
                    ]
                })
                .map(|p| {
                    (DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) - origin)
                        .dot(n_unit)
                        .abs()
                })
                .fold(0.0_f64, f64::max);
            let tol = (area_total.sqrt() * 2e-3).max(1e-3);
            if max_dist <= tol {
                return AnalyticSurface::Plane {
                    origin: [origin.x, origin.y, origin.z],
                    normal: [n_unit.x, n_unit.y, n_unit.z],
                };
            }
        }
    }

    if group.len() >= 6 {
        if let Some(cyl) = fit_cylinder_from_triangles(positions, indices, tri_normals, group) {
            return cyl;
        }
    }
    AnalyticSurface::Freeform
}

fn fit_cylinder_from_triangles(
    positions: &[[f32; 3]],
    indices: &[u32],
    tri_normals: &[Vec3],
    group: &[usize],
) -> Option<AnalyticSurface> {
    let n0 = tri_normals[group[0]];
    let mut best_dot = 1.0_f32;
    let mut n1 = n0;
    for &t in group.iter().skip(1) {
        let d = tri_normals[t].dot(n0).abs();
        if d < best_dot {
            best_dot = d;
            n1 = tri_normals[t];
        }
    }
    if best_dot > 0.985 {
        return None;
    }
    let axis_f32 = n0.cross(n1).normalize_or_zero();
    if axis_f32.length_squared() < 0.5 {
        return None;
    }
    let axis = DVec3::new(axis_f32.x as f64, axis_f32.y as f64, axis_f32.z as f64).normalize();
    let sin_tol = 3.0_f64.to_radians().sin();
    for &t in group {
        let tn = tri_normals[t];
        if DVec3::new(tn.x as f64, tn.y as f64, tn.z as f64).dot(axis).abs() > sin_tol {
            return None;
        }
    }

    let helper = if axis.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
    let u = axis.cross(helper).normalize();
    let v = axis.cross(u).normalize();

    let mut proj_2d = Vec::with_capacity(group.len() * 3);
    let mut avg_axial = 0.0_f64;
    for &t in group {
        for k in 0..3 {
            let p = positions[indices[t * 3 + k] as usize];
            let pd = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
            proj_2d.push((pd.dot(u), pd.dot(v)));
            avg_axial += pd.dot(axis);
        }
    }
    avg_axial /= proj_2d.len() as f64;

    let p_a = proj_2d[0];
    let p_b = *proj_2d.iter().max_by(|x, y| {
        let da = (x.0 - p_a.0).powi(2) + (x.1 - p_a.1).powi(2);
        let db = (y.0 - p_a.0).powi(2) + (y.1 - p_a.1).powi(2);
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })?;
    let p_c = *proj_2d.iter().max_by(|x, y| {
        let aa = ((p_b.0 - p_a.0) * (x.1 - p_a.1) - (p_b.1 - p_a.1) * (x.0 - p_a.0)).abs();
        let ab = ((p_b.0 - p_a.0) * (y.1 - p_a.1) - (p_b.1 - p_a.1) * (y.0 - p_a.0)).abs();
        aa.partial_cmp(&ab).unwrap_or(std::cmp::Ordering::Equal)
    })?;

    let (cx, cy, r) = circumcircle_2d(p_a, p_b, p_c)?;
    if !r.is_finite() || r < 1e-4 || r > 1e6 {
        return None;
    }
    let tol = (r * 0.015).max(1e-3);
    for &(px, py) in &proj_2d {
        if (((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r).abs() > tol {
            return None;
        }
    }
    let origin = u * cx + v * cy + axis * avg_axial;
    Some(AnalyticSurface::Cylinder {
        origin: [origin.x, origin.y, origin.z],
        axis: [axis.x, axis.y, axis.z],
        radius: r,
    })
}

fn circumcircle_2d(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<(f64, f64, f64)> {
    let d = 2.0 * (a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
    if d.abs() < 1e-10 {
        return None;
    }
    let a2 = a.0 * a.0 + a.1 * a.1;
    let b2 = b.0 * b.0 + b.1 * b.1;
    let c2 = c.0 * c.0 + c.1 * c.1;
    let ux = (a2 * (b.1 - c.1) + b2 * (c.1 - a.1) + c2 * (a.1 - b.1)) / d;
    let uy = (a2 * (c.0 - b.0) + b2 * (a.0 - c.0) + c2 * (b.0 - a.0)) / d;
    let r = ((a.0 - ux).powi(2) + (a.1 - uy).powi(2)).sqrt();
    Some((ux, uy, r))
}
