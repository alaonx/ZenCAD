use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use cad_core::{CadSpace, DrawingAsset};
use cad_render::{BoardDrawRequest, ViewportDrawSubpass};
use eframe::egui::{self, ColorImage, Pos2, Rect, TextureHandle, TextureId, TextureOptions, Vec2};

use crate::media::{RasterAsset, RasterKind, RasterPageData};

/// 画板在无限画布中的标准显示高度（画布单位）
pub const BOARD_BASE_HEIGHT: f64 = 520.0;
pub const BOARD_MARGIN_RATIO: f64 = 0.04;
pub const BOARD_TITLE_HEIGHT_PX: f32 = 26.0;
/// 单个多页 PDF 画板在内存中最多缓存的已渲染页数（避免翻遍百页 PDF 占满显存）
const MAX_CACHED_PDF_PAGES: usize = 6;

/// 无限画布全局相机（画布坐标系：Y 轴向上）
#[derive(Debug, Clone, Copy)]
pub struct CanvasCamera {
    pub center: [f64; 2],
    /// 逻辑像素 / 画布单位
    pub zoom: f64,
}

impl Default for CanvasCamera {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0],
            zoom: 1.0,
        }
    }
}

impl CanvasCamera {
    pub fn canvas_to_screen(&self, canvas_pt: [f64; 2], viewport: Rect) -> Pos2 {
        let sx = viewport.center().x as f64 + (canvas_pt[0] - self.center[0]) * self.zoom;
        let sy = viewport.center().y as f64 - (canvas_pt[1] - self.center[1]) * self.zoom;
        Pos2::new(sx as f32, sy as f32)
    }

    pub fn screen_to_canvas(&self, screen_pt: Pos2, viewport: Rect) -> [f64; 2] {
        let cx = self.center[0] + (screen_pt.x as f64 - viewport.center().x as f64) / self.zoom;
        let cy = self.center[1] - (screen_pt.y as f64 - viewport.center().y as f64) / self.zoom;
        [cx, cy]
    }

    pub fn zoom_at(&mut self, screen_pt: Pos2, viewport: Rect, factor: f64) {
        let before = self.screen_to_canvas(screen_pt, viewport);
        self.zoom = (self.zoom * factor).clamp(0.015, 2000.0);
        let after = self.screen_to_canvas(screen_pt, viewport);
        self.center[0] += before[0] - after[0];
        self.center[1] += before[1] - after[1];
    }
}

/// CAD 矢量图纸画板数据
pub struct CadBoardData {
    pub asset: Arc<DrawingAsset>,
    /// 当前显示的空间索引（0 = Model，>=1 = Layout）
    pub active_space: usize,
    /// 每张画板独立的图层显隐表
    pub layer_visible: Vec<bool>,
    /// 当前点选中的实体索引
    pub selected_entity: Option<u32>,
    /// 当前在左侧图层栏单击选中的图层索引
    pub selected_layer: Option<usize>,
}

impl CadBoardData {
    pub fn current_space(&self) -> &CadSpace {
        let idx = self
            .active_space
            .min(self.asset.spaces.len().saturating_sub(1));
        &self.asset.spaces[idx]
    }
}

/// 光栅页面缓存项（图片单页或 PDF 某一页）
pub struct RasterPageEntry {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub texture: Option<TextureHandle>,
}

/// 图片 / 系统原生 PDF 光栅画板数据
pub struct RasterBoardData {
    pub asset: RasterAsset,
    pub active_page: usize,
    pub pages: HashMap<usize, RasterPageEntry>,
    pub loading_page: Option<usize>,
}

impl RasterBoardData {
    pub fn insert_page(&mut self, page_idx: usize, data: RasterPageData) {
        self.pages.insert(
            page_idx,
            RasterPageEntry {
                width: data.width,
                height: data.height,
                rgba: data.rgba,
                texture: None,
            },
        );
        if self.loading_page == Some(page_idx) {
            self.loading_page = None;
        }
        // 多页 PDF 缓存上限淘汰：移除距离当前页最远的页，释放 CPU/GPU 内存
        while self.pages.len() > MAX_CACHED_PDF_PAGES {
            let active = self.active_page;
            if let Some(&evict_key) = self
                .pages
                .keys()
                .filter(|&&k| k != active && k != page_idx)
                .max_by_key(|&&k| k.abs_diff(active))
            {
                self.pages.remove(&evict_key);
            } else {
                break;
            }
        }
    }

