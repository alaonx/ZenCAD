//! DWG / DXF 双向读写与 Proxy Graphics 代理图元解码。

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::path::Path;

use acadrust::entities::{
    Arc as CadArc, CheckedProxyGraphicRecord, Circle as CadCircle, Dimension, DimensionLinear,
    Line as CadLine, LwPolyline, LwVertex, ProxyGraphicCommand, Text as CadText,
};
use acadrust::tables::{Layer, LineType, LineTypeElement};
use acadrust::types::{Color, Matrix3, Vector2, Vector3};
use acadrust::{
    CadDocument, DwgReader, DwgWriter, DxfReader, DxfReaderConfiguration, DxfWriter, EntityType,
};

use crate::model::{
    Doc2D, Entity2DKind, Layer2D, LineStyle, dist2, linear_dim_geometry, normalize_angle,
};
use crate::mtext::clean_cad_text;
use crate::proxy::{
    Mat4Stack, classify_linetype, decode_codepage_bytes, decode_encoded_color,
    decode_proxy_records, sample_arc_3d, solve_arc_3pts, solve_circle_3pts,
};
use crate::{Cad2dError, Cad2dResult};

/// 2D 仿射变换矩阵（用于 INSERT 块递归展开）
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

    fn from_insert(
        tx: f64,
        ty: f64,
        sx: f64,
        sy: f64,
        rot: f64,
        base_x: f64,
        base_y: f64,
    ) -> Self {
        let cos = rot.cos();
        let sin = rot.sin();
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
        let s = 0.5 * (sx + sy);
        if s.is_finite() && s > 1e-9 { s } else { 1.0 }
    }

    #[inline]
    fn rotation_offset(&self) -> f64 {
        self.c.atan2(self.a)
    }
}

/// 从磁盘导入标准 DWG 或 DXF 文件并转换为完全可编辑的 `Doc2D`。
pub fn import_cad_file(path: &Path) -> Cad2dResult<Doc2D> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let cad = match ext.as_str() {
        "dwg" => DwgReader::from_file(path)
            .map_err(|e| Cad2dError::CadIo(format!("打开 DWG 失败: {e}")))?
            .read()
            .map_err(|e| Cad2dError::CadIo(format!("解析 DWG 失败: {e}")))?,
        "dxf" => DxfReader::from_file(path)
            .map_err(|e| Cad2dError::CadIo(format!("打开 DXF 失败: {e}")))?
            .with_configuration(DxfReaderConfiguration::default())
            .read()
            .map_err(|e| Cad2dError::CadIo(format!("解析 DXF 失败: {e}")))?,
        other => return Err(Cad2dError::UnsupportedFormat(other.to_string())),
    };

    let title = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "导入图纸".to_string());
    Ok(convert_acadrust_to_doc2d(&cad, title))
}

/// 将内存中的 `acadrust::CadDocument` 转换为 `Doc2D`（便于单测直接构造 DWG/Proxy 测试用例）。
pub fn convert_acadrust_to_doc2d(cad: &CadDocument, title: String) -> Doc2D {
    let mut doc = Doc2D::new(title);
    doc.layers.clear();
    doc.next_layer_id = 0;

    // 1. 收集线型定义表（支持自定义虚线 elements 识别）
    let mut lt_styles: HashMap<String, LineStyle> = HashMap::new();
    for lt in cad.line_types.iter() {
        let style = classify_linetype(&lt.name, &lt.elements);
        lt_styles.insert(lt.name.to_ascii_lowercase(), style);
    }

    // 2. 收集图层
    let mut layer_map: HashMap<String, u32> = HashMap::new();
    for layer in cad.layers.iter() {
        let id = doc.next_layer_id;
        doc.next_layer_id += 1;
        let rgba = color_to_rgba(layer.color);
        let style = lt_styles
            .get(&layer.line_type.to_ascii_lowercase())
            .copied()
            .unwrap_or_else(|| classify_linetype(&layer.line_type, &[]));
        doc.layers.push(Layer2D {
            id,
            name: layer.name.clone(),
            color: rgba,
            visible: !layer.flags.off && !layer.flags.frozen,
            locked: layer.flags.locked,
            line_type: style,
        });
        layer_map.insert(layer.name.to_ascii_lowercase(), id);
    }
    if doc.layers.is_empty() {
        doc.layers.push(Layer2D {
            id: 0,
            name: "0".to_string(),
            color: [226, 232, 240, 255],
            visible: true,
            locked: false,
            line_type: LineStyle::Solid,
        });
        doc.next_layer_id = 1;
        layer_map.insert("0".to_string(), 0);
    }

    let code_page = cad.header.code_page.clone();

    // 3. 递归展开 ModelSpace 图元（优先使用 model_space_entities 避免块定义重复绘制）
    let ms_entities: Vec<&EntityType> = cad.model_space_entities().collect();
    let iter_entities: Vec<&EntityType> = if ms_entities.is_empty() {
        cad.entities().collect()
    } else {
        ms_entities
    };
    for ent in iter_entities {
        ingest_entity(
            cad,
            ent,
            &Mat2D::IDENTITY,
            0,
            None,
            &code_page,
            &mut layer_map,
            &mut doc,
            0,
        );
    }

    doc
}

