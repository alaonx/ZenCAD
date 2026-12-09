//! ZenCAD 3D 参数化实体建模、双核 B-Rep/网格求解、STEP AP214 双向兼容与三视图工程投影引擎。

pub mod bvh;
pub mod export;
pub mod formats;
pub mod geometry;
pub mod measure;
pub mod model;
pub mod occt_ffi;
pub mod projection;
pub mod scene;

use thiserror::Error;

pub use bvh::{PickHit, Ray, ScenePicker, SnapKind};
pub use export::{ExportFormat3D, export_scene, export_step};
pub use formats::load_3d_file;
pub use formats::step_lite::{decode_step_string, encode_step_string, load_step_lite};
pub use measure::{PairMeasurement, SingleElementInfo, inspect_single_hit, measure_pair_hits};
pub use model::{BoolKind, Doc3D, Feature3D, Feature3DKind, Transform3D};
pub use occt_ffi::{OcctKernelStatus, occt_kernel_status};
pub use projection::project_scene_to_doc2d;
pub use scene::{
    Aabb, AnalyticSurface, AssemblyNode, EdgeKind, EdgePolyline, FaceSpan, MATERIAL_PRESETS,
    MassProperties, MaterialPreset, ParseBackend, PartMesh, SceneDocument, estimate_weight_grams,
};

#[derive(Debug, Error)]
pub enum Cad3dError {
    #[error("文件 I/O 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("不支持的 3D 格式: {0}")]
    UnsupportedFormat(String),
    #[error("3D 解析失败: {0}")]
    Parse(String),
    #[error("场景中没有可导出的可见几何体")]
    EmptyScene,
}

pub type Cad3dResult<T> = Result<T, Cad3dError>;

