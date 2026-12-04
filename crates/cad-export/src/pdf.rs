use std::path::Path;

use ab_glyph::{Font, FontVec, OutlineCurve, PxScale, ScaleFont};
use cad_core::{CadSpace, CadTextItem, DrawingAsset, LinePattern, TextAlignH, TextAlignV};
use pdf_writer::{Content, Name, Pdf, Rect, Ref};
use thiserror::Error;

const MM_TO_PT: f32 = 72.0 / 25.4;

#[derive(Debug, Error)]
pub enum PdfExportError {
    #[error("无效的空间索引")]
    InvalidSpace,
    #[error("写入 PDF 失败: {0}")]
    IoError(String),
}

#[derive(Debug, Clone, Copy)]
pub struct PdfExportOptions {
    pub monochrome: bool,
    /// 可选局部导出范围 [min_x, min_y, max_x, max_y]；None 表示整图范围
    pub region_local: Option<[f32; 4]>,
    /// 输出 PDF 页面长边物理尺寸（毫米），默认 420.0 (A3)
    pub max_page_mm: f32,
    /// 页面留白（毫米）
    pub margin_mm: f32,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            monochrome: false,
            region_local: None,
            max_page_mm: 420.0,
            margin_mm: 10.0,
        }
    }
}

#[derive(Clone, Copy)]
struct PdfTransform {
    /// px_pt = a * lx + b * ly + tx
    /// py_pt = c * lx + d * ly + ty
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
    scale: f32,
}

impl PdfTransform {
    #[inline]
    fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        [
            self.a * p[0] + self.b * p[1] + self.tx,
            self.c * p[0] + self.d * p[1] + self.ty,
        ]
    }
}

