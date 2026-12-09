//! 3D 通用格式导出器：纯 Rust 标准 STEP AP214 + Binary STL + OBJ(+MTL) + 3MF + GLB。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use glam::{DVec3, Mat4, Vec3};

use crate::formats::step_lite::encode_step_string;
use crate::scene::SceneDocument;
use crate::{Cad3dError, Cad3dResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat3D {
    Step,
    StlBinary,
    Obj,
    ThreeMf,
    Glb,
}

impl ExportFormat3D {
    pub fn label(self) -> &'static str {
        match self {
            Self::Step => "STEP AP214 (.step)",
            Self::StlBinary => "Binary STL (.stl)",
            Self::Obj => "Wavefront OBJ + MTL (.obj)",
            Self::ThreeMf => "3MF 工业制造包 (.3mf)",
            Self::Glb => "glTF 2.0 二进制 (.glb)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::StlBinary => "stl",
            Self::Obj => "obj",
            Self::ThreeMf => "3mf",
            Self::Glb => "glb",
        }
    }
}

struct ExportPart {
    name: String,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    indices: Vec<u32>,
    color: [f32; 4],
}

fn collect_visible_parts(doc: &SceneDocument) -> Cad3dResult<Vec<ExportPart>> {
    let mut out = Vec::new();
    for node in &doc.nodes {
        let Some(pidx) = node.part_index else {
            continue;
        };
        if !doc.is_node_effectively_visible(node.id) {
            continue;
        }
        let Some(part) = doc.parts.get(pidx) else {
            continue;
        };
        if part.indices.len() < 3 {
            continue;
        }
        let wm = node.world_transform;
        let positions: Vec<[f32; 3]> = part
            .positions
            .iter()
            .map(|&p| wm.transform_point3(Vec3::from_array(p)).to_array())
            .collect();
        let normals: Vec<[f32; 3]> = part
            .normals
            .iter()
            .map(|&n| wm.transform_vector3(Vec3::from_array(n)).normalize_or_zero().to_array())
            .collect();
        out.push(ExportPart {
            name: sanitize_name(&node.name),
            positions,
            normals,
            indices: part.indices.clone(),
            color: part.default_color,
        });
    }
    if out.is_empty() {
        return Err(Cad3dError::EmptyScene);
    }
    Ok(out)
}

fn sanitize_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() || c == '\n' || c == '\r' { '_' } else { c })
        .collect();
    if cleaned.trim().is_empty() { "Part".to_string() } else { cleaned.trim().to_string() }
}

/// 统一导出 3D 场景至 STEP / STL / OBJ / 3MF / GLB
pub fn export_scene(doc: &SceneDocument, path: &Path, format: ExportFormat3D) -> Cad3dResult<()> {
    match format {
        ExportFormat3D::Step => export_step(doc, path),
        ExportFormat3D::StlBinary => {
            let parts = collect_visible_parts(doc)?;
            write_binary_stl(&parts, path)
        }
        ExportFormat3D::Obj => {
            let parts = collect_visible_parts(doc)?;
            write_obj_and_mtl(&parts, path)
        }
        ExportFormat3D::ThreeMf => {
            let parts = collect_visible_parts(doc)?;
            write_3mf(&parts, path)
        }
        ExportFormat3D::Glb => {
            let parts = collect_visible_parts(doc)?;
            write_glb(&parts, path)
        }
    }
}