#[allow(clippy::too_many_arguments)]
fn ingest_entity(
    cad: &CadDocument,
    ent: &EntityType,
    mat: &Mat2D,
    inherit_layer: u32,
    inherit_color: Option<[u8; 4]>,
    code_page: &str,
    layer_map: &mut HashMap<String, u32>,
    doc: &mut Doc2D,
    depth: usize,
) {
    if depth > 16 {
        return;
    }

    let common = ent.common();
    let layer_id = if !common.layer.is_empty() {
        resolve_or_create_layer(&common.layer, layer_map, doc)
    } else {
        inherit_layer
    };
    let color_override = match common.color {
        Color::ByLayer | Color::None => None,
        Color::ByBlock => inherit_color,
        other => Some(color_to_rgba(other)),
    };

    match ent {
        EntityType::Line(line) => {
            let p0 = mat.apply([line.start.x, line.start.y]);
            let p1 = mat.apply([line.end.x, line.end.y]);
            if dist2(p0, p1) > 1e-8 {
                doc.push_entity_raw(layer_id, color_override, Entity2DKind::Line { p0, p1 });
            }
        }
        EntityType::Circle(circle) => {
            let ocs = ocs_matrix(circle.normal);
            let w_center = ocs_to_wcs(&ocs, circle.center.x, circle.center.y, circle.center.z);
            let center = mat.apply([w_center.x, w_center.y]);
            let radius = (circle.radius.abs() * mat.scale_approx()).max(1e-4);
            doc.push_entity_raw(
                layer_id,
                color_override,
                Entity2DKind::Circle { center, radius },
            );
        }
        EntityType::Arc(arc) => {
            let ocs = ocs_matrix(arc.normal);
            let w_center = ocs_to_wcs(&ocs, arc.center.x, arc.center.y, arc.center.z);
            let center = mat.apply([w_center.x, w_center.y]);
            let radius = (arc.radius.abs() * mat.scale_approx()).max(1e-4);
            let rot = mat.rotation_offset();
            let start_angle = normalize_angle(arc.start_angle + rot);
            let end_angle = normalize_angle(arc.end_angle + rot);
            doc.push_entity_raw(
                layer_id,
                color_override,
                Entity2DKind::Arc {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                },
            );
        }
        EntityType::LwPolyline(pl) => {
            let ocs = ocs_matrix(pl.normal);
            let mut pts: Vec<[f64; 2]> = Vec::new();
            let n = pl.vertices.len();
            let segs = if pl.is_closed { n } else { n.saturating_sub(1) };
            for i in 0..segs {
                let v0 = &pl.vertices[i];
                let v1 = &pl.vertices[(i + 1) % n];
                let p0w = ocs_to_wcs(&ocs, v0.location.x, v0.location.y, pl.elevation);
                let p1w = ocs_to_wcs(&ocs, v1.location.x, v1.location.y, pl.elevation);
                let a = mat.apply([p0w.x, p0w.y]);
                let b = mat.apply([p1w.x, p1w.y]);
                if pts.is_empty() {
                    pts.push(a);
                }
                if v0.bulge.abs() > 1e-6 {
                    let arc_pts = sample_bulge_segment(a, b, v0.bulge, 12);
                    pts.extend_from_slice(&arc_pts[1..]);
                } else {
                    pts.push(b);
                }
            }
            if pl.is_closed && pts.len() >= 3 && dist2(pts[0], *pts.last().unwrap()) < 1e-6 {
                pts.pop();
            }
            if pts.len() >= 2 {
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Polyline {
                        points: pts,
                        closed: pl.is_closed,
                    },
                );
            }
        }
        EntityType::Polyline2D(pl) => {
            let pts: Vec<[f64; 2]> = pl
                .vertices
                .iter()
                .map(|v| mat.apply([v.location.x, v.location.y]))
                .collect();
            if pts.len() >= 2 {
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Polyline {
                        points: pts,
                        closed: pl.is_closed(),
                    },
                );
            }
        }
        EntityType::Polyline(pl) => {
            let pts: Vec<[f64; 2]> = pl
                .vertices
                .iter()
                .map(|v| mat.apply([v.location.x, v.location.y]))
                .collect();
            if pts.len() >= 2 {
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Polyline {
                        points: pts,
                        closed: pl.is_closed(),
                    },
                );
            }
        }
        EntityType::Polyline3D(pl) => {
            let pts: Vec<[f64; 2]> = pl
                .vertices
                .iter()
                .map(|v| mat.apply([v.position.x, v.position.y]))
                .collect();
            if pts.len() >= 2 {
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Polyline {
                        points: pts,
                        closed: pl.is_closed(),
                    },
                );
            }
        }
        EntityType::Ellipse(ell) => {
            let maj = ell.major_axis;
            let a = (maj.x * maj.x + maj.y * maj.y).sqrt();
            if a > 1e-7 {
                let b = a * ell.minor_axis_ratio.abs();
                let rot = maj.y.atan2(maj.x);
                let mut sweep = ell.end_parameter - ell.start_parameter;
                if sweep <= 1e-6 {
                    sweep += TAU;
                }
                let is_closed = (sweep - TAU).abs() < 1e-3;
                let segs = 36usize;
                let mut pts = Vec::with_capacity(segs + 1);
                let count = if is_closed { segs } else { segs + 1 };
                for i in 0..count {
                    let t = ell.start_parameter + sweep * (i as f64) / (segs as f64);
                    let lx = a * t.cos();
                    let ly = b * t.sin();
                    let wx = ell.center.x + lx * rot.cos() - ly * rot.sin();
                    let wy = ell.center.y + lx * rot.sin() + ly * rot.cos();
                    pts.push(mat.apply([wx, wy]));
                }
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Polyline {
                        points: pts,
                        closed: is_closed,
                    },
                );
            }
        }
        EntityType::Spline(sp) => {
            let src_pts: Vec<[f64; 2]> = if !sp.fit_points.is_empty() {
                sp.fit_points
                    .iter()
                    .map(|p| mat.apply([p.x, p.y]))
                    .collect()
            } else {
                sp.control_points
                    .iter()
                    .map(|p| mat.apply([p.x, p.y]))
                    .collect()
            };
            if src_pts.len() >= 2 {
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Polyline {
                        points: src_pts,
                        closed: sp.flags.closed,
                    },
                );
            }
        }
        EntityType::Text(t) => {
            let cleaned = clean_cad_text(&t.value);
            if !cleaned.is_empty() {
                let pos = mat.apply([t.insertion_point.x, t.insertion_point.y]);
                let height = (t.height * mat.scale_approx()).max(1.0);
                let rotation = normalize_angle(t.rotation + mat.rotation_offset());
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Text {
                        pos,
                        content: cleaned,
                        height,
                        rotation,
                    },
                );
            }
        }
        EntityType::MText(m) => {
            let cleaned = clean_cad_text(&m.value);
            if !cleaned.is_empty() {
                let pos = mat.apply([m.insertion_point.x, m.insertion_point.y]);
                let height = (m.height * mat.scale_approx()).max(1.0);
                let base_rot = m
                    .dwg_x_direction
                    .map(|d| d.y.atan2(d.x))
                    .unwrap_or(m.rotation);
                let rotation = normalize_angle(base_rot + mat.rotation_offset());
                doc.push_entity_raw(
                    layer_id,
                    color_override,
                    Entity2DKind::Text {
                        pos,
                        content: cleaned,
                        height,
                        rotation,
                    },
                );
            }
        }
        EntityType::Dimension(dim) => {
            match dim.as_ref() {
                Dimension::Linear(d) => {
                    let p1 = mat.apply([d.first_point.x, d.first_point.y]);
                    let p2 = mat.apply([d.second_point.x, d.second_point.y]);
                    let dpos = mat.apply([d.definition_point.x, d.definition_point.y]);
                    let override_text = {
                        let t = clean_cad_text(&d.base.text);
                        if t.is_empty() || t == "<>" {
                            None
                        } else {
                            Some(t)
                        }
                    };
                    doc.push_entity_raw(
                        layer_id,
                        color_override,
                        Entity2DKind::LinearDim {
                            p1,
                            p2,
                            dim_line_pos: dpos,
                            override_text,
                        },
                    );
                }
                Dimension::Aligned(d) => {
                    let p1 = mat.apply([d.first_point.x, d.first_point.y]);
                    let p2 = mat.apply([d.second_point.x, d.second_point.y]);
                    let dpos = mat.apply([d.definition_point.x, d.definition_point.y]);
                    let override_text = {
                        let t = clean_cad_text(&d.base.text);
                        if t.is_empty() || t == "<>" {
                            None
                        } else {
                            Some(t)
                        }
                    };
                    doc.push_entity_raw(
                        layer_id,
                        color_override,
                        Entity2DKind::LinearDim {
                            p1,
                            p2,
                            dim_line_pos: dpos,
                            override_text,
                        },
                    );
                }
                _ => {
                    // 其他类型标注尝试展开其匿名块几何
                    let bname = &dim.base().block_name;
                    if !bname.is_empty() {
                        for child in cad.entities_in_block(bname) {
                            ingest_entity(
                                cad,
                                child,
                                mat,
                                layer_id,
                                color_override,
                                code_page,
                                layer_map,
                                doc,
                                depth + 1,
                            );
                        }
                    }
                }
            }
        }
        EntityType::Insert(ins) => {
            if let Some(blk) = cad.block_records.get(&ins.block_name) {
                let base_pt = cad
                    .get_entity(blk.block_entity_handle)
                    .and_then(|e| match e {
                        EntityType::Block(b) => Some(b.base_point),
                        _ => None,
                    })
                    .unwrap_or(blk.base_point);
                let child_m = mat.mul(&Mat2D::from_insert(
                    ins.insert_point.x,
                    ins.insert_point.y,
                    ins.x_scale(),
                    ins.y_scale(),
                    ins.rotation,
                    base_pt.x,
                    base_pt.y,
                ));
                for child in cad.entities_in_block(&ins.block_name) {
                    ingest_entity(
                        cad,
                        child,
                        &child_m,
                        layer_id,
                        color_override,
                        code_page,
                        layer_map,
                        doc,
                        depth + 1,
                    );
                }
            }
        }
        EntityType::Unknown(u) => {
            if let Some(ref gd) = u.common.graphic_data {
                ingest_proxy_graphics(gd, mat, layer_id, color_override, code_page, doc);
            }
        }
        EntityType::Extended(ex) => {
            if let Some(ref gd) = ex.common.graphic_data {
                ingest_proxy_graphics(gd, mat, layer_id, color_override, code_page, doc);
            }
        }
        _ => {
            if let Some(ref gd) = common.graphic_data {
                ingest_proxy_graphics(gd, mat, layer_id, color_override, code_page, doc);
            }
        }
    }
}

