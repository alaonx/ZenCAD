use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::path::{Path, PathBuf};
use std::time::Instant;

use acadrust::entities::{
    AttachmentPoint, BoundaryEdge, Dimension, Hatch, Insert, LwPolyline, MText,
    Polyline2D, Spline, Text, TextHorizontalAlignment, TextVerticalAlignment, Viewport,
};
use acadrust::objects::ObjectType;
use acadrust::types::{Color, Handle, Matrix3, Vector2, Vector3};
use acadrust::{CadDocument, DwgReader, DxfReader, DxfReaderConfiguration, EntityType};
use rstar::RTree;
use thiserror::Error;

use crate::model::*;
use crate::mtext::clean_cad_text;
use crate::shx::ShxFontRegistry;

#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    /// 额外的自定义 SHX 字体目录（用户可在设置里指定存放 hztxt.shx / gbcbig.shx / romans.shx 的文件夹）
    pub shx_dirs: Vec<PathBuf>,
    /// 当图纸样式声明了 SHX 字体且磁盘上未找到对应文件时，是否优先用内置 Simplex 单线工程字体绘制 ASCII/数字
    pub prefer_builtin_shx: bool,
}

#[derive(Debug, Error)]
pub enum LoadError {
    #[error("不支持的文件格式: {0}")]
    UnsupportedFormat(String),
    #[error("读取 CAD 文件失败: {0}")]
    ParseFailed(String),
}

/// 2D 仿射变换矩阵 (f64)：
/// x' = a*x + b*y + tx
/// y' = c*x + d*y + ty
#[derive(Debug, Clone, Copy)]
struct Mat2D {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

impl Mat2D {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn from_insert(tx: f64, ty: f64, sx: f64, sy: f64, rot: f64, base_x: f64, base_y: f64) -> Self {
        let cos = rot.cos();
        let sin = rot.sin();
        // 先减去块基点 -> 缩放 -> 旋转 -> 平移
        let a = cos * sx;
        let b = -sin * sy;
        let c = sin * sx;
        let d = cos * sy;
        let ntx = tx - (a * base_x + b * base_y);
        let nty = ty - (c * base_x + d * base_y);
        Self {
            a,
            b,
            c,
            d,
            tx: ntx,
            ty: nty,
        }
    }

    fn mul(&self, rhs: &Self) -> Self {
        Self {
            a: self.a * rhs.a + self.b * rhs.c,
            b: self.a * rhs.b + self.b * rhs.d,
            c: self.c * rhs.a + self.d * rhs.c,
            d: self.c * rhs.b + self.d * rhs.d,
            tx: self.a * rhs.tx + self.b * rhs.ty + self.tx,
            ty: self.c * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    #[inline]
    fn apply(&self, p: [f64; 2]) -> [f64; 2] {
        [
            self.a * p[0] + self.b * p[1] + self.tx,
            self.c * p[0] + self.d * p[1] + self.ty,
        ]
    }

    #[inline]
    fn scale_approx(&self) -> f64 {
        let sx = (self.a * self.a + self.c * self.c).sqrt();
        let sy = (self.b * self.b + self.d * self.d).sqrt();
        0.5 * (sx + sy)
    }

    #[inline]
    fn rotation_offset(&self) -> f64 {
        self.c.atan2(self.a)
    }

    #[inline]
    fn det_abs(&self) -> f64 {
        (self.a * self.d - self.b * self.c).abs()
    }
}

#[derive(Debug, Clone)]
struct InheritCtx {
    layer_idx: u16,
    color: [u8; 4],
    is_aci7: bool,
    linetype: String,
    top_block_name: Option<String>,
    depth: u8,
}

/// 归零前的临时 f64 图元缓冲（收集完立即归一化到 f32 并丢弃）
struct RawSegment {
    p0: [f64; 2],
    p1: [f64; 2],
    color: [u8; 4],
    layer_idx: u16,
    pattern: LinePattern,
    is_aci7: bool,
    entity_idx: u32,
    width_world: f32,
}

struct RawFillTri {
    pts: [[f64; 2]; 3],
    color: [u8; 4],
    layer_idx: u16,
    is_aci7: bool,
    entity_idx: u32,
}

struct RawText {
    text: String,
    position: [f64; 2],
    height: f64,
    rotation: f64,
    width_factor: f64,
    align_h: TextAlignH,
    align_v: TextAlignV,
    color: [u8; 4],
    is_aci7: bool,
    layer_idx: u16,
    entity_idx: u32,
    bounds_min: [f64; 2],
    bounds_max: [f64; 2],
    rendered_as_strokes: bool,
}

struct RawSnap {
    pos: [f64; 2],
    kind: SnapKind,
    layer_idx: u16,
}

struct RawEntityMeta {
    kind: EntityKind,
    layer_idx: u16,
    color: [u8; 4],
    is_aci7: bool,
    linetype: String,
    block_name: Option<String>,
    length: Option<f64>,
    area: Option<f64>,
    radius: Option<f64>,
    text_preview: Option<String>,
    bounds_min: [f64; 2],
    bounds_max: [f64; 2],
    seg_start: u32,
    seg_count: u32,
}

struct RawViewport {
    id: i16,
    center: [f64; 2],
    width: f64,
    height: f64,
    model_center: [f64; 2],
    view_height: f64,
    twist_angle: f64,
    frozen_layers: Vec<u16>,
}

struct SpaceBuilder {
    segments: Vec<RawSegment>,
    fills: Vec<RawFillTri>,
    texts: Vec<RawText>,
    snaps: Vec<RawSnap>,
    entities: Vec<RawEntityMeta>,
    viewports: Vec<RawViewport>,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl SpaceBuilder {
    fn new() -> Self {
        Self {
            segments: Vec::new(),
            fills: Vec::new(),
            texts: Vec::new(),
            snaps: Vec::new(),
            entities: Vec::new(),
            viewports: Vec::new(),
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
        }
    }

    #[inline]
    fn include_point(&mut self, p: [f64; 2]) {
        if p[0].is_finite() && p[1].is_finite() {
            if p[0] < self.min_x {
                self.min_x = p[0];
            }
            if p[1] < self.min_y {
                self.min_y = p[1];
            }
            if p[0] > self.max_x {
                self.max_x = p[0];
            }
            if p[1] > self.max_y {
                self.max_y = p[1];
            }
        }
    }

    fn finish(self, name: String, is_model: bool, paper_size: Option<[f32; 2]>) -> CadSpace {
        let (origin, bounds_min, bounds_max) = if self.min_x.is_finite() && self.max_x.is_finite() {
            let ox = 0.5 * (self.min_x + self.max_x);
            let oy = 0.5 * (self.min_y + self.max_y);
            (
                [ox, oy],
                [(self.min_x - ox) as f32, (self.min_y - oy) as f32],
                [(self.max_x - ox) as f32, (self.max_y - oy) as f32],
            )
        } else if let Some([pw, ph]) = paper_size {
            let ox = (pw as f64) * 0.5;
            let oy = (ph as f64) * 0.5;
            ([ox, oy], [-pw * 0.5, -ph * 0.5], [pw * 0.5, ph * 0.5])
        } else {
            ([0.0, 0.0], [-50.0, -50.0], [50.0, 50.0])
        };

        let mut segments: Vec<RenderSegment> = self
            .segments
            .into_iter()
            .map(|s| {
                let p0 = [(s.p0[0] - origin[0]) as f32, (s.p0[1] - origin[1]) as f32];
                let p1 = [(s.p1[0] - origin[0]) as f32, (s.p1[1] - origin[1]) as f32];
                RenderSegment {
                    p0,
                    p1,
                    color: s.color,
                    layer_idx: s.layer_idx,
                    pattern: s.pattern,
                    is_aci7: s.is_aci7,
                    entity_idx: s.entity_idx,
                    width_world: s.width_world,
                }
            })
            .collect();

        // 超过阈值时按 8×8 空间网格重排分段，随后再建立 R-tree 保证下标精确对应
        let segment_chunks = build_segment_chunks(&mut segments, bounds_min, bounds_max);

        let mut spatial_items = Vec::with_capacity(segments.len() + self.texts.len() + self.entities.len() / 4);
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

        let mut fill_vertices = Vec::with_capacity(self.fills.len() * 3);
        for tri in self.fills {
            for p in tri.pts {
                fill_vertices.push(FillVertex {
                    pos: [(p[0] - origin[0]) as f32, (p[1] - origin[1]) as f32],
                    color: tri.color,
                    layer_idx: tri.layer_idx,
                    is_aci7: tri.is_aci7,
                    entity_idx: tri.entity_idx,
                });
            }
        }

        let texts: Vec<CadTextItem> = self
            .texts
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let pos = [(t.position[0] - origin[0]) as f32, (t.position[1] - origin[1]) as f32];
                let bmin = [(t.bounds_min[0] - origin[0]) as f32, (t.bounds_min[1] - origin[1]) as f32];
                let bmax = [(t.bounds_max[0] - origin[0]) as f32, (t.bounds_max[1] - origin[1]) as f32];
                spatial_items.push(SpatialItem {
                    kind: SpatialItemKind::Text,
                    index: i as u32,
                    entity_idx: t.entity_idx,
                    layer_idx: t.layer_idx,
                    min: bmin,
                    max: bmax,
                });
                CadTextItem {
                    text: t.text,
                    position: pos,
                    height: t.height as f32,
                    rotation: t.rotation as f32,
                    width_factor: t.width_factor as f32,
                    align_h: t.align_h,
                    align_v: t.align_v,
                    color: t.color,
                    is_aci7: t.is_aci7,
                    layer_idx: t.layer_idx,
                    entity_idx: t.entity_idx,
                    bounds_min: bmin,
                    bounds_max: bmax,
                    rendered_as_strokes: t.rendered_as_strokes,
                }
            })
            .collect();

        let entities: Vec<EntityMeta> = self
            .entities
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let bmin = if e.bounds_min[0].is_finite() {
                    [(e.bounds_min[0] - origin[0]) as f32, (e.bounds_min[1] - origin[1]) as f32]
                } else {
                    [0.0, 0.0]
                };
                let bmax = if e.bounds_max[0].is_finite() {
                    [(e.bounds_max[0] - origin[0]) as f32, (e.bounds_max[1] - origin[1]) as f32]
                } else {
                    [0.0, 0.0]
                };
                if e.seg_count == 0 && matches!(e.kind, EntityKind::Hatch | EntityKind::Solid) && e.bounds_min[0].is_finite() {
                    spatial_items.push(SpatialItem {
                        kind: SpatialItemKind::FillEntity,
                        index: i as u32,
                        entity_idx: i as u32,
                        layer_idx: e.layer_idx,
                        min: bmin,
                        max: bmax,
                    });
                }
                EntityMeta {
                    kind: e.kind,
                    layer_idx: e.layer_idx,
                    color: e.color,
                    is_aci7: e.is_aci7,
                    linetype: e.linetype,
                    block_name: e.block_name,
                    length: e.length,
                    area: e.area,
                    radius: e.radius,
                    text_preview: e.text_preview,
                    bounds_min: bmin,
                    bounds_max: bmax,
                    seg_start: e.seg_start,
                    seg_count: e.seg_count,
                }
            })
            .collect();

