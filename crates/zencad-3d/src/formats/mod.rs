pub mod gltf;
pub mod obj;
pub mod ply;
pub mod step_lite;
pub mod stl;
pub mod threemf;

use std::path::Path;

use crate::occt_ffi::try_load_with_occt;
use crate::scene::SceneDocument;
use crate::{Cad3dError, Cad3dResult};

/// 统一加载任意受支持的 3D CAD / 网格格式（STEP / IGES / BREP / STL / OBJ / PLY / 3MF / glTF / GLB）
pub fn load_3d_file(path: &Path) -> Cad3dResult<SceneDocument> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "stl" => stl::load_stl(path),
        "obj" => obj::load_obj(path),
        "ply" => ply::load_ply(path),
        "3mf" => threemf::load_3mf(path),
        "gltf" | "glb" => gltf::load_gltf(path),
        "step" | "stp" => {
            if let Some(res) = try_load_with_occt(path, 0.1, 0.35) {
                if let Ok(doc) = res {
                    return Ok(doc);
                }
            }
            step_lite::load_step_lite(path)
        }
        "iges" | "igs" | "brep" => {
            if let Some(res) = try_load_with_occt(path, 0.1, 0.35) {
                res
            } else {
                Err(Cad3dError::UnsupportedFormat(format!(
                    ".{ext} 需要放置 zencad_occt 动态内核（见 native/occt-kernel）"
                )))
            }
        }
        other => Err(Cad3dError::UnsupportedFormat(other.to_string())),
    }
}