/// 将第三方 CAD 插件（中望/天正/浩辰/AutoCAD Mechanical）Proxy Graphics 代理元文件解码为可编辑 2D 实体。
fn ingest_proxy_graphics(
    data: &[u8],
    mat: &Mat2D,
    base_layer: u32,
    base_color: Option<[u8; 4]>,
    code_page: &str,
    doc: &mut Doc2D,
) {
    let records = decode_proxy_records(data);
    if records.is_empty() {
        return;
    }
    let mut stack = Mat4Stack::new();
    let mut cur_color = base_color;
    let to_2d = |s: &Mat4Stack, p: Vector3| -> [f64; 2] {
        let p3 = s.transform_point(p);
        mat.apply([p3.x, p3.y])
    };

    for rec in records {
        match rec {
            CheckedProxyGraphicRecord::UnicodeText(t) => {
                let cleaned = clean_cad_text(&t.text);
                if !cleaned.is_empty() {
                    let pos = to_2d(&stack, t.position);
                    let dir = stack.transform_dir(t.direction);
                    let rot = normalize_angle(dir.y.atan2(dir.x) + mat.rotation_offset());
                    let height = (t.height.abs() * stack.scale_approx() * mat.scale_approx()).max(1.0);
                    doc.push_entity_raw(
                        base_layer,
                        cur_color,
                        Entity2DKind::Text {
                            pos,
                            content: cleaned,
                            height,
                            rotation: rot,
                        },
                    );
                }
            }
            CheckedProxyGraphicRecord::Command(cmd) => match cmd {
                ProxyGraphicCommand::PushTransform(m) => stack.push(m),
                ProxyGraphicCommand::PopTransform => stack.pop(),
                ProxyGraphicCommand::ColorIndex(aci) => {
                    cur_color = match aci {
                        1..=255 => Some(color_to_rgba(Color::Index(aci as u8))),
                        _ => base_color,
                    };
                }
                ProxyGraphicCommand::EncodedColor(raw) => {
                    let c = decode_encoded_color(raw);
                    cur_color = match c {
                        Color::ByLayer | Color::ByBlock | Color::None => base_color,
                        other => Some(color_to_rgba(other)),
                    };
                }
                ProxyGraphicCommand::Polyline(pts) => {
                    let pts2d: Vec<[f64; 2]> = pts.into_iter().map(|p| to_2d(&stack, p)).collect();
                    if pts2d.len() == 2 {
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Line {
                                p0: pts2d[0],
                                p1: pts2d[1],
                            },
                        );
                    } else if pts2d.len() >= 3 {
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Polyline {
                                points: pts2d,
                                closed: false,
                            },
                        );
                    }
                }
                ProxyGraphicCommand::PolylineWithNormal { vertices, .. } => {
                    let pts2d: Vec<[f64; 2]> =
                        vertices.into_iter().map(|p| to_2d(&stack, p)).collect();
                    if pts2d.len() >= 2 {
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Polyline {
                                points: pts2d,
                                closed: false,
                            },
                        );
                    }
                }
                ProxyGraphicCommand::Polygon(pts) => {
                    let pts2d: Vec<[f64; 2]> = pts.into_iter().map(|p| to_2d(&stack, p)).collect();
                    if pts2d.len() >= 3 {
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Polyline {
                                points: pts2d,
                                closed: true,
                            },
                        );
                    }
                }
                ProxyGraphicCommand::Circle { center, radius, .. } => {
                    let c2d = to_2d(&stack, center);
                    let r = (radius.abs() * stack.scale_approx() * mat.scale_approx()).max(1e-4);
                    doc.push_entity_raw(
                        base_layer,
                        cur_color,
                        Entity2DKind::Circle {
                            center: c2d,
                            radius: r,
                        },
                    );
                }
                ProxyGraphicCommand::Circle3([p0, p1, p2]) => {
                    if let Some((center, radius, _)) = solve_circle_3pts(p0, p1, p2) {
                        let c2d = to_2d(&stack, center);
                        let r = (radius.abs() * stack.scale_approx() * mat.scale_approx()).max(1e-4);
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Circle {
                                center: c2d,
                                radius: r,
                            },
                        );
                    }
                }
                ProxyGraphicCommand::CircularArc {
                    center,
                    radius,
                    normal,
                    start_direction,
                    sweep_angle,
                    arc_type,
                } => {
                    let pts3d = sample_arc_3d(center, radius, normal, start_direction, sweep_angle, 24);
                    if pts3d.len() >= 2 {
                        let mut pts2d: Vec<[f64; 2]> =
                            pts3d.into_iter().map(|p| to_2d(&stack, p)).collect();
                        if arc_type == 1 {
                            pts2d.push(to_2d(&stack, center));
                        }
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Polyline {
                                points: pts2d,
                                closed: arc_type == 1 || arc_type == 2,
                            },
                        );
                    }
                }
                ProxyGraphicCommand::CircularArc3 {
                    points: [start, mid, end],
                    arc_type,
                } => {
                    if let Some((c, r, n, sd, sw)) = solve_arc_3pts(start, mid, end) {
                        let pts3d = sample_arc_3d(c, r, n, sd, sw, 24);
                        if pts3d.len() >= 2 {
                            let mut pts2d: Vec<[f64; 2]> =
                                pts3d.into_iter().map(|p| to_2d(&stack, p)).collect();
                            if arc_type == 1 {
                                pts2d.push(to_2d(&stack, c));
                            }
                            doc.push_entity_raw(
                                base_layer,
                                cur_color,
                                Entity2DKind::Polyline {
                                    points: pts2d,
                                    closed: arc_type == 1 || arc_type == 2,
                                },
                            );
                        }
                    }
                }
                ProxyGraphicCommand::LegacyText(t) => {
                    let decoded = decode_codepage_bytes(&t.text, code_page);
                    let cleaned = clean_cad_text(&decoded);
                    if !cleaned.is_empty() {
                        let pos = to_2d(&stack, t.position);
                        let dir = stack.transform_dir(t.direction);
                        let rot = normalize_angle(dir.y.atan2(dir.x) + mat.rotation_offset());
                        let height =
                            (t.height.abs() * stack.scale_approx() * mat.scale_approx()).max(1.0);
                        doc.push_entity_raw(
                            base_layer,
                            cur_color,
                            Entity2DKind::Text {
                                pos,
                                content: cleaned,
                                height,
                                rotation: rot,
                            },
                        );
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// 将 `Doc2D` 转换为规范的 `acadrust::CadDocument`，供标准 DXF / DWG 导出共用。
pub fn doc_to_acadrust(doc: &Doc2D) -> CadDocument {
    let mut cad = CadDocument::new();

    // 1. 注册标准线型（DASHED / CENTER / DOT）
    for (name, desc, elems) in [
        (
            "DASHED",
            "Dashed __ __ __",
            vec![LineTypeElement::dash(6.0), LineTypeElement::space(3.0)],
        ),
        (
            "CENTER",
            "Center ____ _ ____ _",
            vec![
                LineTypeElement::dash(12.0),
                LineTypeElement::space(2.0),
                LineTypeElement::dash(2.0),
                LineTypeElement::space(2.0),
            ],
        ),
        (
            "DOT",
            "Dot . . .",
            vec![LineTypeElement::dot(), LineTypeElement::space(2.5)],
        ),
    ] {
        if cad.line_types.get(name).is_none() {
            let mut lt = LineType::new(name);
            lt.description = desc.to_string();
            lt.elements = elems;
            let _ = cad.line_types.add(lt);
        }
    }

    // 2. 写入全部图层
    for l in &doc.layers {
        let mut layer = Layer::new(&l.name);
        layer.color = Color::Rgb {
            r: l.color[0],
            g: l.color[1],
            b: l.color[2],
        };
        layer.flags.off = !l.visible;
        layer.flags.locked = l.locked;
        layer.line_type = l.line_type.dxf_name().to_string();
        if cad.layers.get(&l.name).is_none() {
            let _ = cad.layers.add(layer);
        }
    }

    // 3. 写入全部 2D 图元
    for ent in &doc.entities {
        let layer_name = doc
            .layer_by_id(ent.layer_id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "0".to_string());
        let color = ent
            .color_override
            .map(|c| Color::Rgb {
                r: c[0],
                g: c[1],
                b: c[2],
            })
            .unwrap_or(Color::ByLayer);

        match &ent.kind {
            Entity2DKind::Line { p0, p1 } => {
                let mut l = CadLine::from_coords(p0[0], p0[1], 0.0, p1[0], p1[1], 0.0);
                l.common.layer = layer_name;
                l.common.color = color;
                let _ = cad.add_entity(EntityType::Line(l));
            }
            Entity2DKind::Circle { center, radius } => {
                let mut c = CadCircle::from_coords(center[0], center[1], 0.0, *radius);
                c.common.layer = layer_name;
                c.common.color = color;
                let _ = cad.add_entity(EntityType::Circle(c));
            }
            Entity2DKind::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                let mut a = CadArc::from_coords(
                    center[0],
                    center[1],
                    0.0,
                    *radius,
                    *start_angle,
                    *end_angle,
                );
                a.common.layer = layer_name;
                a.common.color = color;
                let _ = cad.add_entity(EntityType::Arc(a));
            }
            Entity2DKind::Polyline { points, closed } => {
                let mut pl = LwPolyline::new();
                pl.common.layer = layer_name;
                pl.common.color = color;
                pl.is_closed = *closed;
                for p in points {
                    pl.add_vertex(LwVertex::new(Vector2::new(p[0], p[1])));
                }
                let _ = cad.add_entity(EntityType::LwPolyline(pl));
            }
            Entity2DKind::Text {
                pos,
                content,
                height,
                rotation,
            } => {
                let mut t = CadText::new();
                t.common.layer = layer_name;
                t.common.color = color;
                t.value = content.clone();
                t.insertion_point = Vector3::new(pos[0], pos[1], 0.0);
                t.height = *height;
                t.rotation = *rotation;
                let _ = cad.add_entity(EntityType::Text(t));
            }
            Entity2DKind::LinearDim {
                p1,
                p2,
                dim_line_pos,
                override_text,
            } => {
                let (d1, d2, val) = linear_dim_geometry(*p1, *p2, *dim_line_pos);
                let is_vertical = (d2[0] - d1[0]).abs() < (d2[1] - d1[1]).abs();
                let mut dim = if is_vertical {
                    DimensionLinear::vertical(
                        Vector3::new(p1[0], p1[1], 0.0),
                        Vector3::new(p2[0], p2[1], 0.0),
                    )
                } else {
                    DimensionLinear::horizontal(
                        Vector3::new(p1[0], p1[1], 0.0),
                        Vector3::new(p2[0], p2[1], 0.0),
                    )
                };
                dim.definition_point = Vector3::new(dim_line_pos[0], dim_line_pos[1], 0.0);
                dim.base.definition_point = dim.definition_point;
                dim.base.text_middle_point =
                    Vector3::new(0.5 * (d1[0] + d2[0]), 0.5 * (d1[1] + d2[1]), 0.0);
                dim.base.actual_measurement = val;
                if let Some(ov) = override_text {
                    dim.base.text = ov.clone();
                }
                dim.base.common.layer = layer_name;
                dim.base.common.color = color;
                let _ = cad.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(dim))));
            }
        }
    }

    cad
}