    pub fn active_page_dims(&self) -> [u32; 2] {
        if let Some(entry) = self.pages.get(&self.active_page) {
            [entry.width, entry.height]
        } else {
            let sz = self.asset.page_size(self.active_page);
            [sz[0].round().max(1.0) as u32, sz[1].round().max(1.0) as u32]
        }
    }
}

pub enum BoardContent {
    Cad(CadBoardData),
    Raster(RasterBoardData),
}

/// 无限画布中的单张画板（统一承载 CAD DWG/DXF、图片与系统原生 PDF）
pub struct DrawingBoard {
    pub id: u64,
    /// 进入 ZenCAD 的先后序号（用于跨多线程加载保持稳定顺序与自动排版顺序）
    pub load_seq: u64,
    pub content: BoardContent,
    /// 画板中心在无限画布中的位置
    pub canvas_center: [f64; 2],
    /// 画板在无限画布中的整体缩放（1.0 = 标准高度 BOARD_BASE_HEIGHT）
    pub user_scale: f64,
}

impl DrawingBoard {
    pub fn new_cad(id: u64, asset: Arc<DrawingAsset>, canvas_center: [f64; 2]) -> Self {
        let layer_visible = asset.layers.iter().map(|l| l.default_visible).collect();
        Self {
            id,
            load_seq: id,
            content: BoardContent::Cad(CadBoardData {
                asset,
                active_space: 0,
                layer_visible,
                selected_entity: None,
                selected_layer: None,
            }),
            canvas_center,
            user_scale: 1.0,
        }
    }

    pub fn new_raster(
        id: u64,
        asset: RasterAsset,
        initial_page: usize,
        page_data: RasterPageData,
        canvas_center: [f64; 2],
    ) -> Self {
        let active_page = initial_page.min(asset.page_count().saturating_sub(1));
        let mut pages = HashMap::new();
        pages.insert(
            active_page,
            RasterPageEntry {
                width: page_data.width,
                height: page_data.height,
                rgba: page_data.rgba,
                texture: None,
            },
        );
        Self {
            id,
            load_seq: id,
            content: BoardContent::Raster(RasterBoardData {
                asset,
                active_page,
                pages,
                loading_page: None,
            }),
            canvas_center,
            user_scale: 1.0,
        }
    }

    pub fn is_cad(&self) -> bool {
        matches!(self.content, BoardContent::Cad(_))
    }

    pub fn is_diff(&self) -> bool {
        self.as_cad().is_some_and(|c| c.asset.is_diff)
    }

    pub fn as_cad(&self) -> Option<&CadBoardData> {
        match &self.content {
            BoardContent::Cad(c) => Some(c),
            BoardContent::Raster(_) => None,
        }
    }

    pub fn as_cad_mut(&mut self) -> Option<&mut CadBoardData> {
        match &mut self.content {
            BoardContent::Cad(c) => Some(c),
            BoardContent::Raster(_) => None,
        }
    }

    pub fn as_raster(&self) -> Option<&RasterBoardData> {
        match &self.content {
            BoardContent::Raster(r) => Some(r),
            BoardContent::Cad(_) => None,
        }
    }

    pub fn as_raster_mut(&mut self) -> Option<&mut RasterBoardData> {
        match &mut self.content {
            BoardContent::Raster(r) => Some(r),
            BoardContent::Cad(_) => None,
        }
    }

    pub fn display_name(&self) -> &str {
        match &self.content {
            BoardContent::Cad(c) => &c.asset.name,
            BoardContent::Raster(r) => &r.asset.name,
        }
    }

    pub fn file_path(&self) -> Option<&PathBuf> {
        match &self.content {
            BoardContent::Cad(c) => c.asset.path.as_ref(),
            BoardContent::Raster(r) => r.asset.path.as_ref(),
        }
    }

    pub fn title_badge(&self) -> String {
        match &self.content {
            BoardContent::Cad(c) => c.current_space().name.clone(),
            BoardContent::Raster(r) => match r.asset.kind {
                RasterKind::Image => r.asset.format_badge.clone(),
                RasterKind::Pdf => {
                    let total = r.asset.page_count();
                    if total > 1 {
                        format!("PDF {}/{}", r.active_page + 1, total)
                    } else {
                        "PDF".to_string()
                    }
                }
            },
        }
    }

