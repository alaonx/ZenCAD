//! 3D 场景 BVH 射线拾取与圆心/顶点/边中点智能捕捉。

use glam::{Mat4, Vec3};

use crate::scene::{Aabb, EdgeKind, SceneDocument};

#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl Ray {
    pub fn new(origin: Vec3, dir: Vec3) -> Self {
        Self {
            origin,
            dir: dir.normalize_or_zero(),
        }
    }

    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapKind {
    SurfacePoint,
    Vertex,
    EdgeMidpoint,
    CircleCenter,
}

impl SnapKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::SurfacePoint => "表面点",
            Self::Vertex => "顶点",
            Self::EdgeMidpoint => "边中点",
            Self::CircleCenter => "圆心",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PickHit {
    pub node_id: usize,
    pub feature_id: Option<u64>,
    pub part_index: usize,
    pub face_index: Option<usize>,
    pub triangle_index: u32,
    pub distance: f32,
    pub world_point: Vec3,
    pub world_normal: Vec3,
    pub snapped_point: Vec3,
    pub snap_kind: SnapKind,
    pub edge_index: Option<usize>,
}

#[derive(Debug, Clone)]
struct BvhNode {
    bounds: Aabb,
    left: u32,
    right: u32,
    tri_start: u32,
    tri_count: u32,
}

#[derive(Debug, Clone)]
pub struct PartBvh {
    nodes: Vec<BvhNode>,
    tri_order: Vec<u32>,
}

impl PartBvh {
    pub fn build(positions: &[[f32; 3]], indices: &[u32]) -> Self {
        let tri_count = indices.len() / 3;
        if tri_count == 0 {
            return Self {
                nodes: Vec::new(),
                tri_order: Vec::new(),
            };
        }
        let mut tri_order: Vec<u32> = (0..tri_count as u32).collect();
        let mut centroids = Vec::with_capacity(tri_count);
        let mut tri_aabbs = Vec::with_capacity(tri_count);

        for t in 0..tri_count {
            let p0 = positions[indices[t * 3] as usize];
            let p1 = positions[indices[t * 3 + 1] as usize];
            let p2 = positions[indices[t * 3 + 2] as usize];
            let mut b = Aabb::empty();
            b.include_point(p0);
            b.include_point(p1);
            b.include_point(p2);
            tri_aabbs.push(b);
            centroids.push(Vec3::new(
                (p0[0] + p1[0] + p2[0]) / 3.0,
                (p0[1] + p1[1] + p2[1]) / 3.0,
                (p0[2] + p1[2] + p2[2]) / 3.0,
            ));
        }

        let mut nodes = Vec::with_capacity(tri_count / 2 + 16);
        build_recursive(
            &mut nodes,
            &mut tri_order,
            &tri_aabbs,
            &centroids,
            0,
            tri_count,
            0,
        );
        Self { nodes, tri_order }
    }

    pub fn intersect_local(
        &self,
        ray: Ray,
        positions: &[[f32; 3]],
        indices: &[u32],
        max_t: f32,
    ) -> Option<(f32, u32, Vec3)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv_dir = Vec3::new(
            if ray.dir.x.abs() > 1e-12 { 1.0 / ray.dir.x } else { f32::INFINITY },
            if ray.dir.y.abs() > 1e-12 { 1.0 / ray.dir.y } else { f32::INFINITY },
            if ray.dir.z.abs() > 1e-12 { 1.0 / ray.dir.z } else { f32::INFINITY },
        );

        let mut best_t = max_t;
        let mut best_hit: Option<(u32, Vec3)> = None;
        let mut stack = [0u32; 64];
        let mut sp = 1usize;

        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if !ray_aabb_hit(ray.origin, inv_dir, &node.bounds, best_t) {
                continue;
            }
            if node.tri_count > 0 {
                let start = node.tri_start as usize;
                let end = start + node.tri_count as usize;
                for &t in &self.tri_order[start..end] {
                    let ti = t as usize * 3;
                    let v0 = Vec3::from_array(positions[indices[ti] as usize]);
                    let v1 = Vec3::from_array(positions[indices[ti + 1] as usize]);
                    let v2 = Vec3::from_array(positions[indices[ti + 2] as usize]);
                    if let Some((hit_t, n)) = moller_trumbore(ray, v0, v1, v2) {
                        if hit_t > 1e-5 && hit_t < best_t {
                            best_t = hit_t;
                            best_hit = Some((t, n));
                        }
                    }
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = node.left;
                stack[sp + 1] = node.right;
                sp += 2;
            }
        }
        best_hit.map(|(tri, n)| (best_t, tri, n))
    }
}

