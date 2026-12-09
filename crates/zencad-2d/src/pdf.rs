//! 纯 Rust 高清矢量 PDF 工程图导出器（基于 pdf-writer 0.15 + ab_glyph 0.2）。

use std::f64::consts::TAU;
use std::path::Path;

use ab_glyph::{Font, FontVec, OutlineCurve, PxScale, ScaleFont};
use pdf_writer::{Content, Pdf, Rect, Ref};

use crate::model::{
    Doc2D, Entity2DKind, LineStyle, linear_dim_geometry, sample_arc_points,
};
use crate::Cad2dResult;

const MM_TO_PT: f32 = 72.0 / 25.4;

#[derive(Debug, Clone, Copy)]
pub struct PdfExportOptions {
    pub monochrome: bool,
    /// 输出 PDF 页面长边物理尺寸（mm），默认 420.0 (A3)
    pub max_page_mm: f32,
    /// 页面留白（mm）
    pub margin_mm: f32,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            monochrome: false,
            max_page_mm: 420.0,
            margin_mm: 14.0,
        }
    }
}

#[derive(Clone, Copy)]
struct PdfTransform {
    scale: f32,
    tx: f32,
    ty: f32,
}

impl PdfTransform {
    #[inline]
    fn apply(&self, p: [f64; 2]) -> [f32; 2] {
        [
            (p[0] as f32) * self.scale + self.tx,
            (p[1] as f32) * self.scale + self.ty,
        ]
    }
}

/// 将 `Doc2D` 导出为高清矢量 PDF（含实线/虚线/中心线、线性标注与系统 CJK 字体真矢量轮廓）。
pub fn export_pdf(
    doc: &Doc2D,
    path: &Path,
    options: &PdfExportOptions,
    font: Option<&FontVec>,
) -> Cad2dResult<[f32; 2]> {
    let (bmin, bmax) = doc.bounds().unwrap_or(([-100.0, -70.0], [100.0, 70.0]));
    let world_w = ((bmax[0] - bmin[0]) as f32).max(10.0);
    let world_h = ((bmax[1] - bmin[1]) as f32).max(10.0);
    let cx = 0.5 * (bmin[0] + bmax[0]) as f32;
    let cy = 0.5 * (bmin[1] + bmax[1]) as f32;

    let max_mm = options.max_page_mm.clamp(120.0, 1200.0);
    let margin_mm = options.margin_mm.clamp(4.0, max_mm * 0.2);
    let usable = (max_mm - 2.0 * margin_mm).max(60.0);

    let (draw_w_mm, draw_h_mm) = if world_w >= world_h {
        (usable, (usable * (world_h / world_w)).max(50.0))
    } else {
        ((usable * (world_w / world_h)).max(50.0), usable)
    };

    let page_w_mm = draw_w_mm + 2.0 * margin_mm;
    let page_h_mm = draw_h_mm + 2.0 * margin_mm;
    let page_w_pt = page_w_mm * MM_TO_PT;
    let page_h_pt = page_h_mm * MM_TO_PT;

    let scale = ((draw_w_mm * MM_TO_PT) / world_w).min((draw_h_mm * MM_TO_PT) / world_h);
    let tf = PdfTransform {
        scale,
        tx: page_w_pt * 0.5 - scale * cx,
        ty: page_h_pt * 0.5 - scale * cy,
    };

    let mut content = Content::new();
    content.set_line_cap(pdf_writer::types::LineCapStyle::RoundCap);
    content.set_line_join(pdf_writer::types::LineJoinStyle::RoundJoin);

    // 淡灰图框边框
    content.set_stroke_rgb(0.75, 0.78, 0.84);
    content.set_line_width(0.6);
    let m_pt = margin_mm * 0.5 * MM_TO_PT;
    content.rect(m_pt, m_pt, page_w_pt - 2.0 * m_pt, page_h_pt - 2.0 * m_pt);
    content.stroke();

    for ent in &doc.entities {
        if !doc.is_layer_visible(ent.layer_id) {
            continue;
        }
        let rgba = doc.effective_color(ent);
        let rgb = pdf_rgb(rgba, options.monochrome);
        let style = doc.effective_line_style(ent);

        content.set_stroke_rgb(rgb[0], rgb[1], rgb[2]);
        content.set_fill_rgb(rgb[0], rgb[1], rgb[2]);
        content.set_line_width(0.85);
        apply_dash(&mut content, style);

        match &ent.kind {
            Entity2DKind::Line { p0, p1 } => {
                let a = tf.apply(*p0);
                let b = tf.apply(*p1);
                content.move_to(a[0], a[1]);
                content.line_to(b[0], b[1]);
                content.stroke();
            }
            Entity2DKind::Circle { center, radius } => {
                let segs = 64usize;
                for i in 0..=segs {
                    let ang = TAU * (i as f64) / (segs as f64);
                    let pt = tf.apply([center[0] + radius * ang.cos(), center[1] + radius * ang.sin()]);
                    if i == 0 {
                        content.move_to(pt[0], pt[1]);
                    } else {
                        content.line_to(pt[0], pt[1]);
                    }
                }
                content.close_path();
                content.stroke();
            }
            Entity2DKind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let pts = sample_arc_points(*center, *radius, *start_angle, *end_angle, 40);
                for (i, p) in pts.iter().enumerate() {
                    let pt = tf.apply(*p);
                    if i == 0 {
                        content.move_to(pt[0], pt[1]);
                    } else {
                        content.line_to(pt[0], pt[1]);
                    }
                }
                content.stroke();
            }
            Entity2DKind::Polyline { points, closed } => {
                if points.len() >= 2 {
                    for (i, p) in points.iter().enumerate() {
                        let pt = tf.apply(*p);
                        if i == 0 {
                            content.move_to(pt[0], pt[1]);
                        } else {
                            content.line_to(pt[0], pt[1]);
                        }
                    }
                    if *closed {
                        content.close_path();
                    }
                    content.stroke();
                }
            }
            Entity2DKind::Text {
                pos,
                content: text,
                height,
                rotation,
            } => {
                if let Some(f) = font {
                    write_vector_text(&mut content, f, text, *pos, *height as f32, *rotation as f32, &tf);
                }
            }
            Entity2DKind::LinearDim {
                p1,
                p2,
                dim_line_pos,
                override_text,
            } => {
                content.set_dash_pattern([], 0.0);
                content.set_line_width(0.55);
                let (d1, d2, val) = linear_dim_geometry(*p1, *p2, *dim_line_pos);
                let a1 = tf.apply(*p1);
                let a2 = tf.apply(*p2);
                let b1 = tf.apply(d1);
                let b2 = tf.apply(d2);
                content.move_to(a1[0], a1[1]);
                content.line_to(b1[0], b1[1]);
                content.move_to(a2[0], a2[1]);
                content.line_to(b2[0], b2[1]);
                content.move_to(b1[0], b1[1]);
                content.line_to(b2[0], b2[1]);
                content.stroke();

                let label = override_text
                    .clone()
                    .unwrap_or_else(|| format!("{val:.1}"));
                if let Some(f) = font {
                    let mid = [0.5 * (d1[0] + d2[0]), 0.5 * (d1[1] + d2[1])];
                    let text_h = ((val * 0.06).clamp(3.0, 8.0)) as f32;
                    write_vector_text(&mut content, f, &label, mid, text_h, 0.0, &tf);
                }
            }
        }
    }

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

    std::fs::write(path, pdf.finish())?;
    Ok([page_w_mm, page_h_mm])
}