/// 将单张图纸的指定空间导出为**真矢量 PDF**（含 Layout 视口裁剪与真矢量贝塞尔中文轮廓）
pub fn export_space_to_pdf(
    asset: &DrawingAsset,
    space_idx: usize,
    layer_visible: &[bool],
    options: &PdfExportOptions,
    font: Option<&FontVec>,
    output_path: &Path,
) -> Result<[f32; 2], PdfExportError> {
    let space = asset.spaces.get(space_idx).ok_or(PdfExportError::InvalidSpace)?;
    let [min_x, min_y, max_x, max_y] = options.region_local.unwrap_or([
        space.bounds_min[0],
        space.bounds_min[1],
        space.bounds_max[0],
        space.bounds_max[1],
    ]);

    let world_w = (max_x - min_x).max(1e-3);
    let world_h = (max_y - min_y).max(1e-3);
    let cx = 0.5 * (min_x + max_x);
    let cy = 0.5 * (min_y + max_y);

    let max_mm = options.max_page_mm.clamp(100.0, 2000.0);
    let margin_mm = options.margin_mm.clamp(0.0, max_mm * 0.2);
    let usable_max_mm = (max_mm - 2.0 * margin_mm).max(50.0);

    let (draw_w_mm, draw_h_mm) = if world_w >= world_h {
        (usable_max_mm, (usable_max_mm * (world_h / world_w)).max(40.0))
    } else {
        ((usable_max_mm * (world_w / world_h)).max(40.0), usable_max_mm)
    };

    let page_w_mm = draw_w_mm + 2.0 * margin_mm;
    let page_h_mm = draw_h_mm + 2.0 * margin_mm;
    let page_w_pt = page_w_mm * MM_TO_PT;
    let page_h_pt = page_h_mm * MM_TO_PT;

    let scale = ((draw_w_mm * MM_TO_PT) / world_w).min((draw_h_mm * MM_TO_PT) / world_h);
    let main_tf = PdfTransform {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: scale,
        tx: page_w_pt * 0.5 - scale * cx,
        ty: page_h_pt * 0.5 - scale * cy,
        scale,
    };

    let mut content = Content::new();
    content.set_line_cap(pdf_writer::types::LineCapStyle::RoundCap);
    content.set_line_join(pdf_writer::types::LineJoinStyle::RoundJoin);

    // 1. 如果是 Layout 空间，先把每个可见 PaperViewport 中的 ModelSpace 用矢量裁剪写入
    if !space.is_model && !space.viewports.is_empty() {
        let model = &asset.spaces[0];
        for vp in &space.viewports {
            let p_bl = main_tf.apply([vp.center[0] - vp.width * 0.5, vp.center[1] - vp.height * 0.5]);
            let p_tr = main_tf.apply([vp.center[0] + vp.width * 0.5, vp.center[1] + vp.height * 0.5]);
            let vw = (p_tr[0] - p_bl[0]).abs();
            let vh = (p_tr[1] - p_bl[1]).abs();
            if vw < 0.5 || vh < 0.5 {
                continue;
            }
            content.save_state();
            content.rect(p_bl[0].min(p_tr[0]), p_bl[1].min(p_tr[1]), vw, vh);
            content.clip_nonzero();
            content.end_path();

            let vp_scale = (vp.height * main_tf.scale) / (vp.view_height.max(1e-6) as f32);
            let mcx = (vp.model_center[0] - model.origin[0]) as f32;
            let mcy = (vp.model_center[1] - model.origin[1]) as f32;
            let pc = main_tf.apply(vp.center);
            let cos = (vp.twist_angle as f32).cos();
            let sin = (vp.twist_angle as f32).sin();

            let vp_tf = PdfTransform {
                a: vp_scale * cos,
                b: -vp_scale * sin,
                c: vp_scale * sin,
                d: vp_scale * cos,
                tx: pc[0] - (vp_scale * cos * mcx - vp_scale * sin * mcy),
                ty: pc[1] - (vp_scale * sin * mcx + vp_scale * cos * mcy),
                scale: vp_scale,
            };

            let mut vp_vis = layer_visible.to_vec();
            for &frozen in &vp.frozen_layers {
                if let Some(slot) = vp_vis.get_mut(frozen as usize) {
                    *slot = false;
                }
            }
            write_space_vectors(&mut content, model, &vp_vis, &vp_tf, options.monochrome, font);
            content.restore_state();
        }
    }

    // 2. 写入主空间自身实体
    write_space_vectors(&mut content, space, layer_visible, &main_tf, options.monochrome, font);

    let stream_bytes = content.finish();

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let page_tree_id = Ref::new(2);
    let page_id = Ref::new(3);
    let content_id = Ref::new(4);

    pdf.catalog(catalog_id).pages(page_tree_id);
    pdf.pages(page_tree_id).kids([page_id]).count(1);
    {
        let mut page = pdf.page(page_id);
        page.parent(page_tree_id);
        page.media_box(Rect::new(0.0, 0.0, page_w_pt, page_h_pt));
        page.contents(content_id);
        page.resources();
    }
    pdf.stream(content_id, &stream_bytes);

    let bytes = pdf.finish();
    std::fs::write(output_path, bytes).map_err(|e| PdfExportError::IoError(e.to_string()))?;

    Ok([page_w_mm, page_h_mm])
}

fn pdf_rgb(rgba: [u8; 4], is_aci7: bool, monochrome: bool) -> [f32; 3] {
    if monochrome || is_aci7 {
        return [0.05, 0.05, 0.05];
    }
    let mut r = rgba[0] as f32 / 255.0;
    let mut g = rgba[1] as f32 / 255.0;
    let mut b = rgba[2] as f32 / 255.0;
    // 白纸上将刺眼的亮黄/纯青适当压暗
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    if luma > 0.78 {
        r *= 0.62;
        g *= 0.62;
        b *= 0.62;
    }
    [r, g, b]
}