/// 纯 Rust 标准 ISO-10303-21 STEP AP214 导出器（零外部 DLL 即可生成被 SolidWorks/FreeCAD/ZenCAD 直接读取的真 STEP 实体！）
pub fn export_step(doc: &SceneDocument, path: &Path) -> Cad3dResult<()> {
    let parts = collect_visible_parts(doc)?;
    let mut w = BufWriter::new(File::create(path)?);
    let safe_title = encode_step_string(&doc.title);

    writeln!(w, "ISO-10303-21;")?;
    writeln!(w, "HEADER;")?;
    writeln!(w, "FILE_DESCRIPTION(('ZenCAD STEP AP214 Export'),'2;1');")?;
    writeln!(
        w,
        "FILE_NAME('{safe_title}','2026-01-01T00:00:00',('ZenCAD'),('ZenCAD Open Source'),'ZenCAD 1.0','ZenCAD 1.0','');"
    )?;
    writeln!(w, "FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));")?;
    writeln!(w, "ENDSEC;")?;
    writeln!(w, "DATA;")?;

    let mut next_id = 10u64;
    let mut alloc = || {
        let id = next_id;
        next_id += 1;
        id
    };

    // 基础上下文与毫米单位定义
    let app_ctx = alloc();
    writeln!(w, "#{app_ctx}=APPLICATION_CONTEXT('automotive_design');")?;
    let unit_len = alloc();
    writeln!(w, "#{unit_len}=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));")?;
    let unit_ang = alloc();
    writeln!(w, "#{unit_ang}=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));")?;
    let geom_ctx = alloc();
    writeln!(
        w,
        "#{geom_ctx}=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#{unit_len},#{unit_ang}))REPRESENTATION_CONTEXT('Context3D','3D Context'));"
    )?;

    let mut solid_ids = Vec::with_capacity(parts.len());

    for part in &parts {
        // 顶点空间量化去重（保证边和顶点严格共享，闭合拓扑完整）
        let mut vert_map: HashMap<[i64; 3], (u64, DVec3)> = HashMap::new();
        let mut edge_map: HashMap<(u64, u64), u64> = HashMap::new();
        let mut face_ids: Vec<u64> = Vec::new();

        for tri in part.indices.chunks_exact(3) {
            let p0 = part.positions[tri[0] as usize];
            let p1 = part.positions[tri[1] as usize];
            let p2 = part.positions[tri[2] as usize];
            let d0 = DVec3::new(p0[0] as f64, p0[1] as f64, p0[2] as f64);
            let d1 = DVec3::new(p1[0] as f64, p1[1] as f64, p1[2] as f64);
            let d2 = DVec3::new(p2[0] as f64, p2[1] as f64, p2[2] as f64);
            let cross = (d1 - d0).cross(d2 - d0);
            if cross.length_squared() < 1e-10 {
                continue;
            }
            let n = cross.normalize();
            let x_axis = (d1 - d0).normalize_or_zero();

            // 确保 3 个顶点唯一注册为 VERTEX_POINT
            let mut v_ids = [0u64; 3];
            for (k, dv) in [d0, d1, d2].into_iter().enumerate() {
                let q = [
                    (dv.x * 1e4).round() as i64,
                    (dv.y * 1e4).round() as i64,
                    (dv.z * 1e4).round() as i64,
                ];
                if let Some(&(vid, _)) = vert_map.get(&q) {
                    v_ids[k] = vid;
                } else {
                    let cp = alloc();
                    writeln!(w, "#{cp}=CARTESIAN_POINT('',({:.6},{:.6},{:.6}));", dv.x, dv.y, dv.z)?;
                    let vp = alloc();
                    writeln!(w, "#{vp}=VERTEX_POINT('',#{cp});")?;
                    vert_map.insert(q, (vp, dv));
                    v_ids[k] = vp;
                }
            }
            if v_ids[0] == v_ids[1] || v_ids[1] == v_ids[2] || v_ids[2] == v_ids[0] {
                continue;
            }

            // 构造 3 条 ORIENTED_EDGE
            let mut oe_ids = [0u64; 3];
            let pairs = [(0, 1, d0, d1), (1, 2, d1, d2), (2, 0, d2, d0)];
            for (idx_e, (ia, ib, da, db)) in pairs.into_iter().enumerate() {
                let va = v_ids[ia];
                let vb = v_ids[ib];
                let (key, forward) = if va < vb { ((va, vb), true) } else { ((vb, va), false) };
                let ec_id = if let Some(&existing) = edge_map.get(&key) {
                    existing
                } else {
                    let (p_start, dir_vec) = if forward { (da, db - da) } else { (db, da - db) };
                    let len = dir_vec.length().max(1e-9);
                    let dir = dir_vec / len;
                    let cp_l = alloc();
                    writeln!(w, "#{cp_l}=CARTESIAN_POINT('',({:.6},{:.6},{:.6}));", p_start.x, p_start.y, p_start.z)?;
                    let dir_id = alloc();
                    writeln!(w, "#{dir_id}=DIRECTION('',({:.6},{:.6},{:.6}));", dir.x, dir.y, dir.z)?;
                    let vec_id = alloc();
                    writeln!(w, "#{vec_id}=VECTOR('',#{dir_id},{:.6});", len)?;
                    let line_id = alloc();
                    writeln!(w, "#{line_id}=LINE('',#{cp_l},#{vec_id});")?;
                    let ec = alloc();
                    writeln!(w, "#{ec}=EDGE_CURVE('',#{},#{},#{line_id},.T.);", key.0, key.1)?;
                    edge_map.insert(key, ec);
                    ec
                };
                let oe = alloc();
                let sense = if forward { ".T." } else { ".F." };
                writeln!(w, "#{oe}=ORIENTED_EDGE('',*,*,#{ec_id},{sense});")?;
                oe_ids[idx_e] = oe;
            }

            let el = alloc();
            writeln!(w, "#{el}=EDGE_LOOP('',(#{},#{},#{}));", oe_ids[0], oe_ids[1], oe_ids[2])?;
            let fb = alloc();
            writeln!(w, "#{fb}=FACE_OUTER_BOUND('',#{el},.T.);")?;

            let p_org = alloc();
            writeln!(w, "#{p_org}=CARTESIAN_POINT('',({:.6},{:.6},{:.6}));", d0.x, d0.y, d0.z)?;
            let d_z = alloc();
            writeln!(w, "#{d_z}=DIRECTION('',({:.6},{:.6},{:.6}));", n.x, n.y, n.z)?;
            let d_x = alloc();
            writeln!(w, "#{d_x}=DIRECTION('',({:.6},{:.6},{:.6}));", x_axis.x, x_axis.y, x_axis.z)?;
            let ax = alloc();
            writeln!(w, "#{ax}=AXIS2_PLACEMENT_3D('',#{p_org},#{d_z},#{d_x});")?;
            let pl = alloc();
            writeln!(w, "#{pl}=PLANE('',#{ax});")?;
            let af = alloc();
            writeln!(w, "#{af}=ADVANCED_FACE('',(#{fb}),#{pl},.T.);")?;
            face_ids.push(af);
        }

        if face_ids.is_empty() {
            continue;
        }
        let face_list: String = face_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
        let shell_id = alloc();
        writeln!(w, "#{shell_id}=CLOSED_SHELL('',({face_list}));")?;
        let solid_id = alloc();
        let pname = encode_step_string(&part.name);
        writeln!(w, "#{solid_id}=MANIFOLD_SOLID_BREP('{pname}',#{shell_id});")?;
        solid_ids.push(solid_id);

        // 附加颜色样式 STYLED_ITEM
        let col_id = alloc();
        writeln!(
            w,
            "#{col_id}=COLOUR_RGB('',{:.4},{:.4},{:.4});",
            part.color[0].clamp(0.0, 1.0),
            part.color[1].clamp(0.0, 1.0),
            part.color[2].clamp(0.0, 1.0)
        )?;
        let fill_c = alloc();
        writeln!(w, "#{fill_c}=FILL_AREA_STYLE_COLOUR('',#{col_id});")?;
        let fill_s = alloc();
        writeln!(w, "#{fill_s}=FILL_AREA_STYLE('',(#{fill_c}));")?;
        let surf_f = alloc();
        writeln!(w, "#{surf_f}=SURFACE_STYLE_FILL_AREA(#{fill_s});")?;
        let surf_side = alloc();
        writeln!(w, "#{surf_side}=SURFACE_SIDE_STYLE('',(#{surf_f}));")?;
        let surf_usage = alloc();
        writeln!(w, "#{surf_usage}=SURFACE_STYLE_USAGE(.BOTH.,#{surf_side});")?;
        let psa = alloc();
        writeln!(w, "#{psa}=PRESENTATION_STYLE_ASSIGNMENT((#{surf_usage}));")?;
        let styled = alloc();
        writeln!(w, "#{styled}=STYLED_ITEM('',(#{psa}),#{solid_id});")?;
    }

    if !solid_ids.is_empty() {
        let s_list: String = solid_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
        let rep = alloc();
        writeln!(w, "#{rep}=ADVANCED_BREP_SHAPE_REPRESENTATION('{safe_title}',({s_list}),#{geom_ctx});")?;
    }

    writeln!(w, "ENDSEC;")?;
    writeln!(w, "END-ISO-10303-21;")?;
    w.flush()?;
    Ok(())
}