/// 导出标准 DXF 文件（兼容 AutoCAD / 中望 / SolidWorks / Zen2D）。
pub fn export_dxf(doc: &Doc2D, path: &Path) -> Cad2dResult<()> {
    let cad = doc_to_acadrust(doc);
    DxfWriter::new(&cad)
        .write_to_file(path)
        .map_err(|e| Cad2dError::CadIo(format!("导出 DXF 失败: {e}")))?;
    Ok(())
}

/// 导出标准 DWG 二进制文件。
pub fn export_dwg(doc: &Doc2D, path: &Path) -> Cad2dResult<()> {
    let cad = doc_to_acadrust(doc);
    DwgWriter::write_to_file(path, &cad)
        .map_err(|e| Cad2dError::CadIo(format!("导出 DWG 失败: {e}")))?;
    Ok(())
}

// ───────────────────── 内部辅助函数 ─────────────────────

fn resolve_or_create_layer(
    name: &str,
    layer_map: &mut HashMap<String, u32>,
    doc: &mut Doc2D,
) -> u32 {
    let key = name.to_ascii_lowercase();
    if let Some(&id) = layer_map.get(&key) {
        return id;
    }
    let id = doc.ensure_layer(name, [226, 232, 240, 255], LineStyle::Solid);
    layer_map.insert(key, id);
    id
}

