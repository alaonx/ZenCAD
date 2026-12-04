use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadrender_shx::{
    default_font_dirs, layout_text, BuiltinFont, FontFace, HAlign, Polylines, ShxFont, ShxKind,
    TextLayout, TextParams, VAlign,
};

use crate::model::{TextAlignH, TextAlignV};

/// 同时支持主 SHX 字体 + 亚洲中文 BigFont（GBK 双字节码映射）的组合 Face
struct CombinedShxFace<'a> {
    primary: &'a ShxFont,
    big: Option<&'a ShxFont>,
}

const BIG_FLAG: u32 = 1 << 31;

impl<'a> CombinedShxFace<'a> {
    fn big_scale(&self) -> f32 {
        match self.big {
            Some(b) if b.above() > 0.0 => self.primary.above() / b.above(),
            _ => 1.0,
        }
    }

    fn lookup_big_char(big: &ShxFont, ch: char) -> Option<u32> {
        if big.kind() == ShxKind::Unifont {
            return big.slot_for_char(ch);
        }
        // 将 Unicode 汉字编码为 GBK 双字节码，查中文 BigFont（如 hztxt.shx / gbcbig.shx）
        let mut utf8_buf = [0u8; 4];
        let s = ch.encode_utf8(&mut utf8_buf);
        let (encoded, _, had_errors) = encoding_rs::GBK.encode(s);
        if had_errors {
            return None;
        }
        let code = match encoded.as_ref() {
            [b0] => *b0 as u32,
            [b0, b1] => ((*b0 as u32) << 8) | (*b1 as u32),
            _ => return None,
        };
        big.slot_for_code(code)
    }

    /// 检查给定多行文本中所有非空白字符是否都能被该 SHX（+ BigFont）完整覆盖（绝不输出 '?'）
    fn covers_all_chars(&self, text: &str) -> bool {
        let mut has_visible = false;
        for ch in text.chars() {
            if ch.is_whitespace() {
                continue;
            }
            has_visible = true;
            if self.glyph_id(ch).is_none() {
                return false;
            }
        }
        has_visible
    }
}

impl FontFace for CombinedShxFace<'_> {
    fn cap_height(&self) -> f32 {
        self.primary.above()
    }

    fn descent(&self) -> f32 {
        self.primary.below()
    }

    fn glyph_id(&self, ch: char) -> Option<u32> {
        if (ch as u32) >= 0x80 {
            if let Some(big) = self.big {
                if let Some(slot) = Self::lookup_big_char(big, ch) {
                    return Some(slot | BIG_FLAG);
                }
            }
            // 也尝试在 Unifont 主字体中直接查找
            if let Some(slot) = self.primary.slot_for_char(ch) {
                return Some(slot);
            }
            // 常见工程符号映射（如 ∅ / Ø / ° / ±）
            match ch {
                'Ø' | 'ø' | '∅' | '⌀' | 'φ' | 'Φ' => self
                    .primary
                    .slot_for_char('∅')
                    .or_else(|| self.primary.slot_for_char('Ø'))
                    .or_else(|| self.primary.slot_for_code(129)),
                '°' => self
                    .primary
                    .slot_for_char('°')
                    .or_else(|| self.primary.slot_for_code(127)),
                '±' => self
                    .primary
                    .slot_for_char('±')
                    .or_else(|| self.primary.slot_for_code(128)),
                _ => None,
            }
        } else {
            self.primary
                .slot_for_char(ch)
                .or_else(|| self.big.and_then(|b| b.slot_for_char(ch)))
        }
    }

    fn glyph_id_for_code(&self, code: u32) -> Option<u32> {
        if code > 0xFF {
            if let Some(big) = self.big {
                if let Some(s) = big.slot_for_code(code) {
                    return Some(s | BIG_FLAG);
                }
            }
        }
        self.primary.slot_for_code(code)
    }

    fn advance(&self, id: u32) -> f32 {
        if id & BIG_FLAG != 0 {
            if let Some(big) = self.big {
                return big.glyph(id & !BIG_FLAG).advance() * self.big_scale();
            }
        }
        self.primary.glyph(id & !BIG_FLAG).advance()
    }

    fn glyph_scale(&self, id: u32) -> f32 {
        if id & BIG_FLAG != 0 {
            self.big_scale()
        } else {
            1.0
        }
    }
}

impl cadrender_shx::StrokeGlyphs for CombinedShxFace<'_> {
    fn stroke_glyph(&self, id: u32) -> &cadrender_shx::Glyph {
        if id & BIG_FLAG != 0 {
            if let Some(big) = self.big {
                return big.glyph(id & !BIG_FLAG);
            }
        }
        self.primary.glyph(id & !BIG_FLAG)
    }
}

/// 磁盘 SHX 字体索引与按需缓存加载器
pub struct ShxFontRegistry {
    /// 文件名小写（如 "romans.shx" 和 "romans"） -> 磁盘完整路径
    file_index: HashMap<String, PathBuf>,
    loaded: HashMap<PathBuf, Option<Arc<ShxFont>>>,
    prefer_builtin_shx: bool,
}

impl ShxFontRegistry {
    pub fn new(extra_dirs: &[PathBuf], drawing_dir: Option<&Path>, prefer_builtin_shx: bool) -> Self {
        let mut search_dirs: Vec<PathBuf> = Vec::new();
        if let Some(d) = drawing_dir {
            search_dirs.push(d.to_path_buf());
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                search_dirs.push(parent.join("fonts"));
            }
        }
        for d in extra_dirs {
            search_dirs.push(d.clone());
        }
        for d in default_font_dirs() {
            search_dirs.push(d);
        }