fn apply_dash(content: &mut Content, style: LineStyle) {
    match style {
        LineStyle::Solid => content.set_dash_pattern([], 0.0),
        LineStyle::Dashed => content.set_dash_pattern([5.0, 3.0], 0.0),
        LineStyle::Center => content.set_dash_pattern([10.0, 2.5, 2.0, 2.5], 0.0),
        LineStyle::Dotted => content.set_dash_pattern([1.2, 2.4], 0.0),
    };
}

fn pdf_rgb(rgba: [u8; 4], monochrome: bool) -> [f32; 3] {
    if monochrome {
        return [0.06, 0.06, 0.08];
    }
    let mut r = rgba[0] as f32 / 255.0;
    let mut g = rgba[1] as f32 / 255.0;
    let mut b = rgba[2] as f32 / 255.0;
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    if luma > 0.78 {
        r *= 0.25;
        g *= 0.28;
        b *= 0.34;
    }
    [r, g, b]
}

fn write_vector_text(
    content: &mut Content,
    font: &FontVec,
    text: &str,
    pos: [f64; 2],
    height: f32,
    rotation: f32,
    tf: &PdfTransform,
) {
    let px_unit = 100.0_f32;
    let scaled = font.as_scaled(PxScale::from(px_unit));
    let h = height.max(1.0) * 1.25;
    let inv_em = 1.0 / font.height_unscaled().max(1.0);
    let cos = rotation.cos();
    let sin = rotation.sin();
    let map_local = |lx: f32, ly: f32| -> [f32; 2] {
        let wx = pos[0] + (lx * cos - ly * sin) as f64;
        let wy = pos[1] + (lx * sin + ly * cos) as f64;
        tf.apply([wx, wy])
    };

    for (li, line) in text.lines().enumerate() {
        let baseline_y = -(li as f32) * h * 1.3;
        let mut pen_x = 0.0_f32;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            let adv = (scaled.h_advance(gid) / px_unit).max(0.28) * h;
            if let Some(outline) = font.outline(gid) {
                let mut cur_pt: Option<[f32; 2]> = None;
                let mut has_path = false;
                let to_pdf = |p: ab_glyph::Point| -> [f32; 2] {
                    map_local(pen_x + p.x * inv_em * h, baseline_y + p.y * inv_em * h)
                };
                for curve in &outline.curves {
                    match *curve {
                        OutlineCurve::Line(p0, p1) => {
                            let a = to_pdf(p0);
                            let b = to_pdf(p1);
                            if cur_pt
                                .map(|c| (c[0] - a[0]).abs() + (c[1] - a[1]).abs() > 1e-3)
                                .unwrap_or(true)
                            {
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
                            if cur_pt
                                .map(|c| (c[0] - a[0]).abs() + (c[1] - a[1]).abs() > 1e-3)
                                .unwrap_or(true)
                            {
                                content.move_to(a[0], a[1]);
                            }
                            let c1 = [
                                a[0] + (2.0 / 3.0) * (q[0] - a[0]),
                                a[1] + (2.0 / 3.0) * (q[1] - a[1]),
                            ];
                            let c2 = [
                                b[0] + (2.0 / 3.0) * (q[0] - b[0]),
                                b[1] + (2.0 / 3.0) * (q[1] - b[1]),
                            ];
                            content.cubic_to(c1[0], c1[1], c2[0], c2[1], b[0], b[1]);
                            cur_pt = Some(b);
                            has_path = true;
                        }
                        OutlineCurve::Cubic(p0, p1, p2, p3) => {
                            let a = to_pdf(p0);
                            let c1 = to_pdf(p1);
                            let c2 = to_pdf(p2);
                            let b = to_pdf(p3);
                            if cur_pt
                                .map(|c| (c[0] - a[0]).abs() + (c[1] - a[1]).abs() > 1e-3)
                                .unwrap_or(true)
                            {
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
