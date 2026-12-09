//! ZenCAD 2D 可创建、可编辑、全兼容工程绘图引擎。

pub mod cad_io;
pub mod model;
pub mod mtext;
pub mod pdf;
pub mod proxy;

use thiserror::Error;

pub use cad_io::{convert_acadrust_to_doc2d, doc_to_acadrust, export_dwg, export_dxf, import_cad_file};
pub use model::{
    ClosedProfile2D, Doc2D, Entity2D, Entity2DKind, Layer2D, LineStyle, SnapKind2D, SnapResult2D,
    arc_sweep_ccw, dist2, linear_dim_geometry, normalize_angle, point_in_polygon,
    sample_arc_points, signed_polygon_area,
};
pub use mtext::clean_cad_text;
pub use pdf::{PdfExportOptions, export_pdf};

#[derive(Debug, Error)]
pub enum Cad2dError {
    #[error("不支持的 2D 文件格式: {0}")]
    UnsupportedFormat(String),
    #[error("CAD 文件读写失败: {0}")]
    CadIo(String),
    #[error("文件 I/O 错误: {0}")]
    Io(#[from] std::io::Error),
}

pub type Cad2dResult<T> = Result<T, Cad2dError>;

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use acadrust::entities::{
        CheckedProxyGraphicRecord, CheckedProxyGraphics, ProxyGraphicCommand, ProxyLegacyText,
        ProxyUnicodeText, UnknownEntity,
    };
    use acadrust::tables::LineTypeElement;
    use acadrust::types::Vector3;
    use acadrust::{CadDocument, EntityType};

    use super::*;
    use crate::proxy::{classify_linetype, decode_codepage_bytes, decode_proxy_records};

    #[test]
    fn test_edit_move_copy_rotate_mirror_scale_and_undo_redo() {
        let mut doc = Doc2D::new("编辑测试");
        let l1 = doc.add_entity(
            1,
            Entity2DKind::Line {
                p0: [0.0, 0.0],
                p1: [100.0, 0.0],
            },
        );
        // 移动
        assert_eq!(doc.move_entities(&[l1], 10.0, 20.0), 1);
        assert_eq!(
            doc.get_entity(l1).unwrap().kind,
            Entity2DKind::Line {
                p0: [10.0, 20.0],
                p1: [110.0, 20.0]
            }
        );

        // 复制
        let copied = doc.copy_entities(&[l1], 0.0, 30.0);
        assert_eq!(copied.len(), 1);
        assert_eq!(doc.entities.len(), 2);

        // 旋转 90°
        doc.rotate_entities(&[l1], [10.0, 20.0], FRAC_PI_2);
        if let Entity2DKind::Line { p0, p1 } = doc.get_entity(l1).unwrap().kind {
            assert!((p0[0] - 10.0).abs() < 1e-6 && (p0[1] - 20.0).abs() < 1e-6);
            assert!((p1[0] - 10.0).abs() < 1e-6 && (p1[1] - 120.0).abs() < 1e-6);
        } else {
            panic!("应为直线");
        }

        // 镜像（保留原对象）
        let mirrored = doc.mirror_entities(&[l1], [0.0, 0.0], [0.0, 100.0], true);
        assert_eq!(mirrored.len(), 1);
        if let Entity2DKind::Line { p0, p1 } = doc.get_entity(mirrored[0]).unwrap().kind {
            assert!((p0[0] + 10.0).abs() < 1e-6 && (p1[0] + 10.0).abs() < 1e-6);
        }

        // 缩放 2 倍
        doc.scale_entities(&[mirrored[0]], [-10.0, 20.0], 2.0);
        if let Entity2DKind::Line { p0, p1 } = doc.get_entity(mirrored[0]).unwrap().kind {
            assert!((dist2(p0, p1) - 200.0).abs() < 1e-6);
        }

        // 连续 Undo / Redo
        assert!(doc.can_undo());
        assert!(doc.undo()); // 撤销缩放
        if let Entity2DKind::Line { p0, p1 } = doc.get_entity(mirrored[0]).unwrap().kind {
            assert!((dist2(p0, p1) - 100.0).abs() < 1e-6);
        }
        assert!(doc.can_redo());
        assert!(doc.redo()); // 重做缩放
        if let Entity2DKind::Line { p0, p1 } = doc.get_entity(mirrored[0]).unwrap().kind {
            assert!((dist2(p0, p1) - 200.0).abs() < 1e-6);
        }
    }