        let snap_items: Vec<SpatialSnap> = self
            .snaps
            .into_iter()
            .map(|s| SpatialSnap {
                pos: [(s.pos[0] - origin[0]) as f32, (s.pos[1] - origin[1]) as f32],
                kind: s.kind,
                layer_idx: s.layer_idx,
            })
            .collect();

        let viewports: Vec<PaperViewport> = self
            .viewports
            .into_iter()
            .map(|vp| PaperViewport {
                id: vp.id,
                center: [(vp.center[0] - origin[0]) as f32, (vp.center[1] - origin[1]) as f32],
                width: vp.width as f32,
                height: vp.height as f32,
                model_center: vp.model_center,
                view_height: vp.view_height,
                twist_angle: vp.twist_angle,
                frozen_layers: vp.frozen_layers,
            })
            .collect();

        let rtree = RTree::bulk_load(spatial_items);
        let snap_tree = RTree::bulk_load(snap_items);

        CadSpace {
            name,
            is_model,
            origin,
            bounds_min,
            bounds_max,
            paper_size,
            segments,
            segment_chunks,
            fill_vertices,
            texts,
            entities,
            viewports,
            rtree,
            snap_tree,
        }
    }
}

struct DocCompiler<'a> {
    doc: &'a CadDocument,
    layers: Vec<LayerInfo>,
    layer_name_to_idx: HashMap<String, u16>,
    layer_handle_to_idx: HashMap<Handle, u16>,
    text_style_fonts: HashMap<String, (String, String)>,
    shx: ShxFontRegistry,
}