fn color_to_rgba(c: Color) -> [u8; 4] {
    match c {
        Color::Index(7) => [226, 232, 240, 255],
        other => {
            if let Some((r, g, b)) = other.rgb() {
                [r, g, b, 255]
            } else {
                [226, 232, 240, 255]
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

fn sample_bulge_segment(a: [f64; 2], b: [f64; 2], bulge: f64, segs: usize) -> Vec<[f64; 2]> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let chord = (dx * dx + dy * dy).sqrt();
    if chord < 1e-9 || bulge.abs() < 1e-7 {
        return vec![a, b];
    }
    let theta = 4.0 * bulge.atan();
    let sin_half = (theta * 0.5).sin();
    if sin_half.abs() < 1e-9 {
        return vec![a, b];
    }
    let r = (chord * 0.5) / sin_half.abs();
    let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
    let dist_center = r * (theta * 0.5).cos();
    let nx = -dy / chord;
    let ny = dx / chord;
    let sign = if bulge >= 0.0 { 1.0 } else { -1.0 };
    let center = [
        mid[0] + nx * dist_center * sign,
        mid[1] + ny * dist_center * sign,
    ];
    let a0 = (a[1] - center[1]).atan2(a[0] - center[0]);
    let steps = segs.max(4);
    let mut out = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let ang = a0 + theta * (i as f64) / (steps as f64);
        out.push([center[0] + r * ang.cos(), center[1] + r * ang.sin()]);
    }
    out
}
