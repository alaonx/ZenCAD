//! DWG/DXF Proxy Graphics 代理图形容错解码、代码页转码与自定义线型识别。

use std::f64::consts::TAU;

use acadrust::entities::{CheckedProxyGraphicRecord, CheckedProxyGraphics};
use acadrust::tables::LineTypeElement;
use acadrust::types::{Color, Vector3};

use crate::model::LineStyle;

/// 容错解码 Proxy Graphics 元文件流（遇第三方插件非标准尾字节自动逐条恢复）。
pub fn decode_proxy_records(data: &[u8]) -> Vec<CheckedProxyGraphicRecord> {
    if data.len() < 8 {
        return Vec::new();
    }
    if let Ok(checked) = CheckedProxyGraphics::decode_checked(data) {
        return checked.records;
    }

    let total_size = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
    let record_count = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    if total_size < 8 || total_size > data.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(record_count.min(4096));
    let mut offset = 8usize;
    let mut single_buf = Vec::new();

    for _ in 0..record_count {
        if offset + 8 > total_size {
            break;
        }
        let rec_size = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        let rec_type = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap());
        if rec_size < 8 {
            break;
        }
        let Some(rec_end) = offset.checked_add(rec_size) else {
            break;
        };
        if rec_end > total_size {
            break;
        }

        let single_total = (8 + rec_size) as u32;
        single_buf.clear();
        single_buf.reserve(8 + rec_size);
        single_buf.extend_from_slice(&single_total.to_le_bytes());
        single_buf.extend_from_slice(&1u32.to_le_bytes());
        single_buf.extend_from_slice(&data[offset..rec_end]);

        if let Ok(mut single) = CheckedProxyGraphics::decode_checked(&single_buf) {
            out.append(&mut single.records);
        } else {
            out.push(CheckedProxyGraphicRecord::Unknown {
                record_type: rec_type,
                data: data[offset + 8..rec_end].to_vec(),
            });
        }
        offset = rec_end;
    }
    out
}

/// 按图纸 `code_page`（GB2312/ANSI_936/BIG5/SJIS 等）解码代理旧式文本字节。
pub fn decode_codepage_bytes(raw: &[u8], code_page: &str) -> String {
    let trimmed = match raw.iter().position(|&b| b == 0) {
        Some(pos) => &raw[..pos],
        None => raw,
    };
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.is_ascii() {
        return String::from_utf8_lossy(trimmed).into_owned();
    }
    let cp = code_page.trim().to_ascii_uppercase();
    if cp.contains("936") || cp.contains("GB2312") || cp.contains("GBK") || cp.contains("GB18030") {
        return encoding_rs::GBK.decode(trimmed).0.into_owned();
    }
    if cp.contains("950") || cp.contains("BIG5") {
        return encoding_rs::BIG5.decode(trimmed).0.into_owned();
    }
    if cp.contains("932") || cp.contains("SHIFT") || cp.contains("SJIS") {
        return encoding_rs::SHIFT_JIS.decode(trimmed).0.into_owned();
    }
    if cp.contains("949") || cp.contains("KSC") || cp.contains("EUC-KR") {
        return encoding_rs::EUC_KR.decode(trimmed).0.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(trimmed) {
        return s.to_string();
    }
    let (gbk_text, _, gbk_err) = encoding_rs::GBK.decode(trimmed);
    if !gbk_err {
        return gbk_text.into_owned();
    }
    encoding_rs::WINDOWS_1252.decode(trimmed).0.into_owned()
}

/// 根据线型名称与自定义 `LineTypeElement` 笔画数组精确识别实线/虚线/中心线/点线。
pub fn classify_linetype(name: &str, elements: &[LineTypeElement]) -> LineStyle {
    let upper = name.trim().to_ascii_uppercase();
    if upper.contains("CENTER") || upper.contains("PHANTOM") || upper.contains("DASHDOT") {
        return LineStyle::Center;
    }
    if upper.contains("DASH") || upper.contains("HIDDEN") || upper.contains("ISO02") {
        return LineStyle::Dashed;
    }
    if upper.contains("DOT") {
        return LineStyle::Dotted;
    }
    // 自定义非标准命名线型（如中文或插件生成的 LT_01）：检查 elements 中是否存在负值空隙
    if elements.is_empty() || !elements.iter().any(|e| e.length < -1e-9) {
        return LineStyle::Solid;
    }
    let strokes: Vec<f64> = elements
        .iter()
        .filter(|e| e.length >= -1e-9)
        .map(|e| e.length.abs())
        .collect();
    if strokes.is_empty() {
        return LineStyle::Dashed;
    }
    if strokes.iter().all(|&l| l < 1e-6) {
        return LineStyle::Dotted;
    }
    if strokes.len() >= 2 {
        LineStyle::Center
    } else {
        LineStyle::Dashed
    }
}

/// 解码 AutoCAD `AcCmEntityColor` 32 位编码颜色。
pub fn decode_encoded_color(raw: u32) -> Color {
    let method = (raw >> 24) & 0xFF;
    match method {
        0xC0 => Color::ByLayer,
        0xC1 => Color::ByBlock,
        0xC2 => Color::Rgb {
            r: ((raw >> 16) & 0xFF) as u8,
            g: ((raw >> 8) & 0xFF) as u8,
            b: (raw & 0xFF) as u8,
        },
        0xC3 => match raw & 0xFFFF {
            0 => Color::ByBlock,
            256 => Color::ByLayer,
            v if v <= 255 => Color::Index(v as u8),
            _ => Color::ByLayer,
        },
        _ => match raw {
            0 => Color::ByBlock,
            1..=255 => Color::Index(raw as u8),
            _ => Color::ByLayer,
        },
    }
}

/// Proxy Graphics 4×4 行主序变换矩阵栈。
#[derive(Debug, Clone)]
pub struct Mat4Stack {
    stack: Vec<[f64; 16]>,
}

impl Default for Mat4Stack {
    fn default() -> Self {
        Self::new()
    }
}

impl Mat4Stack {
    const IDENTITY: [f64; 16] = [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];

    pub fn new() -> Self {
        Self {
            stack: vec![Self::IDENTITY],
        }
    }

    pub fn push(&mut self, m: [f64; 16]) {
        if self.stack.len() >= 64 {
            return;
        }
        let top = *self.stack.last().unwrap_or(&Self::IDENTITY);
        self.stack.push(mul_mat4(&top, &m));
    }

    pub fn pop(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    #[inline]
    fn current(&self) -> &[f64; 16] {
        self.stack.last().unwrap_or(&Self::IDENTITY)
    }

    #[inline]
    pub fn transform_point(&self, p: Vector3) -> Vector3 {
        let m = self.current();
        Vector3::new(
            m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3],
            m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7],
            m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11],
        )
    }

    #[inline]
    pub fn transform_dir(&self, v: Vector3) -> Vector3 {
        let m = self.current();
        Vector3::new(
            m[0] * v.x + m[1] * v.y + m[2] * v.z,
            m[4] * v.x + m[5] * v.y + m[6] * v.z,
            m[8] * v.x + m[9] * v.y + m[10] * v.z,
        )
    }

    #[inline]
    pub fn scale_approx(&self) -> f64 {
        let m = self.current();
        let sx = (m[0] * m[0] + m[4] * m[4] + m[8] * m[8]).sqrt();
        let sy = (m[1] * m[1] + m[5] * m[5] + m[9] * m[9]).sqrt();
        let s = 0.5 * (sx + sy);
        if s.is_finite() && s > 1e-9 { s } else { 1.0 }
    }
}

