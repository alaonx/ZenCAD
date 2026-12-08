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

/// 将一组画板按给定顺序横向连续排成单行（顶部齐平、间距统一、不重叠）
pub fn arrange_boards_row(boards: &mut [DrawingBoard]) {
    const GAP_X: f64 = 80.0;
    if boards.is_empty() {
        return;
    }
    let mut cur_x = 0.0;
    let top_y = 0.0;
    for (idx, b) in boards.iter_mut().enumerate() {
        let [w, h] = b.canvas_size();
        if idx > 0 {
            cur_x += GAP_X;
        }
        b.canvas_center = [cur_x + 0.5 * w, top_y - 0.5 * h];
        cur_x += w;
    }
}

/// 将多张画板按进入先后顺序进行行宽自适应紧凑网格排版（不重叠、顶部齐平、留白最少）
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

/// 将一组画板按现有画布位置从上到下归簇成行，每行内按 X 从左到右排序
fn group_existing_into_rows(boards: &[DrawingBoard], existing_indices: &[usize]) -> Vec<Vec<usize>> {
    if existing_indices.is_empty() {
        return Vec::new();
    }
    let avg_h = existing_indices
        .iter()
        .map(|&i| boards[i].canvas_size()[1])
        .sum::<f64>()
        / (existing_indices.len() as f64);
    let row_tol = (avg_h * 0.45).max(60.0);

    // 按画板顶部 Y 降序（高处在前）、再按左边缘 X 升序排列
    let mut sorted: Vec<(usize, f64, f64)> = existing_indices
        .iter()
        .map(|&i| {
            let (bmin, bmax) = boards[i].canvas_aabb();
            (i, bmax[1], bmin[0])
        })
        .collect();
    sorted.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut rows: Vec<(f64, Vec<(usize, f64)>)> = Vec::new();
    for (idx, top_y, left_x) in sorted {
        if let Some((row_top, items)) = rows.last_mut() {
            if (*row_top - top_y).abs() <= row_tol {
                items.push((idx, left_x));
                continue;
            }
        }
        rows.push((top_y, vec![(idx, left_x)]));
    }

    rows.into_iter()
        .map(|(_, mut items)| {
            items.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            items.into_iter().map(|(i, _)| i).collect()
        })
        .collect()
}