    /// 将当前 CAD 空间（Model 或 Layout）内容映射到画布单位的比例因子
    pub fn local_to_canvas_scale(&self) -> f64 {
        let Some(c) = self.as_cad() else {
            return 1.0;
        };
        let sp = c.current_space();
        let [w, h] = sp.size();
        let max_h = (h as f64).max((w as f64) * 0.25).max(1.0);
        (BOARD_BASE_HEIGHT * self.user_scale) / max_h
    }

    /// 该画板在画布坐标系中的 [宽, 高]（CAD 含适当内边距，图片/PDF 等比协调适配）
    pub fn canvas_size(&self) -> [f64; 2] {
        match &self.content {
            BoardContent::Cad(c) => {
                let sp = c.current_space();
                let [w, h] = sp.size();
                let s = self.local_to_canvas_scale();
                let pad = 1.0 + 2.0 * BOARD_MARGIN_RATIO;
                [(w as f64 * s * pad).max(140.0), (h as f64 * s * pad).max(100.0)]
            }
            BoardContent::Raster(r) => {
                let [w, h] = r.asset.page_size(r.active_page);
                let wf = (w as f64).max(1.0);
                let hf = (h as f64).max(1.0);
                let max_h = hf.max(wf * 0.25).max(1.0);
                let s = (BOARD_BASE_HEIGHT * self.user_scale) / max_h;
                [(wf * s).max(140.0), (hf * s).max(100.0)]
            }
        }
    }

    pub fn canvas_aabb(&self) -> ([f64; 2], [f64; 2]) {
        let [w, h] = self.canvas_size();
        (
            [self.canvas_center[0] - 0.5 * w, self.canvas_center[1] - 0.5 * h],
            [self.canvas_center[0] + 0.5 * w, self.canvas_center[1] + 0.5 * h],
        )
    }

    /// 画板在屏幕逻辑像素坐标系中的矩形
    pub fn screen_rect(&self, cam: &CanvasCamera, viewport: Rect) -> Rect {
        let (min_c, max_c) = self.canvas_aabb();
        let tl = cam.canvas_to_screen([min_c[0], max_c[1]], viewport);
        let br = cam.canvas_to_screen([max_c[0], min_c[1]], viewport);
        Rect::from_min_max(tl, br)
    }

    /// 画板标题栏在屏幕逻辑像素坐标系中的矩形（贴在画板外框正上方）
    pub fn title_bar_rect(&self, cam: &CanvasCamera, viewport: Rect) -> Rect {
        let r = self.screen_rect(cam, viewport);
        Rect::from_min_max(
            Pos2::new(r.min.x, r.min.y - BOARD_TITLE_HEIGHT_PX),
            Pos2::new(r.max.x, r.min.y),
        )
    }

    /// 懒上传当前光栅页面（图片 / PDF 当前页）为 egui GPU 纹理
    pub fn ensure_active_raster_texture(&mut self, ctx: &egui::Context) -> Option<TextureId> {
        let id = self.id;
        let r = self.as_raster_mut()?;
        let page_idx = r.active_page;
        let entry = r.pages.get_mut(&page_idx)?;
        if entry.texture.is_none() {
            let img = ColorImage::from_rgba_unmultiplied(
                [entry.width as usize, entry.height as usize],
                &entry.rgba,
            );
            let tex = ctx.load_texture(
                format!("zencad_raster_{}_{}", id, page_idx),
                img,
                TextureOptions::LINEAR,
            );
            entry.texture = Some(tex);
        }
        entry.texture.as_ref().map(|t| t.id())
    }