fn build_recursive(
    nodes: &mut Vec<BvhNode>,
    tri_order: &mut [u32],
    tri_aabbs: &[Aabb],
    centroids: &[Vec3],
    start: usize,
    end: usize,
    depth: usize,
) -> u32 {
    let mut bounds = Aabb::empty();
    let mut c_bounds = Aabb::empty();
    for &t in &tri_order[start..end] {
        bounds = bounds.union(&tri_aabbs[t as usize]);
        c_bounds.include_point(centroids[t as usize].to_array());
    }
    let count = end - start;
    let node_idx = nodes.len() as u32;
    nodes.push(BvhNode {
        bounds,
        left: 0,
        right: 0,
        tri_start: start as u32,
        tri_count: count as u32,
    });
    if count <= 8 || depth >= 28 {
        return node_idx;
    }
    let extent = c_bounds.size();
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };
    let split_pos = c_bounds.center()[axis];
    let mut mid = start;
    for i in start..end {
        if centroids[tri_order[i] as usize][axis] < split_pos {
            tri_order.swap(i, mid);
            mid += 1;
        }
    }
    if mid == start || mid == end {
        mid = start + count / 2;
    }
    let left = build_recursive(nodes, tri_order, tri_aabbs, centroids, start, mid, depth + 1);
    let right = build_recursive(nodes, tri_order, tri_aabbs, centroids, mid, end, depth + 1);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    nodes[node_idx as usize].tri_count = 0;
    node_idx
}

fn ray_aabb_hit(origin: Vec3, inv_dir: Vec3, aabb: &Aabb, max_t: f32) -> bool {
    let t1 = (aabb.min[0] - origin.x) * inv_dir.x;
    let t2 = (aabb.max[0] - origin.x) * inv_dir.x;
    let mut tmin = t1.min(t2);
    let mut tmax = t1.max(t2);

    let t3 = (aabb.min[1] - origin.y) * inv_dir.y;
    let t4 = (aabb.max[1] - origin.y) * inv_dir.y;
    tmin = tmin.max(t3.min(t4));
    tmax = tmax.min(t3.max(t4));

    let t5 = (aabb.min[2] - origin.z) * inv_dir.z;
    let t6 = (aabb.max[2] - origin.z) * inv_dir.z;
    tmin = tmin.max(t5.min(t6));
    tmax = tmax.min(t5.max(t6));

    tmax >= tmin.max(0.0) && tmin <= max_t
}

fn moller_trumbore(ray: Ray, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<(f32, Vec3)> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = ray.dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-10 {
        return None;
    }
    let f = 1.0 / a;
    let s = ray.origin - v0;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * ray.dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > 1e-5 {
        let mut n = e1.cross(e2).normalize_or_zero();
        if n.dot(ray.dir) > 0.0 {
            n = -n;
        }
        Some((t, n))
    } else {
        None
    }
}

#[derive(Debug, Default)]
pub struct ScenePicker {
    part_bvhs: Vec<PartBvh>,
}

impl ScenePicker {
    pub fn build(doc: &SceneDocument) -> Self {
        use rayon::prelude::*;
        let part_bvhs = doc
            .parts
            .par_iter()
            .map(|p| PartBvh::build(&p.positions, &p.indices))
            .collect();
        Self { part_bvhs }
    }