fn mul_mat4(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut r = [0.0; 16];
    for row in 0..4 {
        for col in 0..4 {
            r[row * 4 + col] = a[row * 4] * b[col]
                + a[row * 4 + 1] * b[4 + col]
                + a[row * 4 + 2] * b[8 + col]
                + a[row * 4 + 3] * b[12 + col];
        }
    }
    r
}

/// 求解空间三点外接圆 `(center, radius, normal)`。
pub fn solve_circle_3pts(p0: Vector3, p1: Vector3, p2: Vector3) -> Option<(Vector3, f64, Vector3)> {
    let a = p1 - p0;
    let b = p2 - p0;
    let cross = a.cross(&b);
    let cross_len2 = cross.length_squared();
    if cross_len2 <= 1e-18 {
        return None;
    }
    let a_len2 = a.length_squared();
    let b_len2 = b.length_squared();
    let term1 = b.cross(&cross) * a_len2;
    let term2 = cross.cross(&a) * b_len2;
    let rel_center = (term1 + term2) * (1.0 / (2.0 * cross_len2));
    let center = p0 + rel_center;
    let radius = rel_center.length();
    if !radius.is_finite() || radius <= 1e-10 {
        return None;
    }
    Some((center, radius, cross.normalize()))
}

/// 求解三点圆弧 `(center, radius, normal, start_dir, sweep_angle)`。
pub fn solve_arc_3pts(
    p0: Vector3,
    p1: Vector3,
    p2: Vector3,
) -> Option<(Vector3, f64, Vector3, Vector3, f64)> {
    let (center, radius, normal) = solve_circle_3pts(p0, p1, p2)?;
    let start_dir = (p0 - center).normalize();
    let v_axis = normal.cross(&start_dir);
    let end_rel = p2 - center;
    let mut sweep = end_rel.dot(&v_axis).atan2(end_rel.dot(&start_dir));
    if sweep <= 0.0 {
        sweep += TAU;
    }
    Some((center, radius, normal, start_dir, sweep))
}

/// 采样 3D 空间圆弧为折线点列。
pub fn sample_arc_3d(
    center: Vector3,
    radius: f64,
    normal: Vector3,
    start_direction: Vector3,
    sweep_angle: f64,
    segs: usize,
) -> Vec<Vector3> {
    let r = radius.abs();
    if !r.is_finite() || r <= 1e-10 || !sweep_angle.is_finite() || sweep_angle.abs() <= 1e-10 {
        return Vec::new();
    }
    let n = if normal.length() > 1e-10 {
        normal.normalize()
    } else {
        Vector3::UNIT_Z
    };
    let dot_sn = start_direction.dot(&n);
    let proj = Vector3::new(
        start_direction.x - dot_sn * n.x,
        start_direction.y - dot_sn * n.y,
        start_direction.z - dot_sn * n.z,
    );
    let u = if proj.length() > 1e-10 {
        proj.normalize()
    } else if n.z.abs() > 0.999 {
        Vector3::UNIT_X
    } else {
        n.cross(&Vector3::UNIT_Z).normalize()
    };
    let v = n.cross(&u);
    let steps = segs.max(2);
    let mut pts = Vec::with_capacity(steps + 1);
    for k in 0..=steps {
        let ang = sweep_angle * (k as f64) / (steps as f64);
        let c = ang.cos() * r;
        let s = ang.sin() * r;
        pts.push(Vector3::new(
            center.x + c * u.x + s * v.x,
            center.y + c * u.y + s * v.y,
            center.z + c * u.z + s * v.z,
        ));
    }
    pts
}
