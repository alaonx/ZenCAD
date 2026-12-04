use std::sync::Arc;

use cad_core::{CadSpace, DrawingAsset};
use cad_render::{BoardDrawRequest, ViewportDrawSubpass};
use eframe::egui::{Pos2, Rect, Vec2};

/// 画板在无限画布中的标准显示高度（画布单位）
pub const BOARD_BASE_HEIGHT: f64 = 520.0;
pub const BOARD_MARGIN_RATIO: f64 = 0.04;
pub const BOARD_TITLE_HEIGHT_PX: f32 = 26.0;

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

/// 无限画布中的单张图纸画板
pub struct DrawingBoard {
    pub id: u64,
    pub asset: Arc<DrawingAsset>,
    /// 画板中心在无限画布中的位置
    pub canvas_center: [f64; 2],
    /// 画板在无限画布中的整体缩放（1.0 = 标准高度 BOARD_BASE_HEIGHT）
    pub user_scale: f64,
    /// 当前显示的空间索引（0 = Model，>=1 = Layout）
    pub active_space: usize,
    /// 每张画板独立的图层显隐表
    pub layer_visible: Vec<bool>,
    /// 当前点选中的实体索引
    pub selected_entity: Option<u32>,
    /// 当前在左侧图层栏单击选中的图层索引
    pub selected_layer: Option<usize>,
}

impl DrawingBoard {
    pub fn new(id: u64, asset: Arc<DrawingAsset>, canvas_center: [f64; 2]) -> Self {
        let layer_visible = asset.layers.iter().map(|l| l.default_visible).collect();
        Self {
            id,
            asset,
            canvas_center,
            user_scale: 1.0,
            active_space: 0,
            layer_visible,
            selected_entity: None,
            selected_layer: None,
        }
    }

    pub fn current_space(&self) -> &CadSpace {
        let idx = self.active_space.min(self.asset.spaces.len().saturating_sub(1));
        &self.asset.spaces[idx]
    }

    /// 将当前空间（Model 或 Layout）内容映射到画布单位的比例因子
    pub fn local_to_canvas_scale(&self) -> f64 {
        let sp = self.current_space();
        let [w, h] = sp.size();
        let max_h = (h as f64).max((w as f64) * 0.25).max(1.0);
        (BOARD_BASE_HEIGHT * self.user_scale) / max_h
    }

    /// 该画板在画布坐标系中的 [宽, 高]（含适当内边距）
    pub fn canvas_size(&self) -> [f64; 2] {
        let sp = self.current_space();
        let [w, h] = sp.size();
        let s = self.local_to_canvas_scale();
        let pad = 1.0 + 2.0 * BOARD_MARGIN_RATIO;
        [(w as f64 * s * pad).max(140.0), (h as f64 * s * pad).max(100.0)]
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

    /// 当前空间局部坐标 -> 屏幕逻辑像素坐标
    pub fn local_to_screen(&self, local: [f32; 2], cam: &CanvasCamera, viewport: Rect) -> Pos2 {
        let sp = self.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let s = self.local_to_canvas_scale();
        let cx = self.canvas_center[0] + (local[0] as f64 - lcx) * s;
        let cy = self.canvas_center[1] + (local[1] as f64 - lcy) * s;
        cam.canvas_to_screen([cx, cy], viewport)
    }

    /// 屏幕逻辑像素坐标 -> 当前空间局部坐标
    pub fn screen_to_local(&self, screen_pt: Pos2, cam: &CanvasCamera, viewport: Rect) -> [f32; 2] {
        let sp = self.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let s = self.local_to_canvas_scale();
        let c = cam.screen_to_canvas(screen_pt, viewport);
        [
            ((c[0] - self.canvas_center[0]) / s + lcx) as f32,
            ((c[1] - self.canvas_center[1]) / s + lcy) as f32,
        ]
    }

    /// 当前画板 1 个逻辑像素对应多少空间局部单位（用于点选与捕捉容差换算）
    pub fn local_units_per_logical_px(&self, cam: &CanvasCamera) -> f32 {
        let s = self.local_to_canvas_scale() * cam.zoom;
        (1.0 / s.max(1e-9)) as f32
    }

    /// 构建传给 wgpu 的绘制请求（物理像素坐标，自动完成屏幕视锥剔除与 Layout 视口计算）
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

        let sp = self.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let scale_px = self.local_to_canvas_scale() * cam.zoom * (pixels_per_point as f64);

        let board_center_px = cam.canvas_to_screen(self.canvas_center, viewport);
        let bcx_px = board_center_px.x as f64 * (pixels_per_point as f64);
        let bcy_px = board_center_px.y as f64 * (pixels_per_point as f64);

        // sx_px = scale_px * (lx - lcx) + bcx_px
        // sy_px = -scale_px * (ly - lcy) + bcy_px
        let row0 = [scale_px as f32, 0.0, (bcx_px - scale_px * lcx) as f32, 0.0];
        let row1 = [0.0, -(scale_px as f32), (bcy_px + scale_px * lcy) as f32, 0.0];

        let vis_u32: Vec<u32> = self.layer_visible.iter().map(|&v| u32::from(v)).collect();

        // 若是 Layout 空间，生成各 PaperViewport 零复制裁剪子通道
        let mut vp_subs = Vec::new();
        if !sp.is_model && !sp.viewports.is_empty() {
            let model_origin = self.asset.spaces[0].origin;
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
            space_idx: self.active_space.min(self.asset.spaces.len().saturating_sub(1)),
            world_to_px_row0: row0,
            world_to_px_row1: row1,
            world_to_px_scale: scale_px as f32,
            clip_rect_px: [clip_x0, clip_y0, clip_w, clip_h],
            layer_visible: vis_u32,
            highlight_entity: self.selected_entity,
            highlight_layer: self.selected_layer.and_then(|l| u16::try_from(l).ok()),
            dark_bg,
            monochrome,
            min_line_px: (1.15 * pixels_per_point).max(1.0),
            viewports: vp_subs,
        })
    }
}

/// 将多张画板按整洁网格自动排布（不重叠、间距舒朗）
pub fn arrange_boards_grid(boards: &mut [DrawingBoard]) {
    if boards.is_empty() {
        return;
    }
    let cols = (boards.len() as f64).sqrt().ceil().max(1.0) as usize;
    let gap_x = 90.0;
    let gap_y = 110.0;

    let mut cur_x = 0.0;
    let mut cur_y = 0.0;
    let mut row_max_h = 0.0_f64;

    for (i, b) in boards.iter_mut().enumerate() {
        let [w, h] = b.canvas_size();
        let col = i % cols;
        if col == 0 && i > 0 {
            cur_x = 0.0;
            cur_y -= row_max_h + gap_y;
            row_max_h = 0.0;
        }
        b.canvas_center = [cur_x + 0.5 * w, cur_y - 0.5 * h];
        cur_x += w + gap_x;
        row_max_h = row_max_h.max(h);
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