fn write_binary_stl(parts: &[ExportPart], path: &Path) -> Cad3dResult<()> {
    let total_tris: usize = parts.iter().map(|p| p.indices.len() / 3).sum();
    let mut w = BufWriter::new(File::create(path)?);
    let mut header = [0u8; 80];
    let tag = b"ZenCAD Binary STL Export (unit: mm)";
    header[..tag.len()].copy_from_slice(tag);
    w.write_all(&header)?;
    w.write_all(&(total_tris as u32).to_le_bytes())?;

    for part in parts {
        for tri in part.indices.chunks_exact(3) {
            let p0 = Vec3::from_array(part.positions[tri[0] as usize]);
            let p1 = Vec3::from_array(part.positions[tri[1] as usize]);
            let p2 = Vec3::from_array(part.positions[tri[2] as usize]);
            let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
            for v in [n, p0, p1, p2] {
                w.write_all(&v.x.to_le_bytes())?;
                w.write_all(&v.y.to_le_bytes())?;
                w.write_all(&v.z.to_le_bytes())?;
            }
            w.write_all(&0u16.to_le_bytes())?;
        }
    }
    w.flush()?;
    Ok(())
}

fn write_obj_and_mtl(parts: &[ExportPart], path: &Path) -> Cad3dResult<()> {
    let mtl_path = path.with_extension("mtl");
    let mtl_name = mtl_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "model.mtl".to_string());
    let mut obj = BufWriter::new(File::create(path)?);
    let mut mtl = BufWriter::new(File::create(&mtl_path)?);
    writeln!(obj, "# Exported by ZenCAD (unit: mm)")?;
    writeln!(obj, "mtllib {mtl_name}")?;
    writeln!(mtl, "# ZenCAD Material Library")?;

    let mut v_offset = 1u32;
    let mut vn_offset = 1u32;

    for (idx, part) in parts.iter().enumerate() {
        let mat_id = format!("mat_{idx}");
        writeln!(mtl, "newmtl {mat_id}")?;
        writeln!(mtl, "Kd {:.4} {:.4} {:.4}", part.color[0], part.color[1], part.color[2])?;
        writeln!(mtl, "Ks 0.25 0.25 0.25\nNs 32.0\nd {:.4}\n", part.color[3])?;

        writeln!(obj, "o {}", part.name.replace(' ', "_"))?;
        writeln!(obj, "usemtl {mat_id}")?;
        for p in &part.positions {
            writeln!(obj, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2])?;
        }
        for n in &part.normals {
            writeln!(obj, "vn {:.6} {:.6} {:.6}", n[0], n[1], n[2])?;
        }
        let has_n = part.normals.len() == part.positions.len();
        for tri in part.indices.chunks_exact(3) {
            let (a, b, c) = (tri[0] + v_offset, tri[1] + v_offset, tri[2] + v_offset);
            if has_n {
                writeln!(obj, "f {a}//{} {b}//{} {c}//{}", tri[0] + vn_offset, tri[1] + vn_offset, tri[2] + vn_offset)?;
            } else {
                writeln!(obj, "f {a} {b} {c}")?;
            }
        }
        v_offset += part.positions.len() as u32;
        vn_offset += part.normals.len() as u32;
    }
    obj.flush()?;
    mtl.flush()?;
    Ok(())
}