/// 将新拖入的一批画板横向连续排布在已有画布正下方：
/// - 若本批数量与上方最末行（及连续同数量行）一致，则自动按列槽居中对齐，确保宽窄不一时也能 1 对 1 上下正对且零重叠；
/// - 否则在正下方从已有画布最左边缘开始横向连续排成一行（顶部齐平）。
pub fn arrange_new_batch_below(boards: &mut [DrawingBoard], new_ids: &[u64]) {
    const GAP_X: f64 = 80.0;
    const GAP_Y: f64 = 120.0;

    let new_indices: Vec<usize> = boards
        .iter()
        .enumerate()
        .filter(|(_, b)| new_ids.contains(&b.id))
        .map(|(i, _)| i)
        .collect();
    if new_indices.is_empty() {
        return;
    }

    let existing_indices: Vec<usize> = boards
        .iter()
        .enumerate()
        .filter(|(_, b)| !new_ids.contains(&b.id))
        .map(|(i, _)| i)
        .collect();

    if existing_indices.is_empty() {
        let mut cur_x = 0.0;
        for (k, &i) in new_indices.iter().enumerate() {
            let [w, h] = boards[i].canvas_size();
            if k > 0 {
                cur_x += GAP_X;
            }
            boards[i].canvas_center = [cur_x + 0.5 * w, -0.5 * h];
            cur_x += w;
        }
        return;
    }

    let mut existing_min_x = f64::INFINITY;
    let mut existing_min_y = f64::INFINITY;
    for &i in &existing_indices {
        let (bmin, _) = boards[i].canvas_aabb();
        existing_min_x = existing_min_x.min(bmin[0]);
        existing_min_y = existing_min_y.min(bmin[1]);
    }
    let new_top_y = existing_min_y - GAP_Y;
    let cols = new_indices.len();

    // 从已有画布最底行向上收集所有与本批列数完全一致的连续行，做严格按列槽居中对齐
    let existing_rows = group_existing_into_rows(boards, &existing_indices);
    let mut aligned_rows: Vec<Vec<usize>> = Vec::new();
    for row in existing_rows.into_iter().rev() {
        if row.len() == cols {
            aligned_rows.push(row);
        } else {
            break;
        }
    }

    if !aligned_rows.is_empty() {
        aligned_rows.reverse();

        // 计算参与列对齐的已有行原本最左边界，保持整体左缘稳定
        let mut origin_x = f64::INFINITY;
        for row in &aligned_rows {
            if let Some(&first_idx) = row.first() {
                let (bmin, _) = boards[first_idx].canvas_aabb();
                origin_x = origin_x.min(bmin[0]);
            }
        }
        if !origin_x.is_finite() {
            origin_x = existing_min_x;
        }

        // 每列取所有参与行（含新批）中的最大宽度作为列槽宽度，确保绝对零重叠
        let mut col_widths = vec![0.0f64; cols];
        for row in &aligned_rows {
            for (c, &bi) in row.iter().enumerate() {
                col_widths[c] = col_widths[c].max(boards[bi].canvas_size()[0]);
            }
        }
        for (c, &bi) in new_indices.iter().enumerate() {
            col_widths[c] = col_widths[c].max(boards[bi].canvas_size()[0]);
        }

        // 计算每列水平中心 X
        let mut col_centers_x = Vec::with_capacity(cols);
        let mut cur_x = origin_x;
        for (c, &cw) in col_widths.iter().enumerate() {
            if c > 0 {
                cur_x += GAP_X;
            }
            col_centers_x.push(cur_x + 0.5 * cw);
            cur_x += cw;
        }

        // 已有参与行保持各自原本垂直位置，仅将 X 对齐到对应列槽中心
        for row in &aligned_rows {
            for (c, &bi) in row.iter().enumerate() {
                boards[bi].canvas_center[0] = col_centers_x[c];
            }
        }
        // 新批放置于正下方，顶部齐平且水平精准对准列槽中心
        for (c, &bi) in new_indices.iter().enumerate() {
            let h = boards[bi].canvas_size()[1];
            boards[bi].canvas_center = [col_centers_x[c], new_top_y - 0.5 * h];
        }
    } else {
        // 数量不同时：不改动原有画板，在正下方左端对齐横向连续排成一行
        let mut cur_x = existing_min_x;
        for (k, &bi) in new_indices.iter().enumerate() {
            let [w, h] = boards[bi].canvas_size();
            if k > 0 {
                cur_x += GAP_X;
            }
            boards[bi].canvas_center = [cur_x + 0.5 * w, new_top_y - 0.5 * h];
            cur_x += w;
        }
    }
}

