//! `.zencad` 2D + 3D 联合工程文件读写（无 BOM UTF-8 JSON 格式）。

use std::path::Path;

use serde::{Deserialize, Serialize};
use zencad_2d::Doc2D;
use zencad_3d::Doc3D;

pub const PROJECT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZenCadProject {
    pub schema_version: u32,
    pub name: String,
    pub doc_2d: Doc2D,
    pub doc_3d: Doc3D,
}

impl ZenCadProject {
    pub fn demo() -> Self {
        Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            name: "机械法兰轴承座".to_string(),
            doc_2d: Doc2D::demo_flange(),
            doc_3d: Doc3D::demo_mechanical_part(),
        }
    }

    pub fn blank() -> Self {
        Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            name: "新建 ZenCAD 工程".to_string(),
            doc_2d: Doc2D::new("新建 2D 图纸"),
            doc_3d: Doc3D::new("新建 3D 实体"),
        }
    }

    /// 序列化为无 BOM UTF-8 格式化 JSON 并写入磁盘
    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("工程序列化失败: {e}"))?;
        std::fs::write(path, json.as_bytes()).map_err(|e| format!("写入文件失败: {e}"))
    }

    /// 从磁盘读取 `.zencad` 工程文件（兼容跳过可选 UTF-8 BOM）
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
        let slice = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
        serde_json::from_slice(slice).map_err(|e| format!("解析 .zencad 工程失败: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zencad_project_json_roundtrip() {
        let orig = ZenCadProject::demo();
        let tmp = std::env::temp_dir().join("zencad_project_roundtrip.zencad");
        orig.save_to_path(&tmp).expect("保存 .zencad 失败");

        let raw = std::fs::read(&tmp).unwrap();
        assert!(!raw.starts_with(&[0xEF, 0xBB, 0xBF]), "JSON 文件必须为无 BOM UTF-8");

        let loaded = ZenCadProject::load_from_path(&tmp).expect("加载 .zencad 失败");
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(loaded.schema_version, PROJECT_SCHEMA_VERSION);
        assert_eq!(loaded.name, orig.name);
        assert_eq!(loaded.doc_2d.layers.len(), orig.doc_2d.layers.len());
        assert_eq!(loaded.doc_2d.entities.len(), orig.doc_2d.entities.len());
        assert_eq!(loaded.doc_3d.features.len(), orig.doc_3d.features.len());
        assert_eq!(loaded.doc_2d.entities, orig.doc_2d.entities);

        // 逐特征核验 3D 元数据与几何坐标误差 < 1e-12（容忍十进制 JSON 末位 1 ULP 舍入）
        for (a, b) in loaded.doc_3d.features.iter().zip(orig.doc_3d.features.iter()) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.name, b.name);
            assert_eq!(a.visible, b.visible);
            assert_eq!(a.color, b.color);
            assert_eq!(a.transform, b.transform);
            match (&a.kind, &b.kind) {
                (
                    zencad_3d::Feature3DKind::Extrude2D {
                        outer: oa,
                        holes: ha,
                        depth: da,
                        bevel: ba,
                    },
                    zencad_3d::Feature3DKind::Extrude2D {
                        outer: ob,
                        holes: hb,
                        depth: db,
                        bevel: bb,
                    },
                ) => {
                    assert!((da - db).abs() < 1e-12);
                    assert!((ba - bb).abs() < 1e-12);
                    assert_eq!(oa.len(), ob.len());
                    for (pa, pb) in oa.iter().zip(ob.iter()) {
                        assert!((pa[0] - pb[0]).abs() < 1e-12 && (pa[1] - pb[1]).abs() < 1e-12);
                    }
                    assert_eq!(ha.len(), hb.len());
                    for (la, lb) in ha.iter().zip(hb.iter()) {
                        assert_eq!(la.len(), lb.len());
                        for (pa, pb) in la.iter().zip(lb.iter()) {
                            assert!((pa[0] - pb[0]).abs() < 1e-12 && (pa[1] - pb[1]).abs() < 1e-12);
                        }
                    }
                }
                (ka, kb) => assert_eq!(ka, kb),
            }
        }

        // 重建 3D 场景验证物理体积往返无损
        let s1 = zencad_3d::rebuild_scene(&orig.doc_3d);
        let s2 = zencad_3d::rebuild_scene(&loaded.doc_3d);
        let v1: f64 = s1.parts.iter().map(|p| p.mass.volume_mm3).sum();
        let v2: f64 = s2.parts.iter().map(|p| p.mass.volume_mm3).sum();
        assert!(
            (v1 - v2).abs() < 1e-6,
            "3D 重建体积应无损一致: {} vs {}",
            v1,
            v2
        );
    }
}