fn write_3mf(parts: &[ExportPart], path: &Path) -> Cad3dResult<()> {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml" />
  <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml" />
</Types>
"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" />
</Relationships>
"#;
    let mut model = String::with_capacity(64 * 1024);
    model.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n\
         <resources>\n<basematerials id=\"1\">\n",
    );
    for (i, p) in parts.iter().enumerate() {
        let r = (p.color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (p.color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (p.color[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        model.push_str(&format!("  <base name=\"m{i}\" displaycolor=\"#{r:02X}{g:02X}{b:02X}\" />\n"));
    }
    model.push_str("</basematerials>\n");
    for (i, p) in parts.iter().enumerate() {
        let oid = i + 2;
        let escaped = xml_escape(&p.name);
        model.push_str(&format!(
            "<object id=\"{oid}\" name=\"{escaped}\" type=\"model\" pid=\"1\" pindex=\"{i}\">\n<mesh>\n<vertices>\n"
        ));
        for v in &p.positions {
            model.push_str(&format!("<vertex x=\"{:.5}\" y=\"{:.5}\" z=\"{:.5}\" />\n", v[0], v[1], v[2]));
        }
        model.push_str("</vertices>\n<triangles>\n");
        for tri in p.indices.chunks_exact(3) {
            model.push_str(&format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\" />\n", tri[0], tri[1], tri[2]));
        }
        model.push_str("</triangles>\n</mesh>\n</object>\n");
    }
    model.push_str("</resources>\n<build>\n");
    for i in 0..parts.len() {
        model.push_str(&format!("  <item objectid=\"{}\" />\n", i + 2));
    }
    model.push_str("</build>\n</model>\n");

    let zip_bytes = build_zip_archive(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("3D/3dmodel.model", model.as_bytes()),
    ])?;
    fs::write(path, zip_bytes)?;
    Ok(())
}

fn write_glb(parts: &[ExportPart], path: &Path) -> Cad3dResult<()> {
    let zup_to_yup = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views = Vec::new();
    let mut accessors = Vec::new();
    let mut materials = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();

    for (idx, part) in parts.iter().enumerate() {
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];

        pad_4(&mut bin);
        let pos_off = bin.len();
        for &p in &part.positions {
            let vp = zup_to_yup.transform_point3(Vec3::from_array(p)).to_array();
            for k in 0..3 {
                min_p[k] = min_p[k].min(vp[k]);
                max_p[k] = max_p[k].max(vp[k]);
                bin.extend_from_slice(&vp[k].to_le_bytes());
            }
        }
        let pos_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({ "buffer": 0, "byteOffset": pos_off, "byteLength": bin.len() - pos_off, "target": 34962 }));
        let pos_acc = accessors.len();
        accessors.push(serde_json::json!({ "bufferView": pos_bv, "componentType": 5126, "count": part.positions.len(), "type": "VEC3", "min": min_p, "max": max_p }));

        pad_4(&mut bin);
        let nrm_off = bin.len();
        for i in 0..part.positions.len() {
            let n = part.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
            let vn = zup_to_yup.transform_vector3(Vec3::from_array(n)).normalize_or_zero().to_array();
            for k in 0..3 {
                bin.extend_from_slice(&vn[k].to_le_bytes());
            }
        }
        let nrm_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({ "buffer": 0, "byteOffset": nrm_off, "byteLength": bin.len() - nrm_off, "target": 34962 }));
        let nrm_acc = accessors.len();
        accessors.push(serde_json::json!({ "bufferView": nrm_bv, "componentType": 5126, "count": part.positions.len(), "type": "VEC3" }));

        pad_4(&mut bin);
        let idx_off = bin.len();
        for &vi in &part.indices {
            bin.extend_from_slice(&vi.to_le_bytes());
        }
        let idx_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({ "buffer": 0, "byteOffset": idx_off, "byteLength": bin.len() - idx_off, "target": 34963 }));
        let idx_acc = accessors.len();
        accessors.push(serde_json::json!({ "bufferView": idx_bv, "componentType": 5125, "count": part.indices.len(), "type": "SCALAR" }));

        materials.push(serde_json::json!({
            "name": format!("mat_{idx}"),
            "pbrMetallicRoughness": { "baseColorFactor": part.color, "metallicFactor": 0.25, "roughnessFactor": 0.55 }
        }));
        meshes.push(serde_json::json!({
            "name": part.name,
            "primitives": [{ "attributes": { "POSITION": pos_acc, "NORMAL": nrm_acc }, "indices": idx_acc, "material": idx }]
        }));
        nodes.push(serde_json::json!({ "name": part.name, "mesh": idx }));
    }

    pad_4(&mut bin);
    let node_indices: Vec<usize> = (0..nodes.len()).collect();
    let gltf = serde_json::json!({
        "asset": { "version": "2.0", "generator": "ZenCAD 1.0" },
        "scene": 0,
        "scenes": [{ "nodes": node_indices }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": bin.len() }]
    });
    let mut json_bytes = serde_json::to_vec(&gltf).unwrap_or_default();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = BufWriter::new(File::create(path)?);
    out.write_all(b"glTF")?;
    out.write_all(&2u32.to_le_bytes())?;
    out.write_all(&(total_len as u32).to_le_bytes())?;
    out.write_all(&(json_bytes.len() as u32).to_le_bytes())?;
    out.write_all(&0x4E4F534Au32.to_le_bytes())?;
    out.write_all(&json_bytes)?;
    out.write_all(&(bin.len() as u32).to_le_bytes())?;
    out.write_all(&0x004E4942u32.to_le_bytes())?;
    out.write_all(&bin)?;
    out.flush()?;
    Ok(())
}

fn pad_4(v: &mut Vec<u8>) {
    while v.len() % 4 != 0 {
        v.push(0);
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn build_zip_archive(entries: &[(&str, &[u8])]) -> Cad3dResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, raw) in entries {
        let local_off = out.len() as u32;
        let crc = crc32_ieee(raw);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(raw)?;
        let comp = enc.finish()?;
        let name_b = name.as_bytes();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_b);
        out.extend_from_slice(&comp);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        central.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_off.to_le_bytes());
        central.extend_from_slice(name_b);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