    /// 从光栅画板当前页的高清 RGBA 中按屏幕选区裁切出精确子图像（供框选截图与 Ctrl+C 复制视野）
    pub fn crop_raster_region_rgba(
        &self,
        sel_rect: Rect,
        cam: &CanvasCamera,
        viewport: Rect,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let r = self.as_raster()?;
        let entry = r.pages.get(&r.active_page)?;
        let br = self.screen_rect(cam, viewport);
        let inter = br.intersect(sel_rect);
        if inter.width() <= 1.0 || inter.height() <= 1.0 || br.width() <= 1.0 || br.height() <= 1.0 {
            return None;
        }
        let u0 = ((inter.min.x - br.min.x) / br.width()).clamp(0.0, 1.0);
        let u1 = ((inter.max.x - br.min.x) / br.width()).clamp(0.0, 1.0);
        let v0 = ((inter.min.y - br.min.y) / br.height()).clamp(0.0, 1.0);
        let v1 = ((inter.max.y - br.min.y) / br.height()).clamp(0.0, 1.0);

        let x0 = ((u0 * entry.width as f32).floor() as u32).min(entry.width.saturating_sub(1));
        let x1 = ((u1 * entry.width as f32).ceil() as u32).clamp(x0 + 1, entry.width);
        let y0 = ((v0 * entry.height as f32).floor() as u32).min(entry.height.saturating_sub(1));
        let y1 = ((v1 * entry.height as f32).ceil() as u32).clamp(y0 + 1, entry.height);

        let cw = x1 - x0;
        let ch = y1 - y0;
        let mut out = Vec::with_capacity((cw as usize) * (ch as usize) * 4);
        let stride = (entry.width as usize) * 4;
        for row in y0..y1 {
            let start = (row as usize) * stride + (x0 as usize) * 4;
            let end = start + (cw as usize) * 4;
            out.extend_from_slice(&entry.rgba[start..end]);
        }
        Some((cw, ch, out))
    }

    /// 当前 CAD 空间局部坐标 -> 屏幕逻辑像素坐标
    pub fn local_to_screen(&self, local: [f32; 2], cam: &CanvasCamera, viewport: Rect) -> Pos2 {
        let Some(c) = self.as_cad() else {
            return cam.canvas_to_screen(self.canvas_center, viewport);
        };
        let sp = c.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let s = self.local_to_canvas_scale();
        let cx = self.canvas_center[0] + (local[0] as f64 - lcx) * s;
        let cy = self.canvas_center[1] + (local[1] as f64 - lcy) * s;
        cam.canvas_to_screen([cx, cy], viewport)
    }

    /// 屏幕逻辑像素坐标 -> 当前 CAD 空间局部坐标
    pub fn screen_to_local(&self, screen_pt: Pos2, cam: &CanvasCamera, viewport: Rect) -> [f32; 2] {
        let Some(c) = self.as_cad() else {
            return [0.0, 0.0];
        };
        let sp = c.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let s = self.local_to_canvas_scale();
        let pt = cam.screen_to_canvas(screen_pt, viewport);
        [
            ((pt[0] - self.canvas_center[0]) / s + lcx) as f32,
            ((pt[1] - self.canvas_center[1]) / s + lcy) as f32,
        ]
    }

    /// 当前 CAD 画板 1 个逻辑像素对应多少空间局部单位（用于点选与捕捉容差换算）
    pub fn local_units_per_logical_px(&self, cam: &CanvasCamera) -> f32 {
        let s = self.local_to_canvas_scale() * cam.zoom;
        (1.0 / s.max(1e-9)) as f32
    }