impl<'a> DocCompiler<'a> {
    fn new(doc: &'a CadDocument, shx: ShxFontRegistry) -> Self {
        let mut layers = Vec::new();
        let mut layer_name_to_idx = HashMap::new();
        let mut layer_handle_to_idx = HashMap::new();
        let mut text_style_fonts = HashMap::new();

        for ts in doc.text_styles.iter() {
            text_style_fonts.insert(
                ts.name.to_ascii_lowercase(),
                (ts.font_file.clone(), ts.big_font_file.clone()),
            );
        }

        for layer in doc.layers.iter() {
            let (rgba, is_aci7) = color_to_rgba(layer.color);
            let idx = layers.len() as u16;
            let key = layer.name.to_ascii_lowercase();
            layer_name_to_idx.insert(key, idx);
            layer_handle_to_idx.insert(layer.handle, idx);
            layers.push(LayerInfo {
                name: layer.name.clone(),
                default_color: rgba,
                is_aci7,
                default_visible: !layer.flags.off && !layer.flags.frozen,
                frozen: layer.flags.frozen,
                linetype: layer.line_type.clone(),
                entity_count: 0,
            });
        }

        if !layer_name_to_idx.contains_key("0") {
            let idx = layers.len() as u16;
            layer_name_to_idx.insert("0".to_string(), idx);
            layers.push(LayerInfo {
                name: "0".to_string(),
                default_color: [255, 255, 255, 255],
                is_aci7: true,
                default_visible: true,
                frozen: false,
                linetype: "Continuous".to_string(),
                entity_count: 0,
            });
        }

        Self {
            doc,
            layers,
            layer_name_to_idx,
            layer_handle_to_idx,
            text_style_fonts,
            shx,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn try_emit_shx_strokes(
        &mut self,
        style_name: &str,
        text: &str,
        pos: [f64; 2],
        height: f64,
        rotation: f64,
        width_factor: f64,
        oblique_rad: f64,
        align_h: TextAlignH,
        align_v: TextAlignV,
        color: [u8; 4],
        layer_idx: u16,
        is_aci7: bool,
        entity_idx: u32,
        out: &mut SpaceBuilder,
    ) -> u32 {
        let (font_file, big_font_file) = self
            .text_style_fonts
            .get(&style_name.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| (String::new(), String::new()));

        let Some(segs) = self.shx.stroke_text(
            text,
            &font_file,
            &big_font_file,
            pos,
            height,
            rotation,
            width_factor,
            oblique_rad,
            align_h,
            align_v,
        ) else {
            return 0;
        };

        let start = out.segments.len();
        for [a, b] in segs {
            push_segment(out, a, b, color, layer_idx, LinePattern::Solid, is_aci7, entity_idx, 0.0);
        }
        (out.segments.len() - start) as u32
    }

    fn resolve_layer(&mut self, name: &str, ctx: &InheritCtx) -> u16 {
        if (name.is_empty() || name == "0") && ctx.depth > 0 {
            return ctx.layer_idx;
        }
        let key = name.to_ascii_lowercase();
        if let Some(&idx) = self.layer_name_to_idx.get(&key) {
            return idx;
        }
        let idx = self.layers.len() as u16;
        self.layer_name_to_idx.insert(key, idx);
        self.layers.push(LayerInfo {
            name: name.to_string(),
            default_color: [255, 255, 255, 255],
            is_aci7: true,
            default_visible: true,
            frozen: false,
            linetype: "Continuous".to_string(),
            entity_count: 0,
        });
        idx
    }

    fn resolve_color(&self, color: Color, layer_idx: u16, ctx: &InheritCtx) -> ([u8; 4], bool) {
        match color {
            Color::ByBlock => (ctx.color, ctx.is_aci7),
            Color::ByLayer | Color::None => {
                let l = &self.layers[layer_idx as usize];
                (l.default_color, l.is_aci7)
            }
            other => color_to_rgba(other),
        }
    }

    fn resolve_linetype(&self, entity_lt: &str, layer_idx: u16, ctx: &InheritCtx) -> String {
        if entity_lt.is_empty() || entity_lt.eq_ignore_ascii_case("ByLayer") {
            let lt = &self.layers[layer_idx as usize].linetype;
            if lt.is_empty() {
                "Continuous".to_string()
            } else {
                lt.clone()
            }
        } else if entity_lt.eq_ignore_ascii_case("ByBlock") {
            ctx.linetype.clone()
        } else {
            entity_lt.to_string()
        }
    }

    fn compile_block_entities(
        &mut self,
        block_name: &str,
        mat: &Mat2D,
        ctx: &InheritCtx,
        out: &mut SpaceBuilder,
        is_paper_space: bool,
    ) {
        if ctx.depth > 32 {
            return;
        }
        // 先克隆句柄列表，避免对 self.doc 借用冲突
        let handles: Vec<Handle> = match self.doc.block_records.get(block_name) {
            Some(br) => br.entity_handles.clone(),
            None => return,
        };
        for h in handles {
            if let Some(ent) = self.doc.get_entity(h) {
                self.compile_entity(ent, mat, ctx, out, is_paper_space);
            }
        }
    }

    fn compile_entity(
        &mut self,
        ent: &EntityType,
        mat: &Mat2D,
        ctx: &InheritCtx,
        out: &mut SpaceBuilder,
        is_paper_space: bool,
    ) {
        let common = ent.as_entity().common();
        if common.invisible {
            return;
        }

        let layer_idx = self.resolve_layer(&common.layer, ctx);
        let (color, is_aci7) = self.resolve_color(common.color, layer_idx, ctx);
        let linetype = self.resolve_linetype(&common.linetype, layer_idx, ctx);
        let pattern = LinePattern::from_linetype_name(&linetype);

        match ent {
            EntityType::Line(line) => {
                let p0 = mat.apply([line.start.x, line.start.y]);
                let p1 = mat.apply([line.end.x, line.end.y]);
                let len = dist2(p0, p1);
                let entity_idx = out.entities.len() as u32;
                let seg_start = out.segments.len() as u32;
                push_segment(out, p0, p1, color, layer_idx, pattern, is_aci7, entity_idx, 0.0);
                out.snaps.push(RawSnap { pos: p0, kind: SnapKind::Endpoint, layer_idx });
                out.snaps.push(RawSnap { pos: p1, kind: SnapKind::Endpoint, layer_idx });
                out.snaps.push(RawSnap {
                    pos: [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1])],
                    kind: SnapKind::Midpoint,
                    layer_idx,
                });
                self.layers[layer_idx as usize].entity_count += 1;
                out.entities.push(RawEntityMeta {
                    kind: EntityKind::Line,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    block_name: ctx.top_block_name.clone(),
                    length: Some(len),
                    area: None,
                    radius: None,
                    text_preview: None,
                    bounds_min: [p0[0].min(p1[0]), p0[1].min(p1[1])],
                    bounds_max: [p0[0].max(p1[0]), p0[1].max(p1[1])],
                    seg_start,
                    seg_count: 1,
                });
            }

            EntityType::Circle(circle) => {
                let r = circle.radius.abs();
                if r <= 1e-10 {
                    return;
                }
                let ocs = ocs_matrix(circle.normal);
                let c_wcs = ocs_to_wcs(&ocs, circle.center.x, circle.center.y, circle.center.z);
                let center = mat.apply([c_wcs.x, c_wcs.y]);
                let r_scaled = r * mat.scale_approx();
                let segs_n = adaptive_circle_segments(r_scaled);
                let entity_idx = out.entities.len() as u32;
                let seg_start = out.segments.len() as u32;

                let mut prev = {
                    let pt = ocs_to_wcs(&ocs, circle.center.x + r, circle.center.y, circle.center.z);
                    mat.apply([pt.x, pt.y])
                };
                let (mut bmin, mut bmax) = (prev, prev);
                for k in 1..=segs_n {
                    let ang = TAU * (k as f64) / (segs_n as f64);
                    let pt = ocs_to_wcs(
                        &ocs,
                        circle.center.x + r * ang.cos(),
                        circle.center.y + r * ang.sin(),
                        circle.center.z,
                    );
                    let cur = mat.apply([pt.x, pt.y]);
                    push_segment(out, prev, cur, color, layer_idx, pattern, is_aci7, entity_idx, 0.0);
                    expand_bounds(&mut bmin, &mut bmax, cur);
                    prev = cur;
                }

                // 捕捉点：圆心 + 4 象限点
                out.snaps.push(RawSnap { pos: center, kind: SnapKind::Center, layer_idx });
                for q in 0..4 {
                    let ang = (q as f64) * (PI * 0.5);
                    let pt = ocs_to_wcs(
                        &ocs,
                        circle.center.x + r * ang.cos(),
                        circle.center.y + r * ang.sin(),
                        circle.center.z,
                    );
                    out.snaps.push(RawSnap {
                        pos: mat.apply([pt.x, pt.y]),
                        kind: SnapKind::Quadrant,
                        layer_idx,
                    });
                }

                let seg_count = out.segments.len() as u32 - seg_start;
                self.layers[layer_idx as usize].entity_count += 1;
                out.entities.push(RawEntityMeta {
                    kind: EntityKind::Circle,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    block_name: ctx.top_block_name.clone(),
                    length: Some(TAU * r_scaled),
                    area: Some(PI * r_scaled * r_scaled),
                    radius: Some(r_scaled),
                    text_preview: None,
                    bounds_min: bmin,
                    bounds_max: bmax,
                    seg_start,
                    seg_count,
                });
            }

            EntityType::Arc(arc) => {
                let r = arc.radius.abs();
                if r <= 1e-10 {
                    return;
                }
                let ocs = ocs_matrix(arc.normal);
                let sweep = arc.sweep_angle();
                if sweep <= 1e-10 {
                    return;
                }
                let r_scaled = r * mat.scale_approx();
                let segs_n = ((adaptive_circle_segments(r_scaled) as f64 * (sweep / TAU)).ceil() as usize).clamp(6, 96);
                let entity_idx = out.entities.len() as u32;
                let seg_start = out.segments.len() as u32;

                let eval = |ang: f64| {
                    let pt = ocs_to_wcs(
                        &ocs,
                        arc.center.x + r * ang.cos(),
                        arc.center.y + r * ang.sin(),
                        arc.center.z,
                    );
                    mat.apply([pt.x, pt.y])
                };

                let p_start = eval(arc.start_angle);
                let p_mid = eval(arc.start_angle + sweep * 0.5);
                let p_end = eval(arc.start_angle + sweep);
                let c_wcs = ocs_to_wcs(&ocs, arc.center.x, arc.center.y, arc.center.z);
                let center = mat.apply([c_wcs.x, c_wcs.y]);

                let mut prev = p_start;
                let (mut bmin, mut bmax) = (prev, prev);
                for k in 1..=segs_n {
                    let ang = arc.start_angle + sweep * (k as f64) / (segs_n as f64);
                    let cur = eval(ang);
                    push_segment(out, prev, cur, color, layer_idx, pattern, is_aci7, entity_idx, 0.0);
                    expand_bounds(&mut bmin, &mut bmax, cur);
                    prev = cur;
                }

                out.snaps.push(RawSnap { pos: p_start, kind: SnapKind::Endpoint, layer_idx });
                out.snaps.push(RawSnap { pos: p_end, kind: SnapKind::Endpoint, layer_idx });
                out.snaps.push(RawSnap { pos: p_mid, kind: SnapKind::Midpoint, layer_idx });
                out.snaps.push(RawSnap { pos: center, kind: SnapKind::Center, layer_idx });

                let seg_count = out.segments.len() as u32 - seg_start;
                self.layers[layer_idx as usize].entity_count += 1;
                out.entities.push(RawEntityMeta {
                    kind: EntityKind::Arc,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    block_name: ctx.top_block_name.clone(),
                    length: Some(r_scaled * sweep),
                    area: None,
                    radius: Some(r_scaled),
                    text_preview: None,
                    bounds_min: bmin,
                    bounds_max: bmax,
                    seg_start,
                    seg_count,
                });
            }

            EntityType::Ellipse(ell) => {
                let maj = ell.major_axis;
                let a_len = maj.length();
                if a_len <= 1e-10 {
                    return;
                }
                // minor_axis = normalize(normal x major) * (a_len * ratio)
                let normal = if ell.normal.length() > 1e-10 {
                    ell.normal.normalize()
                } else {
                    Vector3::UNIT_Z
                };
                let minor_dir = normal.cross(&maj);
                let minor = if minor_dir.length() > 1e-10 {
                    minor_dir.normalize() * (a_len * ell.minor_axis_ratio)
                } else {
                    Vector3::new(-maj.y, maj.x, 0.0) * ell.minor_axis_ratio
                };

                let mut sweep = ell.end_parameter - ell.start_parameter;
                if sweep <= 1e-10 {
                    sweep += TAU;
                }
                let segs_n = ((72.0 * (sweep / TAU)).ceil() as usize).clamp(12, 96);
                let entity_idx = out.entities.len() as u32;
                let seg_start = out.segments.len() as u32;

                let eval = |t: f64| {
                    let x = ell.center.x + maj.x * t.cos() + minor.x * t.sin();
                    let y = ell.center.y + maj.y * t.cos() + minor.y * t.sin();
                    mat.apply([x, y])
                };

                let p_start = eval(ell.start_parameter);
                let mut prev = p_start;
                let (mut bmin, mut bmax) = (prev, prev);
                let mut total_len = 0.0;
                for k in 1..=segs_n {
                    let t = ell.start_parameter + sweep * (k as f64) / (segs_n as f64);
                    let cur = eval(t);
                    total_len += dist2(prev, cur);
                    push_segment(out, prev, cur, color, layer_idx, pattern, is_aci7, entity_idx, 0.0);
                    expand_bounds(&mut bmin, &mut bmax, cur);
                    prev = cur;
                }

                let center = mat.apply([ell.center.x, ell.center.y]);
                out.snaps.push(RawSnap { pos: center, kind: SnapKind::Center, layer_idx });
                if !ell.is_full() {
                    out.snaps.push(RawSnap { pos: p_start, kind: SnapKind::Endpoint, layer_idx });
                    out.snaps.push(RawSnap { pos: prev, kind: SnapKind::Endpoint, layer_idx });
                }

                let area = if ell.is_full() {
                    Some(PI * a_len * (a_len * ell.minor_axis_ratio) * mat.det_abs())
                } else {
                    None
                };

                let seg_count = out.segments.len() as u32 - seg_start;
                self.layers[layer_idx as usize].entity_count += 1;
                out.entities.push(RawEntityMeta {
                    kind: EntityKind::Ellipse,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    block_name: ctx.top_block_name.clone(),
                    length: Some(total_len),
                    area,
                    radius: None,
                    text_preview: None,
                    bounds_min: bmin,
                    bounds_max: bmax,
                    seg_start,
                    seg_count,
                });
            }

            EntityType::LwPolyline(pl) => {
                self.compile_lwpolyline(pl, mat, ctx, layer_idx, color, is_aci7, linetype, pattern, out);
            }

            EntityType::Polyline2D(pl) => {
                self.compile_polyline2d(pl, mat, ctx, layer_idx, color, is_aci7, linetype, pattern, out);
            }

            EntityType::Polyline(pl) => {
                let pts: Vec<[f64; 2]> = pl
                    .vertices
                    .iter()
                    .map(|v| mat.apply([v.location.x, v.location.y]))
                    .collect();
                self.emit_simple_polyline(
                    &pts,
                    pl.flags.is_closed(),
                    EntityKind::Polyline,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    pattern,
                    ctx,
                    out,
                );
            }

            EntityType::Polyline3D(pl) => {
                let pts: Vec<[f64; 2]> = pl
                    .vertices
                    .iter()
                    .map(|v| mat.apply([v.position.x, v.position.y]))
                    .collect();
                self.emit_simple_polyline(
                    &pts,
                    pl.flags.closed,
                    EntityKind::Polyline,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    pattern,
                    ctx,
                    out,
                );
            }

            EntityType::Spline(sp) => {
                let pts = sample_spline_2d(sp, mat);
                self.emit_simple_polyline(
                    &pts,
                    sp.flags.closed,
                    EntityKind::Spline,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    pattern,
                    ctx,
                    out,
                );
            }

            EntityType::Solid(solid) => {
                let ocs = ocs_matrix(solid.normal);
                let corners: Vec<[f64; 2]> = solid
                    .boundary_corners()
                    .into_iter()
                    .map(|c| {
                        let w = ocs_to_wcs(&ocs, c.x, c.y, c.z);
                        mat.apply([w.x, w.y])
                    })
                    .collect();
                if corners.len() >= 3 {
                    let entity_idx = out.entities.len() as u32;
                    let (mut bmin, mut bmax) = (corners[0], corners[0]);
                    for &p in &corners {
                        out.include_point(p);
                        expand_bounds(&mut bmin, &mut bmax, p);
                    }
                    out.fills.push(RawFillTri {
                        pts: [corners[0], corners[1], corners[2]],
                        color,
                        layer_idx,
                        is_aci7,
                        entity_idx,
                    });
                    if corners.len() >= 4 {
                        out.fills.push(RawFillTri {
                            pts: [corners[0], corners[2], corners[3]],
                            color,
                            layer_idx,
                            is_aci7,
                            entity_idx,
                        });
                    }
                    let area = polygon_area(&corners).abs();
                    self.layers[layer_idx as usize].entity_count += 1;
                    out.entities.push(RawEntityMeta {
                        kind: EntityKind::Solid,
                        layer_idx,
                        color,
                        is_aci7,
                        linetype,
                        block_name: ctx.top_block_name.clone(),
                        length: None,
                        area: Some(area),
                        radius: None,
                        text_preview: None,
                        bounds_min: bmin,
                        bounds_max: bmax,
                        seg_start: out.segments.len() as u32,
                        seg_count: 0,
                    });
                }
            }

            EntityType::Hatch(hatch) => {
                self.compile_hatch(hatch, mat, ctx, layer_idx, color, is_aci7, linetype, out);
            }

            EntityType::Text(t) => {
                self.compile_text(t, mat, ctx, layer_idx, color, is_aci7, linetype, out);
            }

            EntityType::MText(m) => {
                self.compile_mtext(m, mat, ctx, layer_idx, color, is_aci7, linetype, out);
            }

            EntityType::AttributeEntity(attr) => {
                if attr.flags.invisible {
                    return;
                }
                if let Some(ref embedded) = attr.embedded_mtext {
                    self.compile_mtext(embedded, mat, ctx, layer_idx, color, is_aci7, linetype, out);
                } else {
                    let cleaned = clean_cad_text(&attr.value);
                    if !cleaned.is_empty() {
                        let ocs = ocs_matrix(attr.normal);
                        let p = ocs_to_wcs(&ocs, attr.insertion_point.x, attr.insertion_point.y, attr.insertion_point.z);
                        let pos = mat.apply([p.x, p.y]);
                        let h = (attr.height * mat.scale_approx()).max(1e-3);
                        let rot = attr.rotation + mat.rotation_offset();
                        let wf = if attr.width_factor > 0.01 { attr.width_factor } else { 1.0 };
                        let (bmin, bmax) = estimate_text_bounds(&cleaned, pos, h, rot, wf, TextAlignH::Left, TextAlignV::Baseline);
                        let entity_idx = out.entities.len() as u32;
                        let seg_start = out.segments.len() as u32;
                        let shx_segs = self.try_emit_shx_strokes(
                            &attr.text_style,
                            &cleaned,
                            pos,
                            h,
                            rot,
                            wf,
                            attr.oblique_angle,
                            TextAlignH::Left,
                            TextAlignV::Baseline,
                            color,
                            layer_idx,
                            is_aci7,
                            entity_idx,
                            out,
                        );
                        out.include_point(bmin);
                        out.include_point(bmax);
                        out.texts.push(RawText {
                            text: cleaned.clone(),
                            position: pos,
                            height: h,
                            rotation: rot,
                            width_factor: wf,
                            align_h: TextAlignH::Left,
                            align_v: TextAlignV::Baseline,
                            color,
                            is_aci7,
                            layer_idx,
                            entity_idx,
                            bounds_min: bmin,
                            bounds_max: bmax,
                            rendered_as_strokes: shx_segs > 0,
                        });
                        self.layers[layer_idx as usize].entity_count += 1;
                        out.entities.push(RawEntityMeta {
                            kind: EntityKind::Attribute,
                            layer_idx,
                            color,
                            is_aci7,
                            linetype,
                            block_name: ctx.top_block_name.clone(),
                            length: None,
                            area: None,
                            radius: None,
                            text_preview: Some(cleaned),
                            bounds_min: bmin,
                            bounds_max: bmax,
                            seg_start,
                            seg_count: shx_segs,
                        });
                    }
                }
            }

            EntityType::Insert(ins) => {
                self.compile_insert(ins, mat, ctx, layer_idx, color, is_aci7, linetype, out, is_paper_space);
            }

            EntityType::Dimension(dim) => {
                self.compile_dimension(dim, mat, ctx, layer_idx, color, is_aci7, linetype, out, is_paper_space);
            }

            EntityType::Leader(leader) => {
                let pts: Vec<[f64; 2]> = leader
                    .vertices
                    .iter()
                    .map(|v| mat.apply([v.x, v.y]))
                    .collect();
                self.emit_simple_polyline(
                    &pts,
                    false,
                    EntityKind::Leader,
                    layer_idx,
                    color,
                    is_aci7,
                    linetype,
                    pattern,
                    ctx,
                    out,
                );
            }

            EntityType::MultiLeader(ml) => {
                for root in &ml.context.leader_roots {
                    for line in &root.lines {
                        let mut pts: Vec<[f64; 2]> = line
                            .points
                            .iter()
                            .map(|v| mat.apply([v.x, v.y]))
                            .collect();
                        pts.push(mat.apply([root.connection_point.x, root.connection_point.y]));
                        self.emit_simple_polyline(
                            &pts,
                            false,
                            EntityKind::Leader,
                            layer_idx,
                            color,
                            is_aci7,
                            linetype.clone(),
                            pattern,
                            ctx,
                            out,
                        );
                    }
                }
                if ml.context.has_text_contents && !ml.context.text_string.is_empty() {
                    let cleaned = clean_cad_text(&ml.context.text_string);
                    if !cleaned.is_empty() {
                        let pos = mat.apply([ml.context.text_location.x, ml.context.text_location.y]);
                        let h = (ml.context.text_height.max(1.0) * mat.scale_approx()).max(1e-3);
                        let rot = ml.context.text_rotation + mat.rotation_offset();
                        let (bmin, bmax) = estimate_text_bounds(&cleaned, pos, h, rot, 1.0, TextAlignH::Left, TextAlignV::Middle);
                        let entity_idx = out.entities.len() as u32;
                        out.include_point(bmin);
                        out.include_point(bmax);
                        out.texts.push(RawText {
                            text: cleaned.clone(),
                            position: pos,
                            height: h,
                            rotation: rot,
                            width_factor: 1.0,
                            align_h: TextAlignH::Left,
                            align_v: TextAlignV::Middle,
                            color,
                            is_aci7,
                            layer_idx,
                            entity_idx,
                            bounds_min: bmin,
                            bounds_max: bmax,
                            rendered_as_strokes: false,
                        });
                        self.layers[layer_idx as usize].entity_count += 1;
                        out.entities.push(RawEntityMeta {
                            kind: EntityKind::MText,
                            layer_idx,
                            color,
                            is_aci7,
                            linetype,
                            block_name: ctx.top_block_name.clone(),
                            length: None,
                            area: None,
                            radius: None,
                            text_preview: Some(cleaned),
                            bounds_min: bmin,
                            bounds_max: bmax,
                            seg_start: out.segments.len() as u32,
                            seg_count: 0,
                        });
                    }
                }
            }

            EntityType::Viewport(vp) if is_paper_space => {
                self.compile_viewport(vp, out);
            }

            EntityType::Point(pt) => {
                // Defpoints 上的定义点在 AutoCAD 中不显示，跳过以免污染标注视觉
                if self.layers[layer_idx as usize].name.eq_ignore_ascii_case("defpoints") {
                    return;
                }
                let p = mat.apply([pt.location.x, pt.location.y]);
                out.snaps.push(RawSnap { pos: p, kind: SnapKind::Endpoint, layer_idx });
            }

            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_lwpolyline(
        &mut self,
        pl: &LwPolyline,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        pattern: LinePattern,
        out: &mut SpaceBuilder,
    ) {
        let n = pl.vertices.len();
        if n < 2 {
            return;
        }
        let ocs = ocs_matrix(pl.normal);
        let entity_idx = out.entities.len() as u32;
        let seg_start = out.segments.len() as u32;
        let seg_pairs = if pl.is_closed { n } else { n - 1 };

        let mut bmin = [f64::INFINITY, f64::INFINITY];
        let mut bmax = [f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut total_len = 0.0;
        let mut area_ring: Vec<[f64; 2]> = Vec::new();
        let scale = mat.scale_approx();

        for i in 0..seg_pairs {
            let v0 = &pl.vertices[i];
            let v1 = &pl.vertices[(i + 1) % n];
            let w = if pl.constant_width > 0.0 {
                pl.constant_width
            } else {
                0.5 * (v0.start_width + v0.end_width)
            } * scale;

            let p0_ocs = [v0.location.x, v0.location.y];
            let p1_ocs = [v1.location.x, v1.location.y];

            let sub_pts = sample_bulge_segment(p0_ocs, p1_ocs, v0.bulge);
            let mut prev_w = {
                let w3 = ocs_to_wcs(&ocs, sub_pts[0][0], sub_pts[0][1], pl.elevation);
                mat.apply([w3.x, w3.y])
            };
            expand_bounds(&mut bmin, &mut bmax, prev_w);
            out.snaps.push(RawSnap { pos: prev_w, kind: SnapKind::Endpoint, layer_idx });
            if area_ring.is_empty() {
                area_ring.push(prev_w);
            }

            for pt_ocs in sub_pts.iter().skip(1) {
                let w3 = ocs_to_wcs(&ocs, pt_ocs[0], pt_ocs[1], pl.elevation);
                let cur_w = mat.apply([w3.x, w3.y]);
                total_len += dist2(prev_w, cur_w);
                push_segment(out, prev_w, cur_w, color, layer_idx, pattern, is_aci7, entity_idx, w as f32);
                expand_bounds(&mut bmin, &mut bmax, cur_w);
                area_ring.push(cur_w);
                prev_w = cur_w;
            }
            if v0.bulge.abs() < 1e-8 {
                let w0 = ocs_to_wcs(&ocs, p0_ocs[0], p0_ocs[1], pl.elevation);
                let w1 = ocs_to_wcs(&ocs, p1_ocs[0], p1_ocs[1], pl.elevation);
                let a = mat.apply([w0.x, w0.y]);
                let b = mat.apply([w1.x, w1.y]);
                out.snaps.push(RawSnap {
                    pos: [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])],
                    kind: SnapKind::Midpoint,
                    layer_idx,
                });
            }
        }
        if !pl.is_closed {
            let last = &pl.vertices[n - 1];
            let w3 = ocs_to_wcs(&ocs, last.location.x, last.location.y, pl.elevation);
            out.snaps.push(RawSnap { pos: mat.apply([w3.x, w3.y]), kind: SnapKind::Endpoint, layer_idx });
        }

        let seg_count = out.segments.len() as u32 - seg_start;
        if seg_count == 0 {
            return;
        }
        let area = if pl.is_closed && area_ring.len() >= 3 {
            Some(polygon_area(&area_ring).abs())
        } else {
            None
        };
        self.layers[layer_idx as usize].entity_count += 1;
        out.entities.push(RawEntityMeta {
            kind: EntityKind::Polyline,
            layer_idx,
            color,
            is_aci7,
            linetype,
            block_name: ctx.top_block_name.clone(),
            length: Some(total_len),
            area,
            radius: None,
            text_preview: None,
            bounds_min: bmin,
            bounds_max: bmax,
            seg_start,
            seg_count,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_polyline2d(
        &mut self,
        pl: &Polyline2D,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        pattern: LinePattern,
        out: &mut SpaceBuilder,
    ) {
        let n = pl.vertices.len();
        if n < 2 {
            return;
        }
        let ocs = ocs_matrix(pl.normal);
        let entity_idx = out.entities.len() as u32;
        let seg_start = out.segments.len() as u32;
        let closed = pl.is_closed();
        let seg_pairs = if closed { n } else { n - 1 };

        let mut bmin = [f64::INFINITY, f64::INFINITY];
        let mut bmax = [f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut total_len = 0.0;
        let mut area_ring: Vec<[f64; 2]> = Vec::new();
        let scale = mat.scale_approx();

        for i in 0..seg_pairs {
            let v0 = &pl.vertices[i];
            let v1 = &pl.vertices[(i + 1) % n];
            let w = 0.5 * (v0.start_width + v0.end_width) * scale;
            let sub_pts = sample_bulge_segment([v0.location.x, v0.location.y], [v1.location.x, v1.location.y], v0.bulge);
            let mut prev_w = {
                let w3 = ocs_to_wcs(&ocs, sub_pts[0][0], sub_pts[0][1], pl.elevation);
                mat.apply([w3.x, w3.y])
            };
            expand_bounds(&mut bmin, &mut bmax, prev_w);
            out.snaps.push(RawSnap { pos: prev_w, kind: SnapKind::Endpoint, layer_idx });
            if area_ring.is_empty() {
                area_ring.push(prev_w);
            }
            for pt_ocs in sub_pts.iter().skip(1) {
                let w3 = ocs_to_wcs(&ocs, pt_ocs[0], pt_ocs[1], pl.elevation);
                let cur_w = mat.apply([w3.x, w3.y]);
                total_len += dist2(prev_w, cur_w);
                push_segment(out, prev_w, cur_w, color, layer_idx, pattern, is_aci7, entity_idx, w as f32);
                expand_bounds(&mut bmin, &mut bmax, cur_w);
                area_ring.push(cur_w);
                prev_w = cur_w;
            }
        }

        let seg_count = out.segments.len() as u32 - seg_start;
        if seg_count == 0 {
            return;
        }
        let area = if closed && area_ring.len() >= 3 {
            Some(polygon_area(&area_ring).abs())
        } else {
            None
        };
        self.layers[layer_idx as usize].entity_count += 1;
        out.entities.push(RawEntityMeta {
            kind: EntityKind::Polyline,
            layer_idx,
            color,
            is_aci7,
            linetype,
            block_name: ctx.top_block_name.clone(),
            length: Some(total_len),
            area,
            radius: None,
            text_preview: None,
            bounds_min: bmin,
            bounds_max: bmax,
            seg_start,
            seg_count,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_simple_polyline(
        &mut self,
        pts: &[[f64; 2]],
        closed: bool,
        kind: EntityKind,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        pattern: LinePattern,
        ctx: &InheritCtx,
        out: &mut SpaceBuilder,
    ) {
        if pts.len() < 2 {
            return;
        }
        let entity_idx = out.entities.len() as u32;
        let seg_start = out.segments.len() as u32;
        let (mut bmin, mut bmax) = (pts[0], pts[0]);
        let mut total_len = 0.0;

        for w in pts.windows(2) {
            total_len += dist2(w[0], w[1]);
            push_segment(out, w[0], w[1], color, layer_idx, pattern, is_aci7, entity_idx, 0.0);
            expand_bounds(&mut bmin, &mut bmax, w[1]);
        }
        if closed && pts.len() >= 3 && dist2(pts[0], *pts.last().unwrap()) > 1e-9 {
            let last = *pts.last().unwrap();
            total_len += dist2(last, pts[0]);
            push_segment(out, last, pts[0], color, layer_idx, pattern, is_aci7, entity_idx, 0.0);
        }
        out.snaps.push(RawSnap { pos: pts[0], kind: SnapKind::Endpoint, layer_idx });
        out.snaps.push(RawSnap { pos: *pts.last().unwrap(), kind: SnapKind::Endpoint, layer_idx });

        let seg_count = out.segments.len() as u32 - seg_start;
        let area = if closed && pts.len() >= 3 {
            Some(polygon_area(pts).abs())
        } else {
            None
        };
        self.layers[layer_idx as usize].entity_count += 1;
        out.entities.push(RawEntityMeta {
            kind,
            layer_idx,
            color,
            is_aci7,
            linetype,
            block_name: ctx.top_block_name.clone(),
            length: Some(total_len),
            area,
            radius: None,
            text_preview: None,
            bounds_min: bmin,
            bounds_max: bmax,
            seg_start,
            seg_count,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_hatch(
        &mut self,
        hatch: &Hatch,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        out: &mut SpaceBuilder,
    ) {
        let ocs = ocs_matrix(hatch.normal);
        let mut loops: Vec<Vec<[f64; 2]>> = Vec::new();
        for path in &hatch.paths {
            let mut ring: Vec<[f64; 2]> = Vec::new();
            for edge in &path.edges {
                match edge {
                    BoundaryEdge::Line(l) => {
                        push_ring_pt(&mut ring, transform_ocs(&ocs, l.start.x, l.start.y, hatch.elevation, mat));
                        push_ring_pt(&mut ring, transform_ocs(&ocs, l.end.x, l.end.y, hatch.elevation, mat));
                    }
                    BoundaryEdge::CircularArc(a) => {
                        let mut sweep = if a.counter_clockwise {
                            a.end_angle - a.start_angle
                        } else {
                            a.start_angle - a.end_angle
                        };
                        if sweep <= 1e-10 {
                            sweep += TAU;
                        }
                        let dir = if a.counter_clockwise { 1.0 } else { -1.0 };
                        let steps = ((36.0 * (sweep / TAU)).ceil() as usize).clamp(8, 64);
                        for k in 0..=steps {
                            let ang = a.start_angle + dir * sweep * (k as f64) / (steps as f64);
                            let x = a.center.x + a.radius * ang.cos();
                            let y = a.center.y + a.radius * ang.sin();
                            push_ring_pt(&mut ring, transform_ocs(&ocs, x, y, hatch.elevation, mat));
                        }
                    }
                    BoundaryEdge::EllipticArc(e) => {
                        let mut sweep = if e.counter_clockwise {
                            e.end_angle - e.start_angle
                        } else {
                            e.start_angle - e.end_angle
                        };
                        if sweep <= 1e-10 {
                            sweep += TAU;
                        }
                        let dir = if e.counter_clockwise { 1.0 } else { -1.0 };
                        let steps = ((48.0 * (sweep / TAU)).ceil() as usize).clamp(8, 64);
                        let maj = e.major_axis_endpoint;
                        let min = Vector2::new(-maj.y * e.minor_axis_ratio, maj.x * e.minor_axis_ratio);
                        for k in 0..=steps {
                            let t = e.start_angle + dir * sweep * (k as f64) / (steps as f64);
                            let x = e.center.x + maj.x * t.cos() + min.x * t.sin();
                            let y = e.center.y + maj.y * t.cos() + min.y * t.sin();
                            push_ring_pt(&mut ring, transform_ocs(&ocs, x, y, hatch.elevation, mat));
                        }
                    }
                    BoundaryEdge::Spline(s) => {
                        if s.control_points.len() >= 2 {
                            let pts: Vec<[f64; 2]> = s
                                .control_points
                                .iter()
                                .map(|p| transform_ocs(&ocs, p.x, p.y, hatch.elevation, mat))
                                .collect();
                            for p in pts {
                                push_ring_pt(&mut ring, p);
                            }
                        }
                    }
                    BoundaryEdge::Polyline(p) => {
                        let n = p.vertices.len();
                        let segs = if p.is_closed { n } else { n.saturating_sub(1) };
                        for i in 0..segs {
                            let v0 = p.vertices[i];
                            let v1 = p.vertices[(i + 1) % n];
                            let sub = sample_bulge_segment([v0.x, v0.y], [v1.x, v1.y], v0.z);
                            for sp in sub {
                                push_ring_pt(&mut ring, transform_ocs(&ocs, sp[0], sp[1], hatch.elevation, mat));
                            }
                        }
                    }
                }
            }
            if ring.len() >= 3 {
                // 移除首尾重合点
                if dist2(ring[0], *ring.last().unwrap()) < 1e-8 {
                    ring.pop();
                }
                if ring.len() >= 3 {
                    loops.push(ring);
                }
            }
        }

        if loops.is_empty() {
            return;
        }

        let entity_idx = out.entities.len() as u32;
        let seg_start = out.segments.len() as u32;
        let mut bmin = [f64::INFINITY, f64::INFINITY];
        let mut bmax = [f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut net_area = 0.0;

        for ring in &loops {
            for &p in ring {
                out.include_point(p);
                expand_bounds(&mut bmin, &mut bmax, p);
            }
        }

        if hatch.is_solid || hatch.gradient_color.enabled || hatch.pattern.lines.is_empty() {
            // 按绝对面积降序，把内部环分配给包含它的外环做带孔三角剖分
            let mut indexed: Vec<(usize, f64)> = loops
                .iter()
                .enumerate()
                .map(|(i, r)| (i, polygon_area(r).abs()))
                .collect();
            indexed.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

            let mut used = vec![false; loops.len()];
            let fill_color = if hatch.gradient_color.enabled {
                hatch
                    .gradient_color
                    .colors
                    .first()
                    .and_then(|c| c.color.rgb())
                    .map(|(r, g, b)| [r, g, b, 200])
                    .unwrap_or([color[0], color[1], color[2], 200])
            } else {
                [color[0], color[1], color[2], 190]
            };

            for &(outer_i, outer_area) in &indexed {
                if used[outer_i] {
                    continue;
                }
                used[outer_i] = true;
                net_area += outer_area;
                let mut flat = Vec::new();
                let mut holes = Vec::new();
                for &p in &loops[outer_i] {
                    flat.push(p[0]);
                    flat.push(p[1]);
                }
                for &(inner_i, inner_area) in &indexed {
                    if used[inner_i] {
                        continue;
                    }
                    if point_in_polygon(loops[inner_i][0], &loops[outer_i]) {
                        used[inner_i] = true;
                        net_area = (net_area - inner_area).max(0.0);
                        holes.push(flat.len() / 2);
                        for &p in &loops[inner_i] {
                            flat.push(p[0]);
                            flat.push(p[1]);
                        }
                    }
                }
                if let Ok(tris) = earcutr::earcut(&flat, &holes, 2) {
                    for tri in tris.chunks_exact(3) {
                        let p0 = [flat[tri[0] * 2], flat[tri[0] * 2 + 1]];
                        let p1 = [flat[tri[1] * 2], flat[tri[1] * 2 + 1]];
                        let p2 = [flat[tri[2] * 2], flat[tri[2] * 2 + 1]];
                        out.fills.push(RawFillTri {
                            pts: [p0, p1, p2],
                            color: fill_color,
                            layer_idx,
                            is_aci7,
                            entity_idx,
                        });
                    }
                }
            }
        } else {
            // 扫描线图案填充（机械剖面线/建筑材质线）
            for r in &loops {
                net_area += polygon_area(r).abs();
            }
            let scale = mat.scale_approx().max(1e-6);
            let rot_off = mat.rotation_offset();
            let mut emitted_hatch_segs = 0usize;
            const MAX_HATCH_SEGS: usize = 4000;

            for pline in &hatch.pattern.lines {
                if emitted_hatch_segs >= MAX_HATCH_SEGS {
                    break;
                }
                let angle = pline.angle + rot_off;
                let dir = [angle.cos(), angle.sin()];
                let perp = [-dir[1], dir[0]];
                let step = ((pline.offset.x * pline.offset.x + pline.offset.y * pline.offset.y).sqrt() * scale).max(1e-6);
                let step_perp = (pline.offset.y.abs() * scale).max(step * 0.25);

                // 投影包围盒四个角到 perp 方向确定扫描线起止
                let corners = [
                    [bmin[0], bmin[1]],
                    [bmax[0], bmin[1]],
                    [bmax[0], bmax[1]],
                    [bmin[0], bmax[1]],
                ];
                let mut v_min = f64::INFINITY;
                let mut v_max = f64::NEG_INFINITY;
                for c in corners {
                    let v = c[0] * perp[0] + c[1] * perp[1];
                    v_min = v_min.min(v);
                    v_max = v_max.max(v);
                }
                let lines_count = ((v_max - v_min) / step_perp).ceil() as usize;
                let effective_step = if lines_count > 600 {
                    (v_max - v_min) / 600.0
                } else {
                    step_perp
                };

                let base_w = transform_ocs(&ocs, pline.base_point.x, pline.base_point.y, hatch.elevation, mat);
                let base_v = base_w[0] * perp[0] + base_w[1] * perp[1];
                let k_start = ((v_min - base_v) / effective_step).floor() as i64;
                let k_end = ((v_max - base_v) / effective_step).ceil() as i64;

                for k in k_start..=k_end {
                    if emitted_hatch_segs >= MAX_HATCH_SEGS {
                        break;
                    }
                    let v = base_v + (k as f64) * effective_step;
                    let mut us: Vec<f64> = Vec::new();
                    for ring in &loops {
                        let m = ring.len();
                        for i in 0..m {
                            let a = ring[i];
                            let b = ring[(i + 1) % m];
                            let va = a[0] * perp[0] + a[1] * perp[1] - v;
                            let vb = b[0] * perp[0] + b[1] * perp[1] - v;
                            if (va <= 0.0 && vb > 0.0) || (vb <= 0.0 && va > 0.0) {
                                let t = va / (va - vb);
                                let ix = a[0] + t * (b[0] - a[0]);
                                let iy = a[1] + t * (b[1] - a[1]);
                                us.push(ix * dir[0] + iy * dir[1]);
                            }
                        }
                    }
                    us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    for pair in us.chunks_exact(2) {
                        let p0 = [pair[0] * dir[0] + v * perp[0], pair[0] * dir[1] + v * perp[1]];
                        let p1 = [pair[1] * dir[0] + v * perp[0], pair[1] * dir[1] + v * perp[1]];
                        if dist2(p0, p1) > 1e-6 {
                            push_segment(out, p0, p1, color, layer_idx, LinePattern::Solid, is_aci7, entity_idx, 0.0);
                            emitted_hatch_segs += 1;
                        }
                    }
                }
            }
        }

        let seg_count = out.segments.len() as u32 - seg_start;
        self.layers[layer_idx as usize].entity_count += 1;
        out.entities.push(RawEntityMeta {
            kind: EntityKind::Hatch,
            layer_idx,
            color,
            is_aci7,
            linetype,
            block_name: ctx.top_block_name.clone(),
            length: None,
            area: Some(net_area),
            radius: None,
            text_preview: Some(hatch.pattern.name.clone()),
            bounds_min: bmin,
            bounds_max: bmax,
            seg_start,
            seg_count,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_text(
        &mut self,
        t: &Text,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        out: &mut SpaceBuilder,
    ) {
        let cleaned = clean_cad_text(&t.value);
        if cleaned.is_empty() {
            return;
        }
        let ocs = ocs_matrix(t.normal);
        let use_align = (t.horizontal_alignment != TextHorizontalAlignment::Left
            || t.vertical_alignment != TextVerticalAlignment::Baseline)
            && t.alignment_point.is_some();
        let raw_pt = if use_align {
            t.alignment_point.unwrap()
        } else {
            t.insertion_point
        };
        let p = ocs_to_wcs(&ocs, raw_pt.x, raw_pt.y, raw_pt.z);
        let pos = mat.apply([p.x, p.y]);
        let h = (t.height * mat.scale_approx()).max(1e-3);
        let rot = t.rotation + mat.rotation_offset();
        let wf = if t.width_factor > 0.01 { t.width_factor } else { 1.0 };

        let align_h = match t.horizontal_alignment {
            TextHorizontalAlignment::Center | TextHorizontalAlignment::Middle => TextAlignH::Center,
            TextHorizontalAlignment::Right => TextAlignH::Right,
            _ => TextAlignH::Left,
        };
        let align_v = match t.vertical_alignment {
            TextVerticalAlignment::Top => TextAlignV::Top,
            TextVerticalAlignment::Middle => TextAlignV::Middle,
            TextVerticalAlignment::Bottom => TextAlignV::Bottom,
            TextVerticalAlignment::Baseline => {
                if t.horizontal_alignment == TextHorizontalAlignment::Middle {
                    TextAlignV::Middle
                } else {
                    TextAlignV::Baseline
                }
            }
        };

        let (bmin, bmax) = estimate_text_bounds(&cleaned, pos, h, rot, wf, align_h, align_v);
        let entity_idx = out.entities.len() as u32;
        let seg_start = out.segments.len() as u32;
        let shx_segs = self.try_emit_shx_strokes(
            &t.style,
            &cleaned,
            pos,
            h,
            rot,
            wf,
            t.oblique_angle,
            align_h,
            align_v,
            color,
            layer_idx,
            is_aci7,
            entity_idx,
            out,
        );
        out.include_point(bmin);
        out.include_point(bmax);
        out.texts.push(RawText {
            text: cleaned.clone(),
            position: pos,
            height: h,
            rotation: rot,
            width_factor: wf,
            align_h,
            align_v,
            color,
            is_aci7,
            layer_idx,
            entity_idx,
            bounds_min: bmin,
            bounds_max: bmax,
            rendered_as_strokes: shx_segs > 0,
        });
        self.layers[layer_idx as usize].entity_count += 1;
        out.entities.push(RawEntityMeta {
            kind: EntityKind::Text,
            layer_idx,
            color,
            is_aci7,
            linetype,
            block_name: ctx.top_block_name.clone(),
            length: None,
            area: None,
            radius: None,
            text_preview: Some(cleaned),
            bounds_min: bmin,
            bounds_max: bmax,
            seg_start,
            seg_count: shx_segs,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_mtext(
        &mut self,
        m: &MText,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        out: &mut SpaceBuilder,
    ) {
        let cleaned = clean_cad_text(&m.value);
        if cleaned.is_empty() {
            return;
        }
        let pos = mat.apply([m.insertion_point.x, m.insertion_point.y]);
        let h = (m.height * mat.scale_approx()).max(1e-3);
        let base_rot = if let Some(dir) = m.dwg_x_direction {
            dir.y.atan2(dir.x)
        } else {
            m.rotation
        };
        let rot = base_rot + mat.rotation_offset();

        let (align_h, align_v) = match m.attachment_point {
            AttachmentPoint::TopLeft => (TextAlignH::Left, TextAlignV::Top),
            AttachmentPoint::TopCenter => (TextAlignH::Center, TextAlignV::Top),
            AttachmentPoint::TopRight => (TextAlignH::Right, TextAlignV::Top),
            AttachmentPoint::MiddleLeft => (TextAlignH::Left, TextAlignV::Middle),
            AttachmentPoint::MiddleCenter => (TextAlignH::Center, TextAlignV::Middle),
            AttachmentPoint::MiddleRight => (TextAlignH::Right, TextAlignV::Middle),
            AttachmentPoint::BottomLeft => (TextAlignH::Left, TextAlignV::Bottom),
            AttachmentPoint::BottomCenter => (TextAlignH::Center, TextAlignV::Bottom),
            AttachmentPoint::BottomRight => (TextAlignH::Right, TextAlignV::Bottom),
        };

        let (bmin, bmax) = estimate_text_bounds(&cleaned, pos, h, rot, 1.0, align_h, align_v);
        let entity_idx = out.entities.len() as u32;
        let seg_start = out.segments.len() as u32;
        let shx_segs = self.try_emit_shx_strokes(
            &m.style,
            &cleaned,
            pos,
            h,
            rot,
            1.0,
            0.0,
            align_h,
            align_v,
            color,
            layer_idx,
            is_aci7,
            entity_idx,
            out,
        );
        out.include_point(bmin);
        out.include_point(bmax);
        out.texts.push(RawText {
            text: cleaned.clone(),
            position: pos,
            height: h,
            rotation: rot,
            width_factor: 1.0,
            align_h,
            align_v,
            color,
            is_aci7,
            layer_idx,
            entity_idx,
            bounds_min: bmin,
            bounds_max: bmax,
            rendered_as_strokes: shx_segs > 0,
        });
        self.layers[layer_idx as usize].entity_count += 1;
        out.entities.push(RawEntityMeta {
            kind: EntityKind::MText,
            layer_idx,
            color,
            is_aci7,
            linetype,
            block_name: ctx.top_block_name.clone(),
            length: None,
            area: None,
            radius: None,
            text_preview: Some(cleaned),
            bounds_min: bmin,
            bounds_max: bmax,
            seg_start,
            seg_count: shx_segs,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_insert(
        &mut self,
        ins: &Insert,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        out: &mut SpaceBuilder,
        is_paper_space: bool,
    ) {
        let base_pt = self
            .doc
            .block_records
            .get(&ins.block_name)
            .map(|br| br.base_point)
            .unwrap_or(Vector3::ZERO);

        let cols = ins.column_count.max(1).min(200) as usize;
        let rows = ins.row_count.max(1).min(200) as usize;
        let cos = ins.rotation.cos();
        let sin = ins.rotation.sin();

        let child_ctx = InheritCtx {
            layer_idx,
            color,
            is_aci7,
            linetype,
            top_block_name: ctx
                .top_block_name
                .clone()
                .or_else(|| Some(ins.block_name.clone())),
            depth: ctx.depth + 1,
        };

        for r in 0..rows {
            for c in 0..cols {
                let lx = (c as f64) * ins.column_spacing;
                let ly = (r as f64) * ins.row_spacing;
                let tx = ins.insert_point.x + lx * cos - ly * sin;
                let ty = ins.insert_point.y + lx * sin + ly * cos;
                let local = Mat2D::from_insert(
                    tx,
                    ty,
                    ins.x_scale(),
                    ins.y_scale(),
                    ins.rotation,
                    base_pt.x,
                    base_pt.y,
                );
                let combined = mat.mul(&local);
                self.compile_block_entities(&ins.block_name, &combined, &child_ctx, out, is_paper_space);
            }
        }

        // 同时编译挂接在 INSERT 上的块属性 ATTRIB
        for attr in &ins.attributes {
            let e = EntityType::AttributeEntity(attr.clone());
            self.compile_entity(&e, mat, &child_ctx, out, is_paper_space);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_dimension(
        &mut self,
        dim: &Dimension,
        mat: &Mat2D,
        ctx: &InheritCtx,
        layer_idx: u16,
        color: [u8; 4],
        is_aci7: bool,
        linetype: String,
        out: &mut SpaceBuilder,
        is_paper_space: bool,
    ) {
        let base = dim.base();
        if !base.block_name.is_empty() && self.doc.block_records.get(&base.block_name).is_some() {
            let sx = if base.insertion_scale.x.abs() > 1e-9 {
                base.insertion_scale.x
            } else {
                1.0
            };
            let sy = if base.insertion_scale.y.abs() > 1e-9 {
                base.insertion_scale.y
            } else {
                1.0
            };
            let local = Mat2D::from_insert(
                base.insertion_point.x,
                base.insertion_point.y,
                sx,
                sy,
                base.insertion_rotation,
                0.0,
                0.0,
            );
            let combined = mat.mul(&local);
            let child_ctx = InheritCtx {
                layer_idx,
                color,
                is_aci7,
                linetype,
                top_block_name: ctx
                    .top_block_name
                    .clone()
                    .or_else(|| Some(format!("DIM:{}", base.block_name))),
                depth: ctx.depth + 1,
            };
            self.compile_block_entities(&base.block_name, &combined, &child_ctx, out, is_paper_space);
        }
    }

    fn compile_viewport(&self, vp: &Viewport, out: &mut SpaceBuilder) {
        // ID == 1 是 PaperSpace 自身主视口，不是模型空间窗口
        if vp.id <= 1 || vp.status.is_off || !vp.status.is_on {
            return;
        }
        if vp.width <= 1e-6 || vp.height <= 1e-6 || vp.view_height <= 1e-6 {
            return;
        }
        let frozen_layers: Vec<u16> = vp
            .frozen_layers
            .iter()
            .filter_map(|h| self.layer_handle_to_idx.get(h).copied())
            .collect();

        // 在 AutoCAD 中，DCS 的 view_center 与 WCS 的 view_target 叠加构成模型中心
        let model_cx = vp.view_target.x + vp.view_center.x;
        let model_cy = vp.view_target.y + vp.view_center.y;

        let half_w = vp.width * 0.5;
        let half_h = vp.height * 0.5;
        out.include_point([vp.center.x - half_w, vp.center.y - half_h]);
        out.include_point([vp.center.x + half_w, vp.center.y + half_h]);

        out.viewports.push(RawViewport {
            id: vp.id,
            center: [vp.center.x, vp.center.y],
            width: vp.width,
            height: vp.height,
            model_center: [model_cx, model_cy],
            view_height: vp.view_height,
            twist_angle: vp.twist_angle,
            frozen_layers,
        });
    }
}

/// 从磁盘加载 DWG 或 DXF 并编译为紧凑只读 `DrawingAsset`（使用默认 SHX 选项）
pub fn load_drawing(path: &Path) -> Result<DrawingAsset, LoadError> {
    load_drawing_with_options(path, &LoadOptions::default())
}

/// 从磁盘加载 DWG 或 DXF 并编译为紧凑只读 `DrawingAsset`（支持自定义 SHX 字体目录，原始 AST 返回前即释放）
pub fn load_drawing_with_options(path: &Path, options: &LoadOptions) -> Result<DrawingAsset, LoadError> {
    let start = Instant::now();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let outcome = match ext.as_str() {
        "dwg" => DwgReader::from_file(path)
            .and_then(|mut r| r.read_with_stats())
            .map_err(|e| LoadError::ParseFailed(e.to_string()))?,
        "dxf" => {
            let cfg = DxfReaderConfiguration {
                failsafe: true,
                ..Default::default()
            };
            DxfReader::from_file(path)
                .and_then(|r| r.with_configuration(cfg).read_with_stats())
                .map_err(|e| LoadError::ParseFailed(e.to_string()))?
        }
        other => return Err(LoadError::UnsupportedFormat(other.to_string())),
    };

    let doc = outcome.document;
    let diagnostics_count = outcome.stats.diagnostics.len();
    let version = format!("{:?}", doc.version);
    let units = DrawingUnits::from_insunits(doc.header.insertion_units);
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_string();

    let shx = ShxFontRegistry::new(&options.shx_dirs, path.parent(), options.prefer_builtin_shx);
    let mut compiler = DocCompiler::new(&doc, shx);
    let root_ctx = InheritCtx {
        layer_idx: *compiler.layer_name_to_idx.get("0").unwrap_or(&0),
        color: [255, 255, 255, 255],
        is_aci7: true,
        linetype: "Continuous".to_string(),
        top_block_name: None,
        depth: 0,
    };

    // 1. 编译 ModelSpace
    let mut model_builder = SpaceBuilder::new();
    compiler.compile_block_entities("*Model_Space", &Mat2D::IDENTITY, &root_ctx, &mut model_builder, false);
    let mut spaces = vec![model_builder.finish("Model".to_string(), true, None)];

    // 2. 编译所有 PaperSpace Layouts
    let mut layouts: Vec<_> = doc
        .objects
        .values()
        .filter_map(|o| match o {
            ObjectType::Layout(l) => Some(l),
            _ => None,
        })
        .collect();
    layouts.sort_by_key(|l| l.tab_order);

    for layout in layouts {
        if layout.name.eq_ignore_ascii_case("Model") {
            continue;
        }
        let block_name = doc
            .block_records
            .iter()
            .find(|br| br.handle == layout.block_record)
            .map(|br| br.name.clone());
        let Some(block_name) = block_name else {
            continue;
        };
        if block_name.eq_ignore_ascii_case("*Model_Space") {
            continue;
        }
        let mut paper_builder = SpaceBuilder::new();
        compiler.compile_block_entities(&block_name, &Mat2D::IDENTITY, &root_ctx, &mut paper_builder, true);
        let paper_size = if layout.paper_width > 1.0 && layout.paper_height > 1.0 {
            Some([layout.paper_width as f32, layout.paper_height as f32])
        } else {
            None
        };
        spaces.push(paper_builder.finish(layout.name.clone(), false, paper_size));
    }

    let layers = compiler.layers;
    // 显式释放 CadDocument 原始解析树
    drop(doc);

    Ok(DrawingAsset {
        name,
        path: Some(path.to_path_buf()),
        version,
        units,
        layers,
        spaces,
        load_ms: start.elapsed().as_secs_f64() * 1000.0,
        diagnostics_count,
        is_diff: false,
    })
}

// ───────────────────── 几何辅助函数 ─────────────────────

fn color_to_rgba(c: Color) -> ([u8; 4], bool) {
    match c {
        Color::Index(7) => ([255, 255, 255, 255], true),
        other => {
            if let Some((r, g, b)) = other.rgb() {
                ([r, g, b, 255], false)
            } else {
                ([255, 255, 255, 255], true)
            }
        }
    }
}

#[inline]
fn ocs_matrix(normal: Vector3) -> Option<Matrix3> {
    if (normal.x.abs() < 1e-9 && normal.y.abs() < 1e-9 && (normal.z - 1.0).abs() < 1e-9)
        || normal.length() < 1e-9
    {
        None
    } else {
        Some(Matrix3::arbitrary_axis(normal))
    }
}

#[inline]
fn ocs_to_wcs(ocs: &Option<Matrix3>, x: f64, y: f64, z: f64) -> Vector3 {
    match ocs {
        None => Vector3::new(x, y, z),
        Some(m) => *m * Vector3::new(x, y, z),
    }
}

#[inline]
fn transform_ocs(ocs: &Option<Matrix3>, x: f64, y: f64, z: f64, mat: &Mat2D) -> [f64; 2] {
    let w = ocs_to_wcs(ocs, x, y, z);
    mat.apply([w.x, w.y])
}

#[inline]
fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    (dx * dx + dy * dy).sqrt()
}

#[inline]
fn expand_bounds(bmin: &mut [f64; 2], bmax: &mut [f64; 2], p: [f64; 2]) {
    if p[0] < bmin[0] {
        bmin[0] = p[0];
    }
    if p[1] < bmin[1] {
        bmin[1] = p[1];
    }
    if p[0] > bmax[0] {
        bmax[0] = p[0];
    }
    if p[1] > bmax[1] {
        bmax[1] = p[1];
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn push_segment(
    out: &mut SpaceBuilder,
    p0: [f64; 2],
    p1: [f64; 2],
    color: [u8; 4],
    layer_idx: u16,
    pattern: LinePattern,
    is_aci7: bool,
    entity_idx: u32,
    width_world: f32,
) {
    if !p0[0].is_finite() || !p0[1].is_finite() || !p1[0].is_finite() || !p1[1].is_finite() {
        return;
    }
    out.include_point(p0);
    out.include_point(p1);
    out.segments.push(RawSegment {
        p0,
        p1,
        color,
        layer_idx,
        pattern,
        is_aci7,
        entity_idx,
        width_world,
    });
}

fn adaptive_circle_segments(radius: f64) -> usize {
    if radius < 2.0 {
        32
    } else if radius < 20.0 {
        48
    } else {
        72
    }
}

/// 将多段线的凸度（bulge = tan(theta/4)）圆弧段离散为点序列（包含起止点）
fn sample_bulge_segment(p0: [f64; 2], p1: [f64; 2], bulge: f64) -> Vec<[f64; 2]> {
    if bulge.abs() < 1e-8 {
        return vec![p0, p1];
    }
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let chord = (dx * dx + dy * dy).sqrt();
    if chord < 1e-10 {
        return vec![p0];
    }
    let theta = 4.0 * bulge.atan();
    let radius = chord * (1.0 + bulge * bulge) / (4.0 * bulge.abs());
    let mx = 0.5 * (p0[0] + p1[0]);
    let my = 0.5 * (p0[1] + p1[1]);
    let nx = -dy / chord;
    let ny = dx / chord;
    let h = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
    let cx = mx + h * nx;
    let cy = my + h * ny;
    let start_ang = (p0[1] - cy).atan2(p0[0] - cx);
    let steps = ((48.0 * (theta.abs() / TAU)).ceil() as usize).clamp(4, 64);

    let mut pts = Vec::with_capacity(steps + 1);
    pts.push(p0);
    for k in 1..steps {
        let ang = start_ang + theta * (k as f64) / (steps as f64);
        pts.push([cx + radius * ang.cos(), cy + radius * ang.sin()]);
    }
    pts.push(p1);
    pts
}

/// 有理 B-Spline (NURBS) Cox-de Boor 求值离散
fn sample_spline_2d(sp: &Spline, mat: &Mat2D) -> Vec<[f64; 2]> {
    if sp.control_points.len() < 2 {
        return sp
            .fit_points
            .iter()
            .map(|p| mat.apply([p.x, p.y]))
            .collect();
    }

    let n = sp.control_points.len();
    let p = (sp.degree.max(1) as usize).min(n - 1);

    let knots: Vec<f64> = if sp.knots.len() == n + p + 1 {
        sp.knots.clone()
    } else {
        // 构造标准 clamped uniform 节点向量
        let m = n + p + 1;
        let mut ks = Vec::with_capacity(m);
        for i in 0..m {
            if i <= p {
                ks.push(0.0);
            } else if i >= m - p - 1 {
                ks.push(1.0);
            } else {
                ks.push((i - p) as f64 / (n - p) as f64);
            }
        }
        ks
    };

    let t_min = knots[p];
    let t_max = knots[n];
    if (t_max - t_min).abs() < 1e-12 {
        return sp
            .control_points
            .iter()
            .map(|cp| mat.apply([cp.x, cp.y]))
            .collect();
    }

    let has_weights = sp.weights.len() == n;
    let samples = (n * 10).clamp(24, 240);
    let mut out = Vec::with_capacity(samples + 1);

    for s in 0..=samples {
        let u = if s == samples {
            t_max
        } else {
            t_min + (t_max - t_min) * (s as f64) / (samples as f64)
        };
        let span = find_knot_span(n, p, u, &knots);
        let pt = de_boor_2d(span, p, u, &knots, &sp.control_points, if has_weights { Some(&sp.weights) } else { None });
        out.push(mat.apply(pt));
    }
    out
}

fn find_knot_span(n: usize, p: usize, u: f64, knots: &[f64]) -> usize {
    if u >= knots[n] {
        return n - 1;
    }
    if u <= knots[p] {
        return p;
    }
    let mut low = p;
    let mut high = n;
    let mut mid = (low + high) / 2;
    while u < knots[mid] || u >= knots[mid + 1] {
        if u < knots[mid] {
            high = mid;
        } else {
            low = mid;
        }
        mid = (low + high) / 2;
        if low + 1 >= high {
            break;
        }
    }
    mid
}

fn de_boor_2d(
    k: usize,
    p: usize,
    u: f64,
    knots: &[f64],
    cps: &[Vector3],
    weights: Option<&[f64]>,
) -> [f64; 2] {
    let mut d: Vec<[f64; 3]> = Vec::with_capacity(p + 1);
    for j in 0..=p {
        let idx = (k + j).saturating_sub(p).min(cps.len() - 1);
        let w = weights.map(|ws| ws[idx]).unwrap_or(1.0);
        let cp = cps[idx];
        d.push([cp.x * w, cp.y * w, w]);
    }
    for r in 1..=p {
        for j in (r..=p).rev() {
            let idx = (k + j).saturating_sub(p);
            let denom = knots[idx + p + 1 - r] - knots[idx];
            let alpha = if denom.abs() > 1e-12 {
                (u - knots[idx]) / denom
            } else {
                0.0
            };
            let one_m = 1.0 - alpha;
            d[j][0] = one_m * d[j - 1][0] + alpha * d[j][0];
            d[j][1] = one_m * d[j - 1][1] + alpha * d[j][1];
            d[j][2] = one_m * d[j - 1][2] + alpha * d[j][2];
        }
    }
    let w = if d[p][2].abs() > 1e-12 { d[p][2] } else { 1.0 };
    [d[p][0] / w, d[p][1] / w]
}

fn push_ring_pt(ring: &mut Vec<[f64; 2]>, p: [f64; 2]) {
    if let Some(&last) = ring.last() {
        if dist2(last, p) < 1e-7 {
            return;
        }
    }
    ring.push(p);
}

pub fn polygon_area(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

fn point_in_polygon(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        let intersect = ((pi[1] > p[1]) != (pj[1] > p[1]))
            && (p[0] < (pj[0] - pi[0]) * (p[1] - pi[1]) / (pj[1] - pi[1] + 1e-18) + pi[0]);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn estimate_text_bounds(
    text: &str,
    pos: [f64; 2],
    height: f64,
    rotation: f64,
    width_factor: f64,
    align_h: TextAlignH,
    align_v: TextAlignV,
) -> ([f64; 2], [f64; 2]) {
    let lines: Vec<&str> = text.lines().collect();
    let line_count = lines.len().max(1) as f64;
    let max_units: f64 = lines
        .iter()
        .map(|line| {
            line.chars()
                .map(|c| if (c as u32) > 0x2E00 { 1.0 } else { 0.62 })
                .sum::<f64>()
        })
        .fold(0.5_f64, f64::max);
    let w = max_units * height * width_factor;
    let h = line_count * height * 1.25;

    let x0 = match align_h {
        TextAlignH::Left => 0.0,
        TextAlignH::Center => -0.5 * w,
        TextAlignH::Right => -w,
    };
    let y0 = match align_v {
        TextAlignV::Top => -h,
        TextAlignV::Middle => -0.5 * h,
        TextAlignV::Bottom | TextAlignV::Baseline => 0.0,
    };

    let cos = rotation.cos();
    let sin = rotation.sin();
    let corners = [
        [x0, y0],
        [x0 + w, y0],
        [x0 + w, y0 + h],
        [x0, y0 + h],
    ];
    let mut bmin = [f64::INFINITY, f64::INFINITY];
    let mut bmax = [f64::NEG_INFINITY, f64::NEG_INFINITY];
    for c in corners {
        let p = [pos[0] + c[0] * cos - c[1] * sin, pos[1] + c[0] * sin + c[1] * cos];
        expand_bounds(&mut bmin, &mut bmax, p);
    }
    (bmin, bmax)
}