        let mut file_index = HashMap::new();
        for dir in search_dirs {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    let is_shx = path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("shx"));
                    if !is_shx {
                        continue;
                    }
                    if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                        let lower = fname.to_ascii_lowercase();
                        file_index.entry(lower).or_insert_with(|| path.clone());
                    }
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        let lower = stem.to_ascii_lowercase();
                        file_index.entry(lower).or_insert_with(|| path.clone());
                    }
                }
            }
        }

        Self {
            file_index,
            loaded: HashMap::new(),
            prefer_builtin_shx,
        }
    }

    pub fn discovered_count(&self) -> usize {
        self.file_index.len() / 2
    }

    fn load_by_name(&mut self, name: &str) -> Option<Arc<ShxFont>> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        // 提取纯文件名（处理图纸中携带的相对或绝对路径）
        let base = Path::new(trimmed)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
        let path = self.file_index.get(&base)?.clone();

        if let Some(cached) = self.loaded.get(&path) {
            return cached.clone();
        }
        let parsed = ShxFont::from_file(&path).ok().map(Arc::new);
        self.loaded.insert(path, parsed.clone());
        parsed
    }

    /// 尝试使用 SHX（真实磁盘 .shx / BigFont 或可选内置 Simplex）将文本转为世界坐标单线折线段。
    /// 若文本包含 SHX 无法覆盖的字符（例如缺少中文 BigFont 时的汉字），返回 `None` 以无缝回退至系统 CJK TTF。
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_text(
        &mut self,
        text: &str,
        font_file: &str,
        big_font_file: &str,
        pos: [f64; 2],
        height: f64,
        rotation: f64,
        width_factor: f64,
        oblique_rad: f64,
        align_h: TextAlignH,
        align_v: TextAlignV,
    ) -> Option<Vec<[[f64; 2]; 2]>> {
        let primary_disk = self.load_by_name(font_file);
        let big_disk = self.load_by_name(big_font_file);

        let wants_shx = font_file.to_ascii_lowercase().ends_with(".shx")
            || !big_font_file.trim().is_empty()
            || (self.prefer_builtin_shx && !font_file.to_ascii_lowercase().ends_with(".ttf"));

        let primary_ref: &ShxFont = if let Some(ref f) = primary_disk {
            f.as_ref()
        } else if wants_shx && self.prefer_builtin_shx {
            BuiltinFont::Simplex.font()
        } else {
            return None;
        };

        let face = CombinedShxFace {
            primary: primary_ref,
            big: big_disk.as_deref(),
        };

        // 严格防问号检查：只要有任一非空白字符无法在 SHX 中找到字形，整体优雅回退到系统 CJK TTF
        if !face.covers_all_chars(text) {
            return None;
        }

        let lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            return None;
        }

        let h = height.max(1e-4);
        let wf = width_factor.clamp(0.1, 10.0);
        let line_step = h * 1.38;
        let total_h = ((lines.len() as f64) - 1.0) * line_step + h;

        let first_baseline_y = match align_v {
            TextAlignV::Top => -h,
            TextAlignV::Middle => 0.5 * total_h - h,
            TextAlignV::Bottom | TextAlignV::Baseline => ((lines.len() as f64) - 1.0) * line_step,
        };

        let halign = match align_h {
            TextAlignH::Left => HAlign::Left,
            TextAlignH::Center => HAlign::Center,
            TextAlignH::Right => HAlign::Right,
        };

        let params = TextParams {
            height: h,
            width_factor: wf,
            oblique_deg: oblique_rad.to_degrees(),
            halign,
            valign: VAlign::Baseline,
            ..Default::default()
        };

        let cos = rotation.cos();
        let sin = rotation.sin();
        let mut out_segs = Vec::new();
        let mut layout = TextLayout::new();
        let mut polylines = Polylines::default();

        for (li, line) in lines.iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            layout_text(&face, line, &params, &mut layout);
            polylines.clear();
            layout.stroke_polylines(&face, &mut polylines);

            let dy = first_baseline_y - (li as f64) * line_step;
            for poly in polylines.iter() {
                for w in poly.windows(2) {
                    let a = [w[0][0], w[0][1] + dy];
                    let b = [w[1][0], w[1][1] + dy];
                    let wa = [pos[0] + a[0] * cos - a[1] * sin, pos[1] + a[0] * sin + a[1] * cos];
                    let wb = [pos[0] + b[0] * cos - b[1] * sin, pos[1] + b[0] * sin + b[1] * cos];
                    out_segs.push([wa, wb]);
                }
            }
        }

        if out_segs.is_empty() {
            None
        } else {
            Some(out_segs)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builtin_shx_ascii_and_cjk_fallback() {
        let mut reg = ShxFontRegistry::new(&[], None, true);
        // 纯英文工程标注使用内置 Simplex 成功生成矢量笔画
        let segs = reg.stroke_text(
            "R12.5",
            "romans.shx",
            "",
            [0.0, 0.0],
            5.0,
            0.0,
            1.0,
            0.0,
            TextAlignH::Left,
            TextAlignV::Baseline,
        );
        assert!(segs.is_some());
        assert!(segs.unwrap().len() > 8);

        // 在没有磁盘中文 BigFont 时，含中文文本自动返回 None 以回退到系统 CJK TTF，绝不画问号
        let cjk = reg.stroke_text(
            "投影: 第一角法",
            "romans.shx",
            "hztxt.shx",
            [0.0, 0.0],
            5.0,
            0.0,
            1.0,
            0.0,
            TextAlignH::Left,
            TextAlignV::Baseline,
        );
        assert!(cjk.is_none());
    }
}