    /// 构建传给 wgpu 的 CAD 矢量绘制请求（光栅画板直接返回 None）
    #[allow(clippy::too_many_arguments)]
    pub fn build_draw_request(
        &self,
        cam: &CanvasCamera,
        viewport: Rect,
        pixels_per_point: f32,
        target_size_px: [u32; 2],
        dark_bg: bool,
        monochrome: bool,
    ) -> Option<BoardDrawRequest> {
        let cad = self.as_cad()?;

        let board_rect = self.screen_rect(cam, viewport);
        let visible_rect = board_rect.intersect(viewport);
        if visible_rect.width() <= 1.0 || visible_rect.height() <= 1.0 {
            return None;
        }

        let clip_x0 = (visible_rect.min.x * pixels_per_point).max(0.0).floor() as u32;
        let clip_y0 = (visible_rect.min.y * pixels_per_point).max(0.0).floor() as u32;
        let clip_x1 = (visible_rect.max.x * pixels_per_point)
            .min(target_size_px[0] as f32)
            .ceil() as u32;
        let clip_y1 = (visible_rect.max.y * pixels_per_point)
            .min(target_size_px[1] as f32)
            .ceil() as u32;
        let clip_w = clip_x1.saturating_sub(clip_x0);
        let clip_h = clip_y1.saturating_sub(clip_y0);
        if clip_w == 0 || clip_h == 0 {
            return None;
        }

        let sp = cad.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let scale_px = self.local_to_canvas_scale() * cam.zoom * (pixels_per_point as f64);

        let board_center_px = cam.canvas_to_screen(self.canvas_center, viewport);
        let bcx_px = board_center_px.x as f64 * (pixels_per_point as f64);
        let bcy_px = board_center_px.y as f64 * (pixels_per_point as f64);

        let row0 = [scale_px as f32, 0.0, (bcx_px - scale_px * lcx) as f32, 0.0];
        let row1 = [0.0, -(scale_px as f32), (bcy_px + scale_px * lcy) as f32, 0.0];

        let vis_u32: Vec<u32> = cad.layer_visible.iter().map(|&v| u32::from(v)).collect();

        // 若是 Layout 空间，生成各 PaperViewport 零复制裁剪子通道
        let mut vp_subs = Vec::new();
        if !sp.is_model && !sp.viewports.is_empty() {
            let model_origin = cad.asset.spaces[0].origin;
            for vp in &sp.viewports {
                let x0 = (row0[0] * (vp.center[0] - vp.width * 0.5) + row0[2]).max(clip_x0 as f32);
                let x1 = (row0[0] * (vp.center[0] + vp.width * 0.5) + row0[2]).min(clip_x1 as f32);
                let y_top = (row1[1] * (vp.center[1] + vp.height * 0.5) + row1[2]).max(clip_y0 as f32);
                let y_bot = (row1[1] * (vp.center[1] - vp.height * 0.5) + row1[2]).min(clip_y1 as f32);
                let cw = (x1 - x0).max(0.0).round() as u32;
                let ch = (y_bot - y_top).max(0.0).round() as u32;
                if cw == 0 || ch == 0 {
                    continue;
                }

                let vp_scale = (vp.height * (scale_px as f32)) / (vp.view_height.max(1e-6) as f32);
                let mcx = (vp.model_center[0] - model_origin[0]) as f32;
                let mcy = (vp.model_center[1] - model_origin[1]) as f32;
                let pcx = row0[0] * vp.center[0] + row0[2];
                let pcy = row1[1] * vp.center[1] + row1[2];
                let cos = (vp.twist_angle as f32).cos();
                let sin = (vp.twist_angle as f32).sin();

                let m0x = vp_scale * cos;
                let m0y = -vp_scale * sin;
                let m1x = -vp_scale * sin;
                let m1y = -vp_scale * cos;
                let m0z = pcx - (m0x * mcx + m0y * mcy);
                let m1z = pcy - (m1x * mcx + m1y * mcy);

                let mut vp_vis = vis_u32.clone();
                for &frozen_idx in &vp.frozen_layers {
                    if let Some(slot) = vp_vis.get_mut(frozen_idx as usize) {
                        *slot = 0;
                    }
                }

                vp_subs.push(ViewportDrawSubpass {
                    clip_rect_px: [x0.round() as u32, y_top.round() as u32, cw, ch],
                    model_to_px_row0: [m0x, m0y, m0z, 0.0],
                    model_to_px_row1: [m1x, m1y, m1z, 0.0],
                    model_to_px_scale: vp_scale,
                    layer_visible: vp_vis,
                });
            }
        }

        Some(BoardDrawRequest {
            doc_id: self.id,
            space_idx: cad.active_space.min(cad.asset.spaces.len().saturating_sub(1)),
            world_to_px_row0: row0,
            world_to_px_row1: row1,
            world_to_px_scale: scale_px as f32,
            clip_rect_px: [clip_x0, clip_y0, clip_w, clip_h],
            layer_visible: vis_u32,
            highlight_entity: cad.selected_entity,
            highlight_layer: cad.selected_layer.and_then(|l| u16::try_from(l).ok()),
            dark_bg,
            monochrome,
            min_line_px: (1.15 * pixels_per_point).max(1.0),
            viewports: vp_subs,
        })
    }
}

