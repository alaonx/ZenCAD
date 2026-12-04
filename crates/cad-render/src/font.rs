use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use cad_core::{CadTextItem, TextAlignH, TextAlignV};

/// 跨平台加载系统自带中文字体字节（同时供 egui UI、wgpu 文本图集、PDF 矢量文字复用）
pub fn load_system_cjk_font_bytes() -> Option<Vec<u8>> {
    #[cfg(target_os = "windows")]
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];

    #[cfg(target_os = "macos")]
    let candidates = [
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
    ];

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let candidates = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];

    for p in candidates {
        if Path::new(p).exists() {
            if let Ok(bytes) = std::fs::read(p) {
                // 校验 ab_glyph 可正常解析（TTC 集合直接用 try_from_vec_and_index）
                if FontVec::try_from_vec_and_index(bytes.clone(), 0).is_ok() {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

pub fn load_system_cjk_font() -> Option<Arc<FontVec>> {
    let bytes = load_system_cjk_font_bytes()?;
    FontVec::try_from_vec_and_index(bytes, 0).ok().map(Arc::new)
}

/// GPU 旋转字形四边形（按 CAD 局部坐标预计算，零每帧 CPU 排版开销）
/// 严格 8 字节自然对齐（总长 56B），与 WGSL 布局逐字节一致。
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuTextQuad {
    /// 左下角（局部坐标）
    pub p0: [f32; 2],
    /// 沿文字 X 轴的宽度向量
    pub right: [f32; 2],
    /// 沿文字 Y 轴的高度向量
    pub up: [f32; 2],
    /// 图集 UV 左上角 [u0, v0]
    pub uv_min: [f32; 2],
    /// 图集 UV 右下角 [u1, v1]
    pub uv_max: [f32; 2],
    /// 打包 RGBA8
    pub color_rgba: u32,
    /// 低 16 位: layer_idx; bit16: is_aci7
    pub layer_and_flags: u32,
    pub entity_idx: u32,
    /// 字高（用于屏幕像素过小时在 Shader 中剔除）
    pub world_height: f32,
}

#[derive(Debug, Clone, Copy)]
struct CachedGlyph {
    uv: [f32; 4],
    /// 以字高=1.0 归一化的偏移与尺寸（Y 向上）
    x_min: f32,
    y_min: f32,
    w: f32,
    h: f32,
    advance: f32,
    has_bitmap: bool,
}

pub const ATLAS_SIZE: u32 = 2048;
const RASTER_PX: f32 = 36.0;

/// 动态单通道 R8 字形图集（2048×2048 仅占 4MB 显存，可缓存约 2500+ 清晰汉字/符号）
pub struct GlyphAtlas {
    font: Option<Arc<FontVec>>,
    pixels: Vec<u8>,
    cache: HashMap<char, CachedGlyph>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    dirty: bool,
}

impl GlyphAtlas {
    pub fn new(font: Option<Arc<FontVec>>) -> Self {
        Self {
            font,
            pixels: vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            cache: HashMap::new(),
            cursor_x: 1,
            cursor_y: 1,
            row_height: 0,
            dirty: true,
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn take_dirty(&mut self) -> bool {
        let d = self.dirty;
        self.dirty = false;
        d
    }

    fn ensure_glyph(&mut self, ch: char) -> Option<CachedGlyph> {
        if let Some(&g) = self.cache.get(&ch) {
            return Some(g);
        }
        let font = self.font.as_ref()?;
        let scale = PxScale::from(RASTER_PX);
        let scaled = font.as_scaled(scale);
        let glyph_id = font.glyph_id(ch);
        let advance = scaled.h_advance(glyph_id) / RASTER_PX;
        let glyph = glyph_id.with_scale(scale);

        let Some(outlined) = font.outline_glyph(glyph) else {
            let empty = CachedGlyph {
                uv: [0.0; 4],
                x_min: 0.0,
                y_min: 0.0,
                w: 0.0,
                h: 0.0,
                advance: advance.max(0.35),
                has_bitmap: false,
            };
            self.cache.insert(ch, empty);
            return Some(empty);
        };

        let bb = outlined.px_bounds();
        let gw = (bb.width().ceil() as u32).max(1);
        let gh = (bb.height().ceil() as u32).max(1);

        if self.cursor_x + gw + 2 > ATLAS_SIZE {
            self.cursor_x = 1;
            self.cursor_y += self.row_height + 2;
            self.row_height = 0;
        }
        if self.cursor_y + gh + 2 > ATLAS_SIZE {
            // 图集已满时不再写入，安全降级为空白
            return None;
        }

        let ox = self.cursor_x;
        let oy = self.cursor_y;
        outlined.draw(|x, y, v| {
            let px = ox + x;
            let py = oy + y;
            if px < ATLAS_SIZE && py < ATLAS_SIZE {
                let idx = (py * ATLAS_SIZE + px) as usize;
                self.pixels[idx] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        });

        self.cursor_x += gw + 2;
        self.row_height = self.row_height.max(gh);
        self.dirty = true;

        let inv = 1.0 / (ATLAS_SIZE as f32);
        // ab_glyph px_bounds Y 向下（基线在 0，字形顶部为负 y）；CAD 世界 Y 向上，故翻转 y
        let g = CachedGlyph {
            uv: [
                (ox as f32) * inv,
                (oy as f32) * inv,
                ((ox + gw) as f32) * inv,
                ((oy + gh) as f32) * inv,
            ],
            x_min: bb.min.x / RASTER_PX,
            y_min: -bb.max.y / RASTER_PX,
            w: (gw as f32) / RASTER_PX,
            h: (gh as f32) / RASTER_PX,
            advance: advance.max(0.25),
            has_bitmap: true,
        };
        self.cache.insert(ch, g);
        Some(g)
    }

    /// 将一个空间内的所有 CAD 文字展开为紧凑 GPU 字形四边形数组
    pub fn build_text_quads(&mut self, texts: &[CadTextItem]) -> Vec<GpuTextQuad> {
        let mut quads = Vec::new();
        if self.font.is_none() {
            return quads;
        }

        // 估算 ascent/descent 比率（使 CAD 字高尽量贴合大写字母高度 cap-height）
        let cap_scale = 1.32_f32;

        for item in texts {
            if item.rendered_as_strokes {
                continue;
            }
            let lines: Vec<&str> = item.text.lines().collect();
            if lines.is_empty() {
                continue;
            }
            let h = item.height.max(1e-4) * cap_scale;
            let wf = item.width_factor.clamp(0.1, 10.0);
            let line_step = item.height.max(1e-4) * 1.38;
            let total_h = (lines.len() as f32 - 1.0) * line_step + item.height;

            // 先计算每行排版宽度与字形缓存
            let mut line_glyphs: Vec<(f32, Vec<CachedGlyph>)> = Vec::with_capacity(lines.len());
            for line in &lines {
                let mut pen_x = 0.0_f32;
                let mut gs = Vec::new();
                for ch in line.chars() {
                    if let Some(g) = self.ensure_glyph(ch) {
                        pen_x += g.advance * h * wf;
                        gs.push(g);
                    }
                }
                line_glyphs.push((pen_x, gs));
            }

            let cos = item.rotation.cos();
            let sin = item.rotation.sin();
            let color_rgba = u32::from_le_bytes(item.color);
            let layer_and_flags = (item.layer_idx as u32) | if item.is_aci7 { 1 << 16 } else { 0 };

            // 第一行基线在局部文字坐标系中的 Y 偏移（Y 向上）
            let first_baseline_y = match item.align_v {
                TextAlignV::Top => -item.height * 0.92,
                TextAlignV::Middle => 0.5 * total_h - item.height * 0.92,
                TextAlignV::Bottom | TextAlignV::Baseline => (lines.len() as f32 - 1.0) * line_step,
            };

            for (li, (line_w, gs)) in line_glyphs.iter().enumerate() {
                let start_x = match item.align_h {
                    TextAlignH::Left => 0.0,
                    TextAlignH::Center => -0.5 * *line_w,
                    TextAlignH::Right => -*line_w,
                };
                let baseline_y = first_baseline_y - (li as f32) * line_step;
                let mut pen_x = start_x;

                for g in gs {
                    if g.has_bitmap {
                        let lx = pen_x + g.x_min * h * wf;
                        let ly = baseline_y + g.y_min * h;
                        let gw = g.w * h * wf;
                        let gh = g.h * h;

                        let p0 = [
                            item.position[0] + lx * cos - ly * sin,
                            item.position[1] + lx * sin + ly * cos,
                        ];
                        let right = [gw * cos, gw * sin];
                        let up = [-gh * sin, gh * cos];

                        quads.push(GpuTextQuad {
                            p0,
                            right,
                            up,
                            uv_min: [g.uv[0], g.uv[1]],
                            uv_max: [g.uv[2], g.uv[3]],
                            color_rgba,
                            layer_and_flags,
                            entity_idx: item.entity_idx,
                            world_height: item.height,
                        });
                    }
                    pen_x += g.advance * h * wf;
                }
            }
        }

        quads
    }
}