/// 将参数化 3D 文档编译重建为渲染与测量场景（便捷顶层函数）。
pub fn rebuild_scene(doc: &Doc3D) -> SceneDocument {
    doc.rebuild_scene()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use zencad_2d::Doc2D;

    use super::*;

    #[test]
    fn test_primitives_volume_and_watertightness() {
        let mut doc = Doc3D::new("基本体素验证");
        doc.add_feature(
            "方块",
            None,
            Transform3D::default(),
            Feature3DKind::Box {
                width: 40.0,
                depth: 30.0,
                height: 20.0,
                chamfer: 0.0,
            },
        );
        doc.add_feature(
            "圆柱",
            None,
            Transform3D {
                translate: [60.0, 0.0, 0.0],
                ..Default::default()
            },
            Feature3DKind::Cylinder {
                radius: 15.0,
                height: 50.0,
                segments: 64,
            },
        );
        doc.add_feature(
            "球体",
            None,
            Transform3D {
                translate: [-60.0, 0.0, 0.0],
                ..Default::default()
            },
            Feature3DKind::Sphere {
                radius: 12.0,
                segments: 48,
            },
        );

        let scene = doc.rebuild_scene();
        assert_eq!(scene.parts.len(), 3);
        // 方块精确体积 40*30*20 = 24000
        assert!(scene.parts[0].mass.is_solid_volume);
        assert!((scene.parts[0].mass.volume_mm3 - 24_000.0).abs() < 1.0);
        // 圆柱精确体积 π*15^2*50 ≈ 35342.9
        let cyl_expected = PI * 15.0 * 15.0 * 50.0;
        assert!(scene.parts[1].mass.is_solid_volume);
        assert!(
            ((scene.parts[1].mass.volume_mm3 - cyl_expected) / cyl_expected).abs() < 0.015
        );
        // 球体精确体积 4/3 * π * 12^3 ≈ 7238.2
        let sph_expected = (4.0 / 3.0) * PI * 12.0_f64.powi(3);
        assert!(scene.parts[2].mass.is_solid_volume);
        assert!(
            ((scene.parts[2].mass.volume_mm3 - sph_expected) / sph_expected).abs() < 0.02
        );
    }

    #[test]
    fn test_2d_flange_extrude_volume_accuracy_within_1_5_percent() {
        let flange_2d = Doc2D::demo_flange();
        let mut doc3d = Doc3D::new("法兰拉伸测试");
        let depth = 16.0;
        let ids = doc3d.extrude_from_doc2d(&flange_2d, depth, 0.0);
        assert_eq!(ids.len(), 1);

        let scene = doc3d.rebuild_scene();
        assert_eq!(scene.parts.len(), 1);
        let mass = scene.parts[0].mass;
        assert!(mass.is_solid_volume, "带孔拉伸体必须是严格闭合流形实体");

        // 理论净截面积 = 120*120 - 4*(0.5*12*12) - π*19^2 - 4*π*6^2
        let outer_area = 120.0 * 120.0 - 2.0 * 12.0 * 12.0;
        let holes_area = PI * 19.0 * 19.0 + 4.0 * PI * 6.0 * 6.0;
        let expected_vol = (outer_area - holes_area) * depth;
        let rel_err = ((mass.volume_mm3 - expected_vol) / expected_vol).abs();
        assert!(
            rel_err < 0.015,
            "带孔法兰拉伸体积误差超标: 实测={:.1}, 理论={:.1}, 相对误差={:.3}%",
            mass.volume_mm3,
            expected_vol,
            rel_err * 100.0
        );
    }

    #[test]
    fn test_boolean_subtract_transform_and_undo_redo() {
        let mut doc = Doc3D::new("布尔与撤销测试");
        let block_id = doc.add_feature(
            "基板",
            None,
            Transform3D::default(),
            Feature3DKind::Box {
                width: 80.0,
                depth: 80.0,
                height: 20.0,
                chamfer: 0.0,
            },
        );
        let hole_id = doc.add_feature(
            "通孔刀具",
            None,
            Transform3D::default(),
            Feature3DKind::Cylinder {
                radius: 15.0,
                height: 30.0,
                segments: 48,
            },
        );
        let _bool_id = doc.add_feature(
            "带孔基板",
            None,
            Transform3D::default(),
            Feature3DKind::BooleanOp {
                op: BoolKind::Subtract,
                target_id: block_id,
                tool_id: hole_id,
            },
        );

        let scene = doc.rebuild_scene();
        assert_eq!(scene.parts.len(), 1, "源实体应被布尔特征消费，场景仅留结果体");
        let expected_vol = (80.0 * 80.0 - PI * 15.0 * 15.0) * 20.0;
        let actual_vol = scene.parts[0].mass.volume_mm3;
        assert!(scene.parts[0].mass.is_solid_volume);
        assert!(
            ((actual_vol - expected_vol) / expected_vol).abs() < 0.015,
            "布尔切除通孔体积异常: actual={actual_vol}, expected={expected_vol}"
        );

        // Undo 撤销布尔操作，恢复为 2 个独立体
        assert!(doc.undo());
        assert_eq!(doc.rebuild_scene().parts.len(), 2);
        // Redo 重做布尔操作
        assert!(doc.redo());
        assert_eq!(doc.rebuild_scene().parts.len(), 1);
    }

    #[test]
    fn test_step_ap214_export_and_reimport_with_chinese_x2_decoding() {
        // 1. 验证 \X2\ 中文编解码无损
        assert_eq!(decode_step_string(r"\X2\8F74627F7AEF76D6\X0\"), "轴承端盖");
        let encoded = encode_step_string("轴承端盖_Ø38");
        assert!(encoded.contains(r"\X2\"));
        assert_eq!(decode_step_string(&encoded), "轴承端盖_Ø38");

        // 2. 纯 Rust 导出真实 STEP AP214 再用 step_lite 读回往返验证
        let mut doc = Doc3D::new("中文STEP往返");
        doc.add_feature(
            "定位块_核心件",
            Some([0.35, 0.62, 0.90, 1.0]),
            Transform3D::default(),
            Feature3DKind::Box {
                width: 50.0,
                depth: 40.0,
                height: 25.0,
                chamfer: 0.0,
            },
        );
        let scene = doc.rebuild_scene();
        let tmp = std::env::temp_dir().join("zencad_3d_roundtrip.step");
        export_step(&scene, &tmp).expect("STEP 导出失败");

        let reloaded = load_step_lite(&tmp).expect("STEP 重新导入失败");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(reloaded.parts.len(), 1);
        assert_eq!(reloaded.parts[0].name, "定位块_核心件");
        assert!(reloaded.parts[0].mass.is_solid_volume);
        assert!(
            (reloaded.parts[0].mass.volume_mm3 - 50_000.0).abs() < 10.0,
            "STEP 往返后体积应精确保持 50000 mm³，实际 {}",
            reloaded.parts[0].mass.volume_mm3
        );
    }

    #[test]
    fn test_export_and_reload_stl_obj_3mf_glb() {
        let doc = Doc3D::demo_mechanical_part();
        let scene = doc.rebuild_scene();
        let tmp = std::env::temp_dir().join("zencad_3d_formats_test");
        let _ = std::fs::create_dir_all(&tmp);

        for (fmt, fname) in [
            (ExportFormat3D::StlBinary, "part.stl"),
            (ExportFormat3D::Obj, "part.obj"),
            (ExportFormat3D::ThreeMf, "part.3mf"),
            (ExportFormat3D::Glb, "part.glb"),
        ] {
            let p = tmp.join(fname);
            export_scene(&scene, &p, fmt).expect("3D 格式导出失败");
            let reloaded = load_3d_file(&p).expect("重新加载导出 3D 文件失败");
            assert!(
                reloaded.total_triangles() >= 100,
                "{fname} 重新加载三角形数异常"
            );
        }
    }

    #[test]
    fn test_project_3d_to_2d_three_views() {
        let doc = Doc3D::demo_mechanical_part();
        let scene = doc.rebuild_scene();
        let projected = project_scene_to_doc2d(&scene);

        let line_count = projected
            .entities
            .iter()
            .filter(|e| matches!(e.kind, zencad_2d::Entity2DKind::Line { .. }))
            .count();
        let dim_count = projected
            .entities
            .iter()
            .filter(|e| matches!(e.kind, zencad_2d::Entity2DKind::LinearDim { .. }))
            .count();
        let text_count = projected
            .entities
            .iter()
            .filter(|e| matches!(e.kind, zencad_2d::Entity2DKind::Text { .. }))
            .count();

        assert!(line_count >= 30, "三视图应输出丰富的有效投影轮廓线，当前仅 {line_count}");
        assert_eq!(dim_count, 3, "应自动生成 L / W / H 三向尺寸标注");
        assert_eq!(text_count, 3, "应自动生成主视图/俯视图/左视图标题");
    }
}