/// 货架自适应排版核心布局计算：按输入尺寸顺序计算每个画板的中心坐标
/// - 严格保持传入顺序（即进入 ZenCAD 的先后顺序）
/// - 按总面积与 16:10 宽屏比例自动推导行宽，宽扁展开图、PDF 与图片紧凑混排、留白最少
/// - 同行画板顶部齐平，使每行画板标题栏连成水平直线
pub fn compute_shelf_layout(sizes: &[[f64; 2]], origin_top_left: [f64; 2]) -> Vec<[f64; 2]> {
    if sizes.is_empty() {
        return Vec::new();
    }
    const GAP_X: f64 = 76.0;
    const GAP_Y: f64 = 96.0;
    const TARGET_ASPECT: f64 = 1.6;
    const ROW_FLEX: f64 = 1.12;

    let mut total_area = 0.0_f64;
    let mut max_w = 0.0_f64;
    for &[w, h] in sizes {
        total_area += (w + GAP_X) * (h + GAP_Y);
        if w > max_w {
            max_w = w;
        }
    }
    let target_row_w = (total_area * TARGET_ASPECT).sqrt().max(max_w);
    let max_row_w = target_row_w * ROW_FLEX;

    let mut centers = Vec::with_capacity(sizes.len());
    let mut cur_x = origin_top_left[0];
    let mut cur_y = origin_top_left[1];
    let mut row_w = 0.0_f64;
    let mut row_max_h = 0.0_f64;
    let mut in_row = 0usize;

    for &[w, h] in sizes {
        if in_row > 0 && row_w + GAP_X + w > max_row_w {
            cur_x = origin_top_left[0];
            cur_y -= row_max_h + GAP_Y;
            row_w = 0.0;
            row_max_h = 0.0;
            in_row = 0;
        }
        if in_row > 0 {
            cur_x += GAP_X;
            row_w += GAP_X;
        }
        centers.push([cur_x + 0.5 * w, cur_y - 0.5 * h]);
        cur_x += w;
        row_w += w;
        row_max_h = row_max_h.max(h);
        in_row += 1;
    }

    centers
}

/// 将多张画板按进入先后顺序进行行宽自适应紧凑排版（不重叠、顶部齐平、留白最少）
pub fn arrange_boards_grid(boards: &mut [DrawingBoard]) {
    if boards.is_empty() {
        return;
    }
    let sizes: Vec<[f64; 2]> = boards.iter().map(|b| b.canvas_size()).collect();
    let centers = compute_shelf_layout(&sizes, [0.0, 0.0]);
    for (b, c) in boards.iter_mut().zip(centers) {
        b.canvas_center = c;
    }
}

/// 仅对选中的一组画板在其当前左上角原地紧凑重排（不影响未选中的画板）
pub fn arrange_subset_in_place(boards: &mut [DrawingBoard], selected_ids: &[u64]) {
    let indices: Vec<usize> = boards
        .iter()
        .enumerate()
        .filter(|(_, b)| selected_ids.contains(&b.id))
        .map(|(i, _)| i)
        .collect();
    if indices.len() < 2 {
        return;
    }
    let mut min_x = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut sizes = Vec::with_capacity(indices.len());
    for &i in &indices {
        let (bmin, bmax) = boards[i].canvas_aabb();
        min_x = min_x.min(bmin[0]);
        max_y = max_y.max(bmax[1]);
        sizes.push(boards[i].canvas_size());
    }
    let centers = compute_shelf_layout(&sizes, [min_x, max_y]);
    for (i, c) in indices.into_iter().zip(centers) {
        boards[i].canvas_center = c;
    }
}

/// 将新拖入的一批画板整齐排布在已有画布的最右侧（不打乱用户已摆好的图纸）
pub fn arrange_new_batch_beside(boards: &mut [DrawingBoard], new_ids: &[u64]) {
    let new_indices: Vec<usize> = boards
        .iter()
        .enumerate()
        .filter(|(_, b)| new_ids.contains(&b.id))
        .map(|(i, _)| i)
        .collect();
    if new_indices.is_empty() {
        return;
    }
    let mut has_existing = false;
    let mut max_right = f64::NEG_INFINITY;
    let mut max_top = f64::NEG_INFINITY;
    for b in boards.iter() {
        if new_ids.contains(&b.id) {
            continue;
        }
        has_existing = true;
        let (_, bmax) = b.canvas_aabb();
        max_right = max_right.max(bmax[0]);
        max_top = max_top.max(bmax[1]);
    }
    let origin = if has_existing {
        [max_right + 110.0, max_top]
    } else {
        [0.0, 0.0]
    };
    let sizes: Vec<[f64; 2]> = new_indices.iter().map(|&i| boards[i].canvas_size()).collect();
    let centers = compute_shelf_layout(&sizes, origin);
    for (i, c) in new_indices.into_iter().zip(centers) {
        boards[i].canvas_center = c;
    }
}