    pub fn pick(
        &self,
        doc: &SceneDocument,
        ray: Ray,
        clip_plane: Option<[f32; 4]>,
        enable_snap: bool,
    ) -> Option<PickHit> {
        let mut best_dist = f32::INFINITY;
        let mut best: Option<PickHit> = None;
        let snap_radius = (doc.bounds.diagonal() * 0.018).clamp(0.5, 15.0);

        for node in &doc.nodes {
            let Some(pidx) = node.part_index else {
                continue;
            };
            if !doc.is_node_effectively_visible(node.id) {
                continue;
            }
            let (Some(part), Some(bvh)) = (doc.parts.get(pidx), self.part_bvhs.get(pidx)) else {
                continue;
            };

            let world_m = node.world_transform;
            let inv_m = world_m.inverse();
            let local_origin = inv_m.transform_point3(ray.origin);
            let local_dir = inv_m.transform_vector3(ray.dir);
            let dir_scale = local_dir.length();
            if dir_scale < 1e-12 {
                continue;
            }
            let local_ray = Ray::new(local_origin, local_dir / dir_scale);

            if let Some((local_t, tri_idx, local_n)) =
                bvh.intersect_local(local_ray, &part.positions, &part.indices, f32::INFINITY)
            {
                let world_pt = world_m.transform_point3(local_ray.at(local_t));
                if let Some(cp) = clip_plane {
                    let signed =
                        cp[0] * world_pt.x + cp[1] * world_pt.y + cp[2] * world_pt.z + cp[3];
                    if signed > 1e-4 {
                        continue;
                    }
                }
                let world_dist = (world_pt - ray.origin).length();
                if world_dist < best_dist {
                    best_dist = world_dist;
                    let world_n = world_m.transform_vector3(local_n).normalize_or_zero();
                    let face_index = part.face_index_for_triangle(tri_idx);
                    let (snapped_point, snap_kind, edge_index) = if enable_snap {
                        compute_smart_snap(part, world_m, world_pt, snap_radius)
                    } else {
                        (world_pt, SnapKind::SurfacePoint, None)
                    };
                    best = Some(PickHit {
                        node_id: node.id,
                        feature_id: node.feature_id,
                        part_index: pidx,
                        face_index,
                        triangle_index: tri_idx,
                        distance: world_dist,
                        world_point: world_pt,
                        world_normal: world_n,
                        snapped_point,
                        snap_kind,
                        edge_index,
                    });
                }
            }
        }
        best
    }
}

fn compute_smart_snap(
    part: &crate::scene::PartMesh,
    world_m: Mat4,
    world_pt: Vec3,
    snap_radius: f32,
) -> (Vec3, SnapKind, Option<usize>) {
    let mut best_pt = world_pt;
    let mut best_kind = SnapKind::SurfacePoint;
    let mut best_score = snap_radius;
    let mut best_edge = None;

    for (eidx, edge) in part.edges.iter().enumerate() {
        if edge.points.is_empty() {
            continue;
        }
        if let EdgeKind::Circle { center, .. } = edge.kind {
            let wc = world_m.transform_point3(Vec3::new(
                center[0] as f32,
                center[1] as f32,
                center[2] as f32,
            ));
            if edge.points.iter().any(|p| {
                (world_m.transform_point3(Vec3::from_array(*p)) - world_pt).length()
                    < snap_radius * 0.85
            }) {
                return (wc, SnapKind::CircleCenter, Some(eidx));
            }
        }
        let first = world_m.transform_point3(Vec3::from_array(edge.points[0]));
        let last = world_m.transform_point3(Vec3::from_array(*edge.points.last().unwrap()));
        for ep in [first, last] {
            let d = (ep - world_pt).length();
            if d < best_score {
                best_score = d;
                best_pt = ep;
                best_kind = SnapKind::Vertex;
                best_edge = Some(eidx);
            }
        }
        if matches!(edge.kind, EdgeKind::Line) {
            let mid = (first + last) * 0.5;
            let d = (mid - world_pt).length();
            if d < best_score * 0.9 {
                best_score = d;
                best_pt = mid;
                best_kind = SnapKind::EdgeMidpoint;
                best_edge = Some(eidx);
            }
        }
    }
    (best_pt, best_kind, best_edge)
}