    #[test]
    fn test_offset_line_circle_and_closed_polyline() {
        let mut doc = Doc2D::new("偏移测试");
        let line_id = doc.add_entity(
            1,
            Entity2DKind::Line {
                p0: [0.0, 0.0],
                p1: [50.0, 0.0],
            },
        );
        let off_line = doc.offset_entity(line_id, 15.0, [25.0, 10.0]).unwrap();
        if let Entity2DKind::Line { p0, p1 } = doc.get_entity(off_line).unwrap().kind {
            assert!((p0[1] - 15.0).abs() < 1e-6 && (p1[1] - 15.0).abs() < 1e-6);
        }

        let cir_id = doc.add_entity(
            1,
            Entity2DKind::Circle {
                center: [0.0, 0.0],
                radius: 20.0,
            },
        );
        let off_out = doc.offset_entity(cir_id, 5.0, [40.0, 0.0]).unwrap();
        let off_in = doc.offset_entity(cir_id, 5.0, [5.0, 0.0]).unwrap();
        assert_eq!(
            doc.get_entity(off_out).unwrap().kind,
            Entity2DKind::Circle {
                center: [0.0, 0.0],
                radius: 25.0
            }
        );
        assert_eq!(
            doc.get_entity(off_in).unwrap().kind,
            Entity2DKind::Circle {
                center: [0.0, 0.0],
                radius: 15.0
            }
        );

        // 100x60 闭合矩形向内偏移 10 -> 应得 80x40 矩形（面积 3200）
        let rect_id = doc.add_entity(
            1,
            Entity2DKind::Polyline {
                points: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]],
                closed: true,
            },
        );
        let off_rect = doc.offset_entity(rect_id, 10.0, [50.0, 30.0]).unwrap();
        if let Entity2DKind::Polyline { ref points, closed } = doc.get_entity(off_rect).unwrap().kind {
            assert!(closed);
            let area = signed_polygon_area(points).abs();
            assert!((area - 3200.0).abs() < 1e-4, "偏移后矩形面积应为 3200, 实际 {area}");
        } else {
            panic!("应为闭合多段线");
        }
    }

    #[test]
    fn test_osnap_hit_test_and_box_select() {
        let mut doc = Doc2D::new("捕捉测试");
        let l1 = doc.add_entity(
            1,
            Entity2DKind::Line {
                p0: [0.0, 0.0],
                p1: [100.0, 0.0],
            },
        );
        let c1 = doc.add_entity(
            1,
            Entity2DKind::Circle {
                center: [200.0, 50.0],
                radius: 20.0,
            },
        );

        let snap_mid = doc.snap_point([49.2, 0.8], 3.0, Some(10.0)).unwrap();
        assert_eq!(snap_mid.kind, SnapKind2D::Midpoint);
        assert!((snap_mid.pos[0] - 50.0).abs() < 1e-6);

        let snap_center = doc.snap_point([200.5, 49.6], 3.0, Some(10.0)).unwrap();
        assert_eq!(snap_center.kind, SnapKind2D::Center);
        assert!((snap_center.pos[0] - 200.0).abs() < 1e-6);

        let snap_quad = doc.snap_point([220.4, 50.2], 3.0, None).unwrap();
        assert_eq!(snap_quad.kind, SnapKind2D::Quadrant);

        assert_eq!(doc.hit_test([25.0, 0.5], 2.0), Some(l1));
        assert_eq!(doc.hit_test([220.2, 50.0], 2.0), Some(c1));

        // 窗选仅选中完全包含的直线，框选交叉同时选中
        let win_sel = doc.box_select([-5.0, -5.0], [105.0, 5.0], false);
        assert_eq!(win_sel, vec![l1]);
        let cross_sel = doc.box_select([90.0, -10.0], [185.0, 60.0], true);
        assert_eq!(cross_sel.len(), 2);
    }

    #[test]
    fn test_extract_closed_profiles_outer_with_holes() {
        let flange = Doc2D::demo_flange();
        let profiles = flange.extract_closed_profiles();
        assert_eq!(profiles.len(), 1, "法兰盘应提取出 1 个主轮廓体");
        assert_eq!(profiles[0].holes.len(), 5, "应准确识别中心孔 + 4 个螺栓孔共 5 个内孔");
        assert!(signed_polygon_area(&profiles[0].outer) > 0.0, "外轮廓应归一化为逆时针");
        for h in &profiles[0].holes {
            assert!(signed_polygon_area(h) < 0.0, "内孔应归一化为顺时针");
        }
    }

    #[test]
    fn test_dxf_export_and_reimport_roundtrip() {
        let flange = Doc2D::demo_flange();
        let tmp = std::env::temp_dir().join("zencad_2d_roundtrip_test.dxf");
        export_dxf(&flange, &tmp).expect("DXF 导出失败");

        let reloaded = import_cad_file(&tmp).expect("DXF 重新导入失败");
        let _ = std::fs::remove_file(&tmp);

        assert!(
            reloaded.entities.len() >= flange.entities.len(),
            "DXF 往返实体数应完整保留"
        );
        let has_circle = reloaded
            .entities
            .iter()
            .any(|e| matches!(e.kind, Entity2DKind::Circle { radius, .. } if (radius - 19.0).abs() < 1e-4));
        assert!(has_circle, "DXF 往返后应精确保留 Ø38 中心孔");

        let profiles = reloaded.extract_closed_profiles();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].holes.len(), 5);
    }

    #[test]
    fn test_dwg_export_valid_header() {
        let flange = Doc2D::demo_flange();
        let tmp = std::env::temp_dir().join("zencad_2d_test.dwg");
        export_dwg(&flange, &tmp).expect("DWG 导出失败");
        let bytes = std::fs::read(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert!(bytes.len() > 256);
        assert!(bytes.starts_with(b"AC10"), "应生成合法的 AutoCAD DWG 魔数头");
    }

    #[test]
    fn test_proxy_graphics_decode_gbk_and_custom_linetype() {
        // 1. 自定义非标准名称虚线/中心线 elements 识别
        let custom_dash = vec![LineTypeElement::dash(5.0), LineTypeElement::space(2.5)];
        assert_eq!(classify_linetype("ZWM_CUSTOM_LT1", &custom_dash), LineStyle::Dashed);
        let custom_center = vec![
            LineTypeElement::dash(10.0),
            LineTypeElement::space(2.0),
            LineTypeElement::dash(1.5),
            LineTypeElement::space(2.0),
        ];
        assert_eq!(classify_linetype("自定义轴线", &custom_center), LineStyle::Center);

        // 2. Proxy Graphics 容错解码 + GBK 代码页文字转码
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode("焊缝剖面A-A");
        assert_eq!(decode_codepage_bytes(&gbk_bytes, "ANSI_936"), "焊缝剖面A-A");

        let pg = CheckedProxyGraphics {
            records: vec![
                CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::Circle {
                    center: Vector3::new(30.0, 40.0, 0.0),
                    radius: 8.5,
                    normal: Vector3::UNIT_Z,
                }),
                CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::LegacyText(Box::new(
                    ProxyLegacyText {
                        position: Vector3::new(10.0, 12.0, 0.0),
                        normal: Vector3::UNIT_Z,
                        direction: Vector3::UNIT_X,
                        text: gbk_bytes.to_vec(),
                        height: 5.0,
                        width_factor: 1.0,
                        oblique_angle: 0.0,
                        styling: None,
                    },
                ))),
                CheckedProxyGraphicRecord::UnicodeText(ProxyUnicodeText {
                    position: Vector3::new(5.0, 6.0, 0.0),
                    normal: Vector3::UNIT_Z,
                    direction: Vector3::UNIT_X,
                    height: 4.0,
                    width_factor: 1.0,
                    oblique_angle: 0.0,
                    text: "序号01".to_string(),
                }),
            ],
        };
        let mut raw = pg.encode_checked().unwrap();
        // 追加尾字节测试容错解码路径
        raw.extend_from_slice(&[0u8; 4]);
        assert_eq!(decode_proxy_records(&raw).len(), 3);

        let mut cad = CadDocument::new();
        cad.header.code_page = "ANSI_936".to_string();
        let mut unk = UnknownEntity::new("ZWM_WELD_PROXY");
        unk.common.graphic_data = Some(raw);
        let _ = cad.add_entity(EntityType::Unknown(unk));

        let doc = convert_acadrust_to_doc2d(&cad, "Proxy测试".to_string());
        assert!(doc.entities.iter().any(|e| matches!(
            &e.kind,
            Entity2DKind::Text { content, .. } if content == "焊缝剖面A-A"
        )));
        assert!(doc.entities.iter().any(|e| matches!(
            &e.kind,
            Entity2DKind::Circle { radius, .. } if (*radius - 8.5).abs() < 1e-6
        )));
    }

    #[test]
    fn test_vector_pdf_export() {
        let flange = Doc2D::demo_flange();
        let tmp = std::env::temp_dir().join("zencad_2d_test.pdf");
        let page_mm = export_pdf(&flange, &tmp, &PdfExportOptions::default(), None)
            .expect("PDF 导出失败");
        let bytes = std::fs::read(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert!(page_mm[0] > 100.0 && page_mm[1] > 50.0);
        assert!(bytes.starts_with(b"%PDF-"), "输出文件应为标准 PDF 头部");
        assert!(bytes.len() > 400);
    }

    #[test]
    fn test_mtext_clean_control_codes() {
        assert_eq!(
            clean_cad_text(r"{\fSimSun|b0|i0;直径%%c38%%p0.02\P倒角45%%d}"),
            "直径Ø38±0.02\n倒角45°"
        );
        assert_eq!(clean_cad_text(r"\A1;120\S+0.05^-0.02;"), "120+0.05/-0.02");
    }
}