/// 计算新增单张画板的推荐放置位置（放在当前最右侧画板旁边）
pub fn next_board_placement(boards: &[DrawingBoard], new_size: [f64; 2]) -> [f64; 2] {
    if boards.is_empty() {
        return [0.0, 0.0];
    }
    let mut max_right = f64::NEG_INFINITY;
    let mut ref_y = 0.0;
    for b in boards {
        let (_, max_c) = b.canvas_aabb();
        if max_c[0] > max_right {
            max_right = max_c[0];
            ref_y = b.canvas_center[1];
        }
    }
    [max_right + 90.0 + 0.5 * new_size[0], ref_y]
}

pub fn fit_camera_to_board(cam: &mut CanvasCamera, board: &DrawingBoard, viewport: Rect) {
    let [w, h] = board.canvas_size();
    let avail = Vec2::new((viewport.width() - 48.0).max(100.0), (viewport.height() - 80.0).max(100.0));
    cam.center = board.canvas_center;
    cam.zoom = ((avail.x as f64) / w).min((avail.y as f64) / h).clamp(0.02, 100.0);
}

pub fn fit_camera_to_all(cam: &mut CanvasCamera, boards: &[DrawingBoard], viewport: Rect) {
    if boards.is_empty() {
        *cam = CanvasCamera::default();
        return;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for b in boards {
        let (bmin, bmax) = b.canvas_aabb();
        min_x = min_x.min(bmin[0]);
        min_y = min_y.min(bmin[1]);
        max_x = max_x.max(bmax[0]);
        max_y = max_y.max(bmax[1]);
    }
    let w = (max_x - min_x).max(100.0);
    let h = (max_y - min_y).max(100.0);
    let avail = Vec2::new((viewport.width() - 64.0).max(100.0), (viewport.height() - 96.0).max(100.0));
    cam.center = [0.5 * (min_x + max_x), 0.5 * (min_y + max_y)];
    cam.zoom = ((avail.x as f64) / w).min((avail.y as f64) / h).clamp(0.02, 100.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shelf_layout_preserves_order_and_no_overlap() {
        // 混合长条钣金展开件、方形件、标准 A3 图框 / PDF / 图片
        let sizes = vec![
            [1200.0, 180.0],
            [520.0, 520.0],
            [740.0, 520.0],
            [740.0, 520.0],
            [1100.0, 220.0],
            [600.0, 480.0],
        ];
        let centers = compute_shelf_layout(&sizes, [0.0, 0.0]);
        assert_eq!(centers.len(), sizes.len());

        for i in 0..sizes.len() {
            let (ax0, ay0) = (centers[i][0] - 0.5 * sizes[i][0], centers[i][1] - 0.5 * sizes[i][1]);
            let (ax1, ay1) = (centers[i][0] + 0.5 * sizes[i][0], centers[i][1] + 0.5 * sizes[i][1]);
            for j in (i + 1)..sizes.len() {
                let (bx0, by0) = (centers[j][0] - 0.5 * sizes[j][0], centers[j][1] - 0.5 * sizes[j][1]);
                let (bx1, by1) = (centers[j][0] + 0.5 * sizes[j][0], centers[j][1] + 0.5 * sizes[j][1]);
                let overlap = ax0 < bx1 && ax1 > bx0 && ay0 < by1 && ay1 > by0;
                assert!(!overlap, "boards {} and {} overlap", i, j);
            }
        }

        for i in 1..sizes.len() {
            let prev_top = centers[i - 1][1] + 0.5 * sizes[i - 1][1];
            let cur_top = centers[i][1] + 0.5 * sizes[i][1];
            if (prev_top - cur_top).abs() < 1e-6 {
                assert!(centers[i][0] > centers[i - 1][0]);
            } else {
                assert!(cur_top < prev_top);
            }
        }
    }
}
