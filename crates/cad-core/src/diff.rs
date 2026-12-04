use std::collections::HashMap;
use std::time::Instant;

use rstar::RTree;

use crate::model::*;

/// 两图叠图比对的对齐方式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffAlignMode {
    /// 按图纸原始 CAD 世界坐标 (WCS) 精确对齐
    #[default]
    WorldCoords,
    /// 按两张图纸可见包围盒中心点对齐（适合整图被平移过的改图）
    BoundsCenter,
    /// 按两张图纸可见包围盒左下角对齐（适合图幅缩放或扩展场景）
    BoundsBottomLeft,
}

impl DiffAlignMode {
    pub fn label_zh(self) -> &'static str {
        match self {
            DiffAlignMode::WorldCoords => "真实世界坐标 (WCS)",
            DiffAlignMode::BoundsCenter => "包围盒中心对齐",
            DiffAlignMode::BoundsBottomLeft => "包围盒左下角对齐",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DiffOptions {
    pub align: DiffAlignMode,
    /// 几何重合判定容差（图纸单位，默认 0.05）
    pub tolerance: f64,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            align: DiffAlignMode::WorldCoords,
            tolerance: 0.05,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DiffStats {
    pub unchanged_segments: usize,
    pub added_segments: usize,
    pub removed_segments: usize,
    pub unchanged_texts: usize,
    pub added_texts: usize,
    pub removed_texts: usize,
    pub elapsed_ms: f64,
}

impl DiffStats {
    pub fn total_changes(&self) -> usize {
        self.added_segments + self.removed_segments + self.added_texts + self.removed_texts
    }
}

/// 逻辑图层常量：0 = 未变更（柔和灰），1 = 新增（亮绿），2 = 删除（亮红）
pub const DIFF_LAYER_UNCHANGED: u16 = 0;
pub const DIFF_LAYER_ADDED: u16 = 1;
pub const DIFF_LAYER_REMOVED: u16 = 2;

const COL_UNCHANGED: [u8; 4] = [135, 142, 155, 165];
const COL_ADDED: [u8; 4] = [48, 224, 120, 255];
const COL_REMOVED: [u8; 4] = [255, 78, 86, 255];

struct NormSeg {
    p0: [f64; 2],
    p1: [f64; 2],
    pattern: LinePattern,
    width_world: f32,
}

fn normalize_endpoints(a: [f64; 2], b: [f64; 2]) -> ([f64; 2], [f64; 2]) {
    if a[0] < b[0] || ((a[0] - b[0]).abs() < 1e-9 && a[1] <= b[1]) {
        (a, b)
    } else {
        (b, a)
    }
}

#[inline]
fn dist_sq(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

/// 比对两张图纸的指定空间，输出一张可直接加载进画布的 3 图层只读差异 `DrawingAsset` + 统计数据。
#[allow(clippy::too_many_arguments)]
pub fn compute_diff_asset(
    base: &DrawingAsset,
    base_space_idx: usize,
    base_vis: &[bool],
    target: &DrawingAsset,
    target_space_idx: usize,
    target_vis: &[bool],
    opts: &DiffOptions,
) -> (DrawingAsset, DiffStats) {
    let start = Instant::now();
    let sp_base = &base.spaces[base_space_idx.min(base.spaces.len().saturating_sub(1))];
    let sp_target = &target.spaces[target_space_idx.min(target.spaces.len().saturating_sub(1))];

    let tol = opts.tolerance.max(1e-5);
    let tol_sq = tol * tol;

    // 计算对齐偏移：target_aligned = target_world + offset
    let offset = match opts.align {
        DiffAlignMode::WorldCoords => [0.0, 0.0],
        DiffAlignMode::BoundsCenter => {
            let bc = [
                sp_base.origin[0] + 0.5 * (sp_base.bounds_min[0] + sp_base.bounds_max[0]) as f64,
                sp_base.origin[1] + 0.5 * (sp_base.bounds_min[1] + sp_base.bounds_max[1]) as f64,
            ];
            let tc = [
                sp_target.origin[0] + 0.5 * (sp_target.bounds_min[0] + sp_target.bounds_max[0]) as f64,
                sp_target.origin[1] + 0.5 * (sp_target.bounds_min[1] + sp_target.bounds_max[1]) as f64,
            ];
            [bc[0] - tc[0], bc[1] - tc[1]]
        }
        DiffAlignMode::BoundsBottomLeft => {
            let bl = [
                sp_base.origin[0] + sp_base.bounds_min[0] as f64,
                sp_base.origin[1] + sp_base.bounds_min[1] as f64,
            ];
            let tl = [
                sp_target.origin[0] + sp_target.bounds_min[0] as f64,
                sp_target.origin[1] + sp_target.bounds_min[1] as f64,
            ];
            [bl[0] - tl[0], bl[1] - tl[1]]
        }
    };

    // 1. 提取基准图可见线段并建空间桶索引（以中点量化键分桶）
    let cell = (tol * 2.0).max(1e-3);
    let inv_cell = 1.0 / cell;

    let mut base_segs: Vec<NormSeg> = Vec::with_capacity(sp_base.segments.len());
    let mut base_buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();

    for seg in &sp_base.segments {
        if !base_vis.get(seg.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let w0 = sp_base.local_to_world(seg.p0);
        let w1 = sp_base.local_to_world(seg.p1);
        let (p0, p1) = normalize_endpoints(w0, w1);
        let idx = base_segs.len();
        let mx = 0.5 * (p0[0] + p1[0]);
        let my = 0.5 * (p0[1] + p1[1]);
        let key = ((mx * inv_cell).floor() as i64, (my * inv_cell).floor() as i64);
        base_buckets.entry(key).or_default().push(idx);
        base_segs.push(NormSeg {
            p0,
            p1,
            pattern: seg.pattern,
            width_world: seg.width_world,
        });
    }

    let mut base_matched = vec![false; base_segs.len()];
    let mut out_raw_segs: Vec<(NormSeg, u16)> = Vec::with_capacity(base_segs.len() + sp_target.segments.len());
    let mut stats = DiffStats::default();

    // 2. 扫描对比图可见线段，与基准图做 3×3 邻域精确容差匹配
    for seg in &sp_target.segments {
        if !target_vis.get(seg.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let mut w0 = sp_target.local_to_world(seg.p0);
        let mut w1 = sp_target.local_to_world(seg.p1);
        w0[0] += offset[0];
        w0[1] += offset[1];
        w1[0] += offset[0];
        w1[1] += offset[1];
        let (p0, p1) = normalize_endpoints(w0, w1);
        let mx = 0.5 * (p0[0] + p1[0]);
        let my = 0.5 * (p0[1] + p1[1]);
        let gx = (mx * inv_cell).floor() as i64;
        let gy = (my * inv_cell).floor() as i64;

        let mut found: Option<usize> = None;
        'outer: for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(cands) = base_buckets.get(&(gx + dx, gy + dy)) {
                    for &bi in cands {
                        if base_matched[bi] {
                            continue;
                        }
                        let bs = &base_segs[bi];
                        if dist_sq(p0, bs.p0) <= tol_sq && dist_sq(p1, bs.p1) <= tol_sq {
                            found = Some(bi);
                            break 'outer;
                        }
                    }
                }
            }
        }

        let norm = NormSeg {
            p0,
            p1,
            pattern: seg.pattern,
            width_world: seg.width_world,
        };
        if let Some(bi) = found {
            base_matched[bi] = true;
            stats.unchanged_segments += 1;
            out_raw_segs.push((norm, DIFF_LAYER_UNCHANGED));
        } else {
            stats.added_segments += 1;
            out_raw_segs.push((norm, DIFF_LAYER_ADDED));
        }
    }

    // 3. 基准图中未被匹配的线段 = 删除 (-)
    for (bi, bs) in base_segs.into_iter().enumerate() {
        if !base_matched[bi] {
            stats.removed_segments += 1;
            out_raw_segs.push((bs, DIFF_LAYER_REMOVED));
        }
    }

    // 4. 文字差异比对
    let base_texts: Vec<(&CadTextItem, [f64; 2])> = sp_base
        .texts
        .iter()
        .filter(|t| !t.rendered_as_strokes && base_vis.get(t.layer_idx as usize).copied().unwrap_or(true))
        .map(|t| (t, sp_base.local_to_world(t.position)))
        .collect();
    let mut base_text_matched = vec![false; base_texts.len()];
    let text_tol_sq = (tol * 6.0).max(0.5).powi(2);

    let mut out_raw_texts: Vec<(CadTextItem, [f64; 2], [f64; 2], [f64; 2], u16)> = Vec::new();
    for t in &sp_target.texts {
        if t.rendered_as_strokes || !target_vis.get(t.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let mut wp = sp_target.local_to_world(t.position);
        wp[0] += offset[0];
        wp[1] += offset[1];
        let mut bmin = sp_target.local_to_world(t.bounds_min);
        let mut bmax = sp_target.local_to_world(t.bounds_max);
        bmin[0] += offset[0];
        bmin[1] += offset[1];
        bmax[0] += offset[0];
        bmax[1] += offset[1];

        let mut matched_idx = None;
        for (bi, (bt, bwp)) in base_texts.iter().enumerate() {
            if !base_text_matched[bi] && bt.text == t.text && dist_sq(wp, *bwp) <= text_tol_sq {
                matched_idx = Some(bi);
                break;
            }
        }
        if let Some(bi) = matched_idx {
            base_text_matched[bi] = true;
            stats.unchanged_texts += 1;
            out_raw_texts.push((t.clone(), wp, bmin, bmax, DIFF_LAYER_UNCHANGED));
        } else {
            stats.added_texts += 1;
            out_raw_texts.push((t.clone(), wp, bmin, bmax, DIFF_LAYER_ADDED));
        }
    }
    for (bi, (bt, bwp)) in base_texts.into_iter().enumerate() {
        if !base_text_matched[bi] {
            stats.removed_texts += 1;
            let bmin = sp_base.local_to_world(bt.bounds_min);
            let bmax = sp_base.local_to_world(bt.bounds_max);
            out_raw_texts.push((bt.clone(), bwp, bmin, bmax, DIFF_LAYER_REMOVED));
        }
    }

    // 5. 计算公共包围盒并归零构造只读 CadSpace
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (s, _) in &out_raw_segs {
        for p in [s.p0, s.p1] {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    for (_, _, bmin, bmax, _) in &out_raw_texts {
        min_x = min_x.min(bmin[0]).min(bmax[0]);
        min_y = min_y.min(bmin[1]).min(bmax[1]);
        max_x = max_x.max(bmin[0]).max(bmax[0]);
        max_y = max_y.max(bmin[1]).max(bmax[1]);
    }

    let (origin, bounds_min, bounds_max) = if min_x.is_finite() {
        let ox = 0.5 * (min_x + max_x);
        let oy = 0.5 * (min_y + max_y);
        (
            [ox, oy],
            [(min_x - ox) as f32, (min_y - oy) as f32],
            [(max_x - ox) as f32, (max_y - oy) as f32],
        )
    } else {
        ([0.0, 0.0], [-50.0, -50.0], [50.0, 50.0])
    };

    let diff_color = |layer: u16| match layer {
        DIFF_LAYER_ADDED => COL_ADDED,
        DIFF_LAYER_REMOVED => COL_REMOVED,
        _ => COL_UNCHANGED,
    };

    // 按渲染先后顺序排列：先画未变更灰底，再画删除红，最上层画新增绿，差异一目了然
    out_raw_segs.sort_by_key(|(_, l)| *l);

    let mut segments = Vec::with_capacity(out_raw_segs.len());
    let mut entities = Vec::with_capacity(out_raw_segs.len() + out_raw_texts.len());
    let mut snaps = Vec::with_capacity(out_raw_segs.len() * 2);

    for (s, layer_idx) in out_raw_segs {
        let p0 = [(s.p0[0] - origin[0]) as f32, (s.p0[1] - origin[1]) as f32];
        let p1 = [(s.p1[0] - origin[0]) as f32, (s.p1[1] - origin[1]) as f32];
        let color = diff_color(layer_idx);
        let entity_idx = entities.len() as u32;
        let seg_idx = segments.len() as u32;
        let len = dist_sq(s.p0, s.p1).sqrt();

        segments.push(RenderSegment {
            p0,
            p1,
            color,
            layer_idx,
            pattern: s.pattern,
            is_aci7: false,
            entity_idx,
            width_world: s.width_world,
        });
        snaps.push(SpatialSnap { pos: p0, kind: SnapKind::Endpoint, layer_idx });
        snaps.push(SpatialSnap { pos: p1, kind: SnapKind::Endpoint, layer_idx });
        entities.push(EntityMeta {
            kind: EntityKind::Line,
            layer_idx,
            color,
            is_aci7: false,
            linetype: "Continuous".to_string(),
            block_name: None,
            length: Some(len),
            area: None,
            radius: None,
            text_preview: None,
            bounds_min: [p0[0].min(p1[0]), p0[1].min(p1[1])],
            bounds_max: [p0[0].max(p1[0]), p0[1].max(p1[1])],
            seg_start: seg_idx,
            seg_count: 1,
        });
    }

    let mut texts = Vec::with_capacity(out_raw_texts.len());
    for (mut t, wp, bmin, bmax, layer_idx) in out_raw_texts {
        let entity_idx = entities.len() as u32;
        let color = diff_color(layer_idx);
        let lpos = [(wp[0] - origin[0]) as f32, (wp[1] - origin[1]) as f32];
        let lbmin = [(bmin[0] - origin[0]) as f32, (bmin[1] - origin[1]) as f32];
        let lbmax = [(bmax[0] - origin[0]) as f32, (bmax[1] - origin[1]) as f32];
        t.position = lpos;
        t.bounds_min = lbmin;
        t.bounds_max = lbmax;
        t.color = color;
        t.is_aci7 = false;
        t.layer_idx = layer_idx;
        t.entity_idx = entity_idx;
        entities.push(EntityMeta {
            kind: EntityKind::Text,
            layer_idx,
            color,
            is_aci7: false,
            linetype: "Continuous".to_string(),
            block_name: None,
            length: None,
            area: None,
            radius: None,
            text_preview: Some(t.text.clone()),
            bounds_min: lbmin,
            bounds_max: lbmax,
            seg_start: 0,
            seg_count: 0,
        });
        texts.push(t);
    }

    let segment_chunks = build_segment_chunks(&mut segments, bounds_min, bounds_max);

    let mut spatial_items = Vec::with_capacity(segments.len() + texts.len());
    for (i, s) in segments.iter().enumerate() {
        spatial_items.push(SpatialItem {
            kind: SpatialItemKind::Segment,
            index: i as u32,
            entity_idx: s.entity_idx,
            layer_idx: s.layer_idx,
            min: [s.p0[0].min(s.p1[0]), s.p0[1].min(s.p1[1])],
            max: [s.p0[0].max(s.p1[0]), s.p0[1].max(s.p1[1])],
        });
    }
    for (i, t) in texts.iter().enumerate() {
        spatial_items.push(SpatialItem {
            kind: SpatialItemKind::Text,
            index: i as u32,
            entity_idx: t.entity_idx,
            layer_idx: t.layer_idx,
            min: t.bounds_min,
            max: t.bounds_max,
        });
    }

    let space = CadSpace {
        name: "Diff 比对".to_string(),
        is_model: true,
        origin,
        bounds_min,
        bounds_max,
        paper_size: None,
        segments,
        segment_chunks,
        fill_vertices: Vec::new(),
        texts,
        entities,
        viewports: Vec::new(),
        rtree: RTree::bulk_load(spatial_items),
        snap_tree: RTree::bulk_load(snaps),
    };

    let layers = vec![
        LayerInfo {
            name: format!("未变更 ({})", stats.unchanged_segments + stats.unchanged_texts),
            default_color: COL_UNCHANGED,
            is_aci7: false,
            default_visible: true,
            frozen: false,
            linetype: "Continuous".to_string(),
            entity_count: stats.unchanged_segments + stats.unchanged_texts,
        },
        LayerInfo {
            name: format!("新增 + ({})", stats.added_segments + stats.added_texts),
            default_color: COL_ADDED,
            is_aci7: false,
            default_visible: true,
            frozen: false,
            linetype: "Continuous".to_string(),
            entity_count: stats.added_segments + stats.added_texts,
        },
        LayerInfo {
            name: format!("删除 - ({})", stats.removed_segments + stats.removed_texts),
            default_color: COL_REMOVED,
            is_aci7: false,
            default_visible: true,
            frozen: false,
            linetype: "Continuous".to_string(),
            entity_count: stats.removed_segments + stats.removed_texts,
        },
    ];

    stats.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let asset = DrawingAsset {
        name: format!("⚖ 比对: {} → {}", base.name, target.name),
        path: None,
        version: format!("DIFF ({})", opts.align.label_zh()),
        units: target.units,
        layers,
        spaces: vec![space],
        load_ms: stats.elapsed_ms,
        diagnostics_count: 0,
        is_diff: true,
    };

    (asset, stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_simple_doc(name: &str, segs: &[([f32; 2], [f32; 2])]) -> DrawingAsset {
        let mut rsegs = Vec::new();
        for (i, &(p0, p1)) in segs.iter().enumerate() {
            rsegs.push(RenderSegment {
                p0,
                p1,
                color: [255, 255, 255, 255],
                layer_idx: 0,
                pattern: LinePattern::Solid,
                is_aci7: true,
                entity_idx: i as u32,
                width_world: 0.0,
            });
        }
        let chunks = build_segment_chunks(&mut rsegs, [-100.0, -100.0], [100.0, 100.0]);
        DrawingAsset {
            name: name.to_string(),
            path: None,
            version: "TEST".to_string(),
            units: DrawingUnits::Millimeters,
            layers: vec![LayerInfo {
                name: "0".to_string(),
                default_color: [255, 255, 255, 255],
                is_aci7: true,
                default_visible: true,
                frozen: false,
                linetype: "Continuous".to_string(),
                entity_count: rsegs.len(),
            }],
            spaces: vec![CadSpace {
                name: "Model".to_string(),
                is_model: true,
                origin: [0.0, 0.0],
                bounds_min: [-100.0, -100.0],
                bounds_max: [100.0, 100.0],
                paper_size: None,
                segments: rsegs,
                segment_chunks: chunks,
                fill_vertices: Vec::new(),
                texts: Vec::new(),
                entities: Vec::new(),
                viewports: Vec::new(),
                rtree: RTree::new(),
                snap_tree: RTree::new(),
            }],
            load_ms: 0.0,
            diagnostics_count: 0,
            is_diff: false,
        }
    }

    #[test]
    fn test_diff_detects_unchanged_added_removed() {
        let old = make_simple_doc("v1.dwg", &[([0.0, 0.0], [10.0, 0.0]), ([0.0, 0.0], [0.0, 10.0])]);
        // 反转端点顺序的同一条线应判定为未变更；删掉竖线，新增斜线
        let new = make_simple_doc("v2.dwg", &[([10.0, 0.0], [0.0, 0.0]), ([10.0, 0.0], [10.0, 10.0])]);
        let (diff_asset, stats) = compute_diff_asset(
            &old,
            0,
            &[true],
            &new,
            0,
            &[true],
            &DiffOptions::default(),
        );
        assert_eq!(stats.unchanged_segments, 1);
        assert_eq!(stats.added_segments, 1);
        assert_eq!(stats.removed_segments, 1);
        assert!(diff_asset.is_diff);
        assert_eq!(diff_asset.layers.len(), 3);
    }

    #[test]
    fn test_spatial_chunking_100k_segments() {
        let mut segs = Vec::with_capacity(100_000);
        for i in 0..100_000u32 {
            let x = (i % 500) as f32 * 2.0;
            let y = (i / 500) as f32 * 2.0;
            segs.push(RenderSegment {
                p0: [x, y],
                p1: [x + 1.5, y + 1.0],
                color: [255, 255, 255, 255],
                layer_idx: 0,
                pattern: LinePattern::Solid,
                is_aci7: true,
                entity_idx: i,
                width_world: 0.0,
            });
        }
        let t0 = Instant::now();
        let chunks = build_segment_chunks(&mut segs, [0.0, 0.0], [1002.0, 402.0]);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(chunks.len() > 16, "10万线段应自动划分为多个空间分块");
        let total: u32 = chunks.iter().map(|c| c.count).sum();
        assert_eq!(total, 100_000);
        assert!(ms < 500.0, "分块排序应在毫秒级完成, 实际: {ms:.2}ms");
    }
}