/// 计算新增单张画板的推荐放置位置（放在当前最右侧画板旁边且顶部齐平）
pub fn next_board_placement(boards: &[DrawingBoard], new_size: [f64; 2]) -> [f64; 2] {
    if boards.is_empty() {
        return [0.0, -0.5 * new_size[1]];
    }
    let mut max_right = f64::NEG_INFINITY;
    let mut ref_top = 0.0;
    for b in boards {
        let (_, max_c) = b.canvas_aabb();
        if max_c[0] > max_right {
            max_right = max_c[0];
            ref_top = max_c[1];
        }
    }
    [max_right + 80.0 + 0.5 * new_size[0], ref_top - 0.5 * new_size[1]]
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

    fn mock_raster_board(id: u64, w: f32, h: f32) -> DrawingBoard {
        let asset = RasterAsset {
            kind: RasterKind::Image,
            format_badge: "PNG".to_string(),
            name: format!("item_{}.png", id),
            path: None,
            page_sizes: vec![[w, h]],
            load_ms: 1.0,
        };
        let page = RasterPageData {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
        };
        DrawingBoard::new_raster(id, asset, 0, page, [0.0, 0.0])
    }

    fn assert_no_overlap(boards: &[DrawingBoard]) {
        for i in 0..boards.len() {
            let (amin, amax) = boards[i].canvas_aabb();
            for j in (i + 1)..boards.len() {
                let (bmin, bmax) = boards[j].canvas_aabb();
                let overlap =
                    amin[0] < bmax[0] && amax[0] > bmin[0] && amin[1] < bmax[1] && amax[1] > bmin[1];
                assert!(
                    !overlap,
                    "board {} ({:?}..{:?}) overlaps board {} ({:?}..{:?})",
                    boards[i].id, amin, amax, boards[j].id, bmin, bmax
                );
            }
        }
    }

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

    #[test]
    fn test_horizontal_row_and_same_count_column_alignment() {
        // 第 1 批：3 张宽窄不同的图纸，横向连续排成第 1 行（顶部齐平）
        let mut boards = vec![
            mock_raster_board(1, 500.0, 500.0),   // 方形
            mock_raster_board(2, 1000.0, 400.0),  // 宽图
            mock_raster_board(3, 400.0, 600.0),   // 竖图
        ];
        arrange_boards_row(&mut boards);
        assert_no_overlap(&boards);
        for i in 1..3 {
            assert!(boards[i].canvas_center[0] > boards[i - 1].canvas_center[0]);
            let (_, prev_max) = boards[i - 1].canvas_aabb();
            let (_, cur_max) = boards[i].canvas_aabb();
            assert!((prev_max[1] - cur_max[1]).abs() < 1e-6);
        }

        // 第 2 批：同样 3 张，但第 1 列极宽（长条展开件）、第 2 列极窄 -> 自动按列槽居中对齐且绝不重叠
        boards.push(mock_raster_board(4, 1400.0, 350.0));
        boards.push(mock_raster_board(5, 400.0, 500.0));
        boards.push(mock_raster_board(6, 900.0, 500.0));
        arrange_new_batch_below(&mut boards, &[4, 5, 6]);
        assert_no_overlap(&boards);

        for col in 0..3 {
            let x_top = boards[col].canvas_center[0];
            let x_bot = boards[col + 3].canvas_center[0];
            assert!(
                (x_top - x_bot).abs() < 1e-6,
                "col {} misaligned: top={} bot={}",
                col,
                x_top,
                x_bot
            );
            assert!(boards[col + 3].canvas_center[1] < boards[col].canvas_center[1]);
        }

        // 第 3 批：继续拖入同样 3 张 -> 三行全部按 3 列严格居中对齐且零重叠
        boards.push(mock_raster_board(7, 600.0, 600.0));
        boards.push(mock_raster_board(8, 1200.0, 400.0));
        boards.push(mock_raster_board(9, 500.0, 500.0));
        arrange_new_batch_below(&mut boards, &[7, 8, 9]);
        assert_no_overlap(&boards);

        for col in 0..3 {
            let x1 = boards[col].canvas_center[0];
            let x2 = boards[col + 3].canvas_center[0];
            let x3 = boards[col + 6].canvas_center[0];
            assert!((x1 - x2).abs() < 1e-6 && (x2 - x3).abs() < 1e-6);
            assert!(boards[col + 6].canvas_center[1] < boards[col + 3].canvas_center[1]);
        }
    }

    #[test]
    fn test_different_count_batch_below_and_single_append_right() {
        let mut boards = vec![
            mock_raster_board(1, 800.0, 500.0),
            mock_raster_board(2, 800.0, 500.0),
            mock_raster_board(3, 800.0, 500.0),
        ];
        arrange_boards_row(&mut boards);
        let orig_row1: Vec<[f64; 2]> = boards.iter().map(|b| b.canvas_center).collect();

        // 追加不同数量的 2 张：不移动第 1 行，在正下方左对齐横排
        boards.push(mock_raster_board(4, 600.0, 500.0));
        boards.push(mock_raster_board(5, 700.0, 500.0));
        arrange_new_batch_below(&mut boards, &[4, 5]);
        assert_no_overlap(&boards);

        for i in 0..3 {
            assert_eq!(boards[i].canvas_center, orig_row1[i]);
        }
        let (r1_min, _) = boards[0].canvas_aabb();
        let (r2_min, _) = boards[3].canvas_aabb();
        assert!((r1_min[0] - r2_min[0]).abs() < 1e-6);
        assert!(boards[4].canvas_center[0] > boards[3].canvas_center[0]);

        // 1A 规则：单张追加到当前最右侧且顶部齐平
        let mut single = mock_raster_board(6, 500.0, 400.0);
        single.canvas_center = next_board_placement(&boards, single.canvas_size());
        let (_, rightmost_max) = boards[2].canvas_aabb();
        let (s_min, s_max) = single.canvas_aabb();
        assert!(s_min[0] > rightmost_max[0]);
        assert!((s_max[1] - rightmost_max[1]).abs() < 1e-6);
        boards.push(single);
        assert_no_overlap(&boards);
    }
}