fn write_space_vectors(
    content: &mut Content,
    space: &CadSpace,
    layer_visible: &[bool],
    tf: &PdfTransform,
    monochrome: bool,
    font: Option<&FontVec>,
) {
    // 1. 填充三角形
    let mut last_fill_rgb: Option<[f32; 3]> = None;
    for tri in space.fill_vertices.chunks_exact(3) {
        let v0 = tri[0];
        if !layer_visible.get(v0.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let rgb = pdf_rgb(v0.color, v0.is_aci7, monochrome);
        if last_fill_rgb != Some(rgb) {
            content.set_fill_rgb(rgb[0], rgb[1], rgb[2]);
            last_fill_rgb = Some(rgb);
        }
        let p0 = tf.apply(v0.pos);
        let p1 = tf.apply(tri[1].pos);
        let p2 = tf.apply(tri[2].pos);
        content.move_to(p0[0], p0[1]);
        content.line_to(p1[0], p1[1]);
        content.line_to(p2[0], p2[1]);
        content.close_path();
        content.fill_nonzero();
    }

    // 2. 矢量线段（按颜色、线型、线宽减少状态切换）
    let mut last_stroke_rgb: Option<[f32; 3]> = None;
    let mut last_pattern: Option<LinePattern> = None;
    let mut last_width_q: i32 = -1;
    let mut path_open = false;

    for seg in &space.segments {
        if !layer_visible.get(seg.layer_idx as usize).copied().unwrap_or(true) {
            continue;
        }
        let rgb = pdf_rgb(seg.color, seg.is_aci7, monochrome);
        let lw = (seg.width_world * tf.scale).max(0.42);
        let lw_q = (lw * 100.0).round() as i32;

        if last_stroke_rgb != Some(rgb) || last_pattern != Some(seg.pattern) || last_width_q != lw_q {
            if path_open {
                content.stroke();
            }
            if last_stroke_rgb != Some(rgb) {
                content.set_stroke_rgb(rgb[0], rgb[1], rgb[2]);
                last_stroke_rgb = Some(rgb);
            }
            if last_width_q != lw_q {
                content.set_line_width(lw);
                last_width_q = lw_q;
            }
            if last_pattern != Some(seg.pattern) {
                match seg.pattern {
                    LinePattern::Solid => content.set_dash_pattern([], 0.0),
                    LinePattern::Dashed => content.set_dash_pattern([4.5, 2.5], 0.0),
                    LinePattern::Center => content.set_dash_pattern([9.0, 2.0, 1.5, 2.0], 0.0),
                    LinePattern::DashDotDot => content.set_dash_pattern([9.0, 1.8, 1.4, 1.8, 1.4, 1.8], 0.0),
                    LinePattern::Dotted => content.set_dash_pattern([1.2, 2.2], 0.0),
                };
                last_pattern = Some(seg.pattern);
            }
        }

        let p0 = tf.apply(seg.p0);
        let p1 = tf.apply(seg.p1);
        content.move_to(p0[0], p0[1]);
        content.line_to(p1[0], p1[1]);
        path_open = true;
    }
    if path_open {
        content.stroke();
    }
    if last_pattern.is_some() && last_pattern != Some(LinePattern::Solid) {
        content.set_dash_pattern([], 0.0);
    }

    // 3. 真矢量贝塞尔轮廓文字（彻底支持中文 + 任意旋转角，零阅读器字体依赖）
    if let Some(font) = font {
        let mut last_txt_rgb: Option<[f32; 3]> = None;
        for item in &space.texts {
            if item.rendered_as_strokes {
                continue;
            }
            if !layer_visible.get(item.layer_idx as usize).copied().unwrap_or(true) {
                continue;
            }
            let rgb = pdf_rgb(item.color, item.is_aci7, monochrome);
            if last_txt_rgb != Some(rgb) {
                content.set_fill_rgb(rgb[0], rgb[1], rgb[2]);
                last_txt_rgb = Some(rgb);
            }
            write_vector_text_item(content, font, item, tf);
        }
    }

    let _ = Name(b"");
}

fn write_vector_text_item(
    content: &mut Content,
    font: &FontVec,
    item: &CadTextItem,
    tf: &PdfTransform,
) {
    let lines: Vec<&str> = item.text.lines().collect();
    if lines.is_empty() {
        return;
    }

    let px_unit = 100.0_f32;
    let scale = PxScale::from(px_unit);
    let scaled = font.as_scaled(scale);
    let cap_scale = 1.32_f32;
    let h = item.height.max(1e-4) * cap_scale;
    let wf = item.width_factor.clamp(0.1, 10.0);
    let line_step = item.height.max(1e-4) * 1.38;
    let total_h = (lines.len() as f32 - 1.0) * line_step + item.height;

    let first_baseline_y = match item.align_v {
        TextAlignV::Top => -item.height * 0.92,
        TextAlignV::Middle => 0.5 * total_h - item.height * 0.92,
        TextAlignV::Bottom | TextAlignV::Baseline => (lines.len() as f32 - 1.0) * line_step,
    };

    let cos = item.rotation.cos();
    let sin = item.rotation.sin();
    let map_local = |lx: f32, ly: f32| -> [f32; 2] {
        let wx = item.position[0] + lx * cos - ly * sin;
        let wy = item.position[1] + lx * sin + ly * cos;
        tf.apply([wx, wy])
    };

    for (li, line) in lines.iter().enumerate() {
        let mut line_w = 0.0_f32;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            line_w += (scaled.h_advance(gid) / px_unit).max(0.25) * h * wf;
        }
        let start_x = match item.align_h {
            TextAlignH::Left => 0.0,
            TextAlignH::Center => -0.5 * line_w,
            TextAlignH::Right => -line_w,
        };
        let baseline_y = first_baseline_y - (li as f32) * line_step;
        let mut pen_x = start_x;

        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            let adv = (scaled.h_advance(gid) / px_unit).max(0.25) * h * wf;
            if let Some(outline) = font.outline(gid) {
                let mut cur_pt: Option<[f32; 2]> = None;
                let mut has_path = false;
                let inv_em = 1.0 / font.height_unscaled().max(1.0);

                let to_pdf = |p: ab_glyph::Point| -> [f32; 2] {
                    // ab_glyph::Font::outline 坐标已经是 Y 向上（字体单位）
                    let lx = pen_x + p.x * inv_em * h * wf;
                    let ly = baseline_y + p.y * inv_em * h;
                    map_local(lx, ly)
                };

                for curve in &outline.curves {
                    match *curve {
                        OutlineCurve::Line(p0, p1) => {
                            let a = to_pdf(p0);
                            let b = to_pdf(p1);
                            if cur_pt.map(|c| (c[0] - a[0]).abs() + (c[1] - a[1]).abs() > 1e-3).unwrap_or(true) {
                                content.move_to(a[0], a[1]);
                            }
                            content.line_to(b[0], b[1]);
                            cur_pt = Some(b);
                            has_path = true;
                        }
                        OutlineCurve::Quad(p0, p1, p2) => {
                            let a = to_pdf(p0);
                            let q = to_pdf(p1);
                            let b = to_pdf(p2);
                            if cur_pt.map(|c| (c[0] - a[0]).abs() + (c[1] - a[1]).abs() > 1e-3).unwrap_or(true) {
                                content.move_to(a[0], a[1]);
                            }
                            // 二次贝塞尔精确升阶为三次贝塞尔
                            let c1 = [a[0] + (2.0 / 3.0) * (q[0] - a[0]), a[1] + (2.0 / 3.0) * (q[1] - a[1])];
                            let c2 = [b[0] + (2.0 / 3.0) * (q[0] - b[0]), b[1] + (2.0 / 3.0) * (q[1] - b[1])];
                            content.cubic_to(c1[0], c1[1], c2[0], c2[1], b[0], b[1]);
                            cur_pt = Some(b);
                            has_path = true;
                        }
                        OutlineCurve::Cubic(p0, p1, p2, p3) => {
                            let a = to_pdf(p0);
                            let c1 = to_pdf(p1);
                            let c2 = to_pdf(p2);
                            let b = to_pdf(p3);
                            if cur_pt.map(|c| (c[0] - a[0]).abs() + (c[1] - a[1]).abs() > 1e-3).unwrap_or(true) {
                                content.move_to(a[0], a[1]);
                            }
                            content.cubic_to(c1[0], c1[1], c2[0], c2[1], b[0], b[1]);
                            cur_pt = Some(b);
                            has_path = true;
                        }
                    }
                }
                if has_path {
                    content.fill_nonzero();
                }
            }
            pen_x += adv;
        }
    }
}
