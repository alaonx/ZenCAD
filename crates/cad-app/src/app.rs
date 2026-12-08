use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use cad_core::{
    compute_diff_asset, find_snap_point, hit_test_space, load_drawing_with_options,
    measure_distance, measure_polygon_area, search_texts_in_space, DiffAlignMode, DiffOptions,
    DrawingAsset, DrawingUnits, LoadOptions, SnapKind, TextMatch, DIFF_LAYER_ADDED,
    DIFF_LAYER_REMOVED, DIFF_LAYER_UNCHANGED,
};
use cad_export::{export_space_to_pdf, PdfExportOptions};
use cad_render::{
    decode_png_rgba, export_space_to_png, load_system_cjk_font, render_space_to_rgba,
    BoardDrawRequest, CadRenderer, ExportStyle, FontVec, PngExportOptions,
};
use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Stroke, StrokeKind, Vec2};
use eframe::egui_wgpu;
use eframe::wgpu;

use crate::canvas::{
    arrange_boards_grid, arrange_boards_row, arrange_new_batch_below, arrange_subset_in_place,
    fit_camera_to_all, fit_camera_to_board, next_board_placement, BoardContent, CanvasCamera,
    DrawingBoard,
};
use crate::media::{
    is_cad_extension, is_image_extension, is_pdf_extension, is_supported_board_file,
    load_image_file, load_pdf_file, render_pdf_page, RasterAsset, RasterKind, RasterPageData,
};
use crate::shell_ext::sync_native_titlebar_theme;
use crate::single_instance::SingleInstanceGuard;
use crate::theme::{
    apply_zencad_theme, layer_check, mini_icon_btn, paint_canvas_dot_grid, section_header,
    segment_tab, segment_tab_key, subtle_vsep, toolbar_btn, toolbar_toggle, ThemePalette,
};
use crate::updater::{check_latest_release, UpdateCheckResult};
use crate::workspace_io::{AppSettings, BoardSnapshot, WorkspaceSnapshot};

const APP_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const APP_LICENSE: &str = "Apache-2.0";
const APP_TAGLINE: &str = "极致轻量、秒开即用的 CAD 无限画布看图器";
const APP_PRIVACY_NOTE: &str = "完全本地离线 · 图纸数据不上传";
const GITHUB_REPO_URL: &str = "https://github.com/alaonx/ZenCAD";
const GITHUB_ISSUES_URL: &str = "https://github.com/alaonx/ZenCAD/issues";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AboutTab {
    About,
    Shortcuts,
}

#[derive(Debug, Clone)]
enum UpdateUiState {
    Idle,
    Checking,
    Done(UpdateCheckResult),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolMode {
    Select,
    MeasureDistance,
    MeasureArea,
    SnipClipboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Png,
    Pdf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportScope {
    FullExtents,
    CurrentView,
}

#[derive(Debug, Clone)]
struct MeasureDistanceState {
    board_id: u64,
    space_idx: usize,
    p0: [f32; 2],
    p1: Option<[f32; 2]>,
}

#[derive(Debug, Clone)]
struct MeasureAreaState {
    board_id: u64,
    space_idx: usize,
    points: Vec<[f32; 2]>,
    closed: bool,
}

#[derive(Debug, Clone)]
struct GlobalTextHit {
    board_id: u64,
    board_name: String,
    layer_name: String,
    space_name: String,
    matched: TextMatch,
}

#[derive(Debug, Clone, Copy)]
struct HighlightBox {
    board_id: u64,
    space_idx: usize,
    min: [f32; 2],
    max: [f32; 2],
}

enum BgMessage {
    CadLoaded {
        load_seq: u64,
        asset: Arc<DrawingAsset>,
        restore: Option<BoardSnapshot>,
    },
    RasterLoaded {
        load_seq: u64,
        asset: RasterAsset,
        initial_page: usize,
        page_data: RasterPageData,
        restore: Option<BoardSnapshot>,
    },
    PdfPageReady {
        board_id: u64,
        page_idx: usize,
        page_data: RasterPageData,
    },
    PdfPageFailed {
        board_id: u64,
        page_idx: usize,
        err: String,
    },
    Failed(PathBuf, String),
}

struct CadPaintCallback {
    requests: Vec<BoardDrawRequest>,
    pending_uploads: Vec<(u64, Arc<DrawingAsset>)>,
    pending_removals: Vec<u64>,
}

impl egui_wgpu::CallbackTrait for CadPaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(renderer) = callback_resources.get_mut::<CadRenderer>() {
            for id in &self.pending_removals {
                renderer.remove_doc(*id);
            }
            for (id, asset) in &self.pending_uploads {
                if !renderer.has_doc(*id) {
                    renderer.upload_doc(device, queue, *id, asset);
                }
            }
            renderer.prepare_frame(
                device,
                Some(egui_encoder),
                screen_descriptor.size_in_pixels,
                &self.requests,
            );
        }
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(renderer) = callback_resources.get::<CadRenderer>() {
            renderer.paint(render_pass, info.screen_size_px);
        }
    }
}

pub struct CadViewerApp {
    boards: Vec<DrawingBoard>,
    next_board_id: u64,
    active_board_id: Option<u64>,
    camera: CanvasCamera,
    last_canvas_rect: Rect,
    needs_initial_fit: bool,

    // GPU 同步队列
    pending_gpu_uploads: Vec<(u64, Arc<DrawingAsset>)>,
    pending_gpu_removals: Vec<u64>,
    cjk_font: Option<Arc<FontVec>>,

    // 后台解析通道与入场保序自动排版批次状态
    bg_tx: Sender<BgMessage>,
    bg_rx: Receiver<BgMessage>,
    loading_count: usize,
    next_load_seq: u64,
    pending_batch_ids: Vec<u64>,
    pending_batch_from_empty: bool,

    // 视图与交互状态
    tool: ToolMode,
    dark_theme: bool,
    monochrome_preview: bool,
    osnap_enabled: bool,
    ortho_enabled: bool,
    display_unit: DrawingUnits,
    show_left_panel: bool,
    show_search_panel: bool,
    layer_filter: String,

    // 拖拽画板移动与多选框选
    dragging_board: Option<(u64, [f64; 2])>,
    selected_boards: Vec<u64>,
    marquee_drag_start: Option<Pos2>,
    marquee_base_selection: Vec<u64>,
    show_clear_all_dialog: bool,

    // 测量与捕捉状态
    hover_world_coord: Option<(String, [f64; 2])>,
    hover_snap: Option<(u64, [f32; 2], SnapKind)>,
    measure_dist: Option<MeasureDistanceState>,
    measure_area: Option<MeasureAreaState>,
    entity_area_toast: Option<String>,

    // 文字搜索状态
    search_query: String,
    search_all_boards: bool,
    search_results: Vec<GlobalTextHit>,
    search_highlight: Option<HighlightBox>,
    focus_search_input: bool,

    // 导出弹窗状态
    show_export_dialog: bool,
    export_format: ExportFormat,
    export_scope: ExportScope,
    export_style: ExportStyle,
    export_png_dim: u32,
    export_pdf_mm: f32,

    // v0.2: 叠图比对 (Diff) 状态
    show_diff_dialog: bool,
    diff_base_board: Option<u64>,
    diff_target_board: Option<u64>,
    diff_align: DiffAlignMode,
    diff_tolerance: f64,

    // v0.2: 框选截图到剪贴板 & 智能 Ctrl+C
    snip_drag_start: Option<Pos2>,
    pending_snip_rect: Option<Rect>,
    pending_copy_active_view: bool,

    // 工作台持久化、单实例守卫、品牌图标与极简模式
    settings: AppSettings,
    brand_icon_tex: Option<egui::TextureHandle>,
    instance_guard: SingleInstanceGuard,
    zen_mode: bool,
    titlebar_synced: bool,

    // 关于 ZenCAD 与快捷键速查弹窗（含手动版本检查状态）
    show_about_dialog: bool,
    about_tab: AboutTab,
    update_state: UpdateUiState,
    update_rx: Option<Receiver<UpdateCheckResult>>,

    // 底部提示消息
    status_toast: Option<String>,
}

impl CadViewerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_paths: Vec<PathBuf>,
        settings: AppSettings,
        instance_guard: SingleInstanceGuard,
    ) -> Self {
        let cjk_font = load_system_cjk_font();

        // 在 egui_wgpu CallbackResources 中初始化 CadRenderer
        if let Some(render_state) = cc.wgpu_render_state.as_ref() {
            let renderer = CadRenderer::new(
                &render_state.device,
                &render_state.queue,
                render_state.target_format,
                cjk_font.clone(),
            );
            render_state.renderer.write().callback_resources.insert(renderer);
        }

        let (bg_tx, bg_rx) = mpsc::channel();
        let dark_theme = settings.dark_theme;
        let display_unit = settings.unit_enum();
        let brand_icon_tex = decode_png_rgba(crate::APP_ICON_PNG).map(|(w, h, rgba)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            cc.egui_ctx
                .load_texture("zencad_brand_icon", img, egui::TextureOptions::LINEAR)
        });
        let mut app = Self {
            boards: Vec::new(),
            next_board_id: 1,
            active_board_id: None,
            camera: CanvasCamera::default(),
            last_canvas_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0)),
            needs_initial_fit: false,
            pending_gpu_uploads: Vec::new(),
            pending_gpu_removals: Vec::new(),
            cjk_font,
            bg_tx,
            bg_rx,
            loading_count: 0,
            next_load_seq: 1,
            pending_batch_ids: Vec::new(),
            pending_batch_from_empty: false,
            tool: ToolMode::Select,
            dark_theme,
            monochrome_preview: false,
            osnap_enabled: true,
            ortho_enabled: false,
            display_unit,
            show_left_panel: true,
            show_search_panel: false,
            layer_filter: String::new(),
            dragging_board: None,
            selected_boards: Vec::new(),
            marquee_drag_start: None,
            marquee_base_selection: Vec::new(),
            show_clear_all_dialog: false,
            hover_world_coord: None,
            hover_snap: None,
            measure_dist: None,
            measure_area: None,
            entity_area_toast: None,
            search_query: String::new(),
            search_all_boards: true,
            search_results: Vec::new(),
            search_highlight: None,
            focus_search_input: false,
            show_export_dialog: false,
            export_format: ExportFormat::Pdf,
            export_scope: ExportScope::FullExtents,
            export_style: ExportStyle::WhiteColor,
            export_png_dim: 2400,
            export_pdf_mm: 420.0,
            show_diff_dialog: false,
            diff_base_board: None,
            diff_target_board: None,
            diff_align: DiffAlignMode::WorldCoords,
            diff_tolerance: 0.05,
            snip_drag_start: None,
            pending_snip_rect: None,
            pending_copy_active_view: false,
            settings,
            brand_icon_tex,
            instance_guard,
            zen_mode: false,
            titlebar_synced: false,
            show_about_dialog: false,
            about_tab: AboutTab::About,
            update_state: UpdateUiState::Idle,
            update_rx: None,
            status_toast: None,
        };

        if !initial_paths.is_empty() {
            app.enqueue_paths(&cc.egui_ctx, initial_paths);
        }
        app
    }

    fn poll_ipc_requests(&mut self, ctx: &egui::Context) {
        let mut incoming = Vec::new();
        while let Ok(paths) = self.instance_guard.rx.try_recv() {
            incoming.extend(paths);
        }
        if !incoming.is_empty() {
            self.enqueue_paths(ctx, incoming);
        }
    }

    fn start_update_check(&mut self, ctx: &egui::Context) {
        if matches!(self.update_state, UpdateUiState::Checking) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.update_state = UpdateUiState::Checking;
        self.update_rx = Some(rx);
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let res = check_latest_release(env!("CARGO_PKG_VERSION"));
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    fn poll_update_check(&mut self) {
        let Some(ref rx) = self.update_rx else {
            return;
        };
        if let Ok(res) = rx.try_recv() {
            self.update_state = UpdateUiState::Done(res);
            self.update_rx = None;
        }
    }

    fn paint_brand_icon(&self, ui: &mut egui::Ui, size: f32) {
        if let Some(ref tex) = self.brand_icon_tex {
            ui.add(egui::Image::new((tex.id(), Vec2::splat(size))));
        } else {
            let _ = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
        }
    }

    fn current_load_options(&self) -> LoadOptions {
        LoadOptions {
            shx_dirs: self.settings.shx_dirs.clone(),
            prefer_builtin_shx: self.settings.prefer_builtin_shx,
        }
    }

    fn spawn_load_file(&mut self, ctx: &egui::Context, file: PathBuf, restore: Option<BoardSnapshot>) {
        self.loading_count += 1;
        let load_seq = self.next_load_seq;
        self.next_load_seq += 1;
        let tx = self.bg_tx.clone();
        let ctx_clone = ctx.clone();
        let opts = self.current_load_options();
        std::thread::spawn(move || {
            let ext = file
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let msg = if is_pdf_extension(&ext) {
                let init_page = restore.as_ref().map(|r| r.active_space).unwrap_or(0);
                match load_pdf_file(&file, init_page) {
                    Ok((asset, actual_page, page_data)) => BgMessage::RasterLoaded {
                        load_seq,
                        asset,
                        initial_page: actual_page,
                        page_data,
                        restore,
                    },
                    Err(e) => BgMessage::Failed(file, e),
                }
            } else if is_image_extension(&ext) {
                match load_image_file(&file) {
                    Ok((asset, page_data)) => BgMessage::RasterLoaded {
                        load_seq,
                        asset,
                        initial_page: 0,
                        page_data,
                        restore,
                    },
                    Err(e) => BgMessage::Failed(file, e),
                }
            } else if is_cad_extension(&ext) || ext.is_empty() {
                match load_drawing_with_options(&file, &opts) {
                    Ok(asset) => BgMessage::CadLoaded {
                        load_seq,
                        asset: Arc::new(asset),
                        restore,
                    },
                    Err(e) => BgMessage::Failed(file, e.to_string()),
                }
            } else {
                BgMessage::Failed(file, format!("不支持的文件格式: .{}", ext))
            };
            let _ = tx.send(msg);
            ctx_clone.request_repaint();
        });
    }

    fn spawn_render_pdf_page(
        &mut self,
        ctx: &egui::Context,
        board_id: u64,
        path: PathBuf,
        page_idx: usize,
    ) {
        let tx = self.bg_tx.clone();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let msg = match render_pdf_page(&path, page_idx) {
                Ok(page_data) => BgMessage::PdfPageReady {
                    board_id,
                    page_idx,
                    page_data,
                },
                Err(err) => BgMessage::PdfPageFailed {
                    board_id,
                    page_idx,
                    err,
                },
            };
            let _ = tx.send(msg);
            ctx_clone.request_repaint();
        });
    }

    fn switch_pdf_page(&mut self, ctx: &egui::Context, bi: usize, target_page: usize) {
        let Some(board) = self.boards.get_mut(bi) else {
            return;
        };
        let board_id = board.id;
        let Some(r) = board.as_raster_mut() else {
            return;
        };
        if r.asset.kind != RasterKind::Pdf {
            return;
        }
        let max_page = r.asset.page_count().saturating_sub(1);
        let page_idx = target_page.min(max_page);
        r.active_page = page_idx;
        if r.pages.contains_key(&page_idx) {
            r.loading_page = None;
            return;
        }
        if r.loading_page == Some(page_idx) {
            return;
        }
        if let Some(path) = r.asset.path.clone() {
            r.loading_page = Some(page_idx);
            self.spawn_render_pdf_page(ctx, board_id, path, page_idx);
        }
    }

    fn enqueue_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        // 若拖入或打开了 .zencad 工作台快照文件，直接恢复工作台
        if let Some(ws) = paths.iter().find(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zencad"))
        }) {
            self.load_workspace_snapshot(ctx, ws);
            return;
        }

        let mut files = Vec::new();
        for p in paths {
            collect_supported_files(&p, &mut files);
        }
        if files.is_empty() {
            self.status_toast =
                Some("未发现受支持的 DWG / DXF / PDF / 图片或 .zencad 文件".to_string());
            return;
        }
        // 单次批量拖入/多选的文件按文件名自然排序，分次拖入则自然保持先后进入顺序
        if files.len() > 1 {
            files.sort_by(|a, b| natural_path_cmp(a, b));
        }
        if self.loading_count == 0 && self.pending_batch_ids.is_empty() {
            self.pending_batch_from_empty = self.boards.is_empty();
        }
        for file in files {
            self.spawn_load_file(ctx, file, None);
        }
    }

    fn save_workspace_snapshot(&mut self, path: &Path) {
        let mut board_snaps = Vec::new();
        for b in &self.boards {
            if b.is_diff() {
                continue;
            }
            let Some(p) = b.file_path() else {
                continue;
            };
            let (active_space, hidden_layers) = match &b.content {
                BoardContent::Cad(c) => {
                    let hidden: Vec<String> = c
                        .asset
                        .layers
                        .iter()
                        .enumerate()
                        .filter_map(|(i, l)| {
                            if !c.layer_visible.get(i).copied().unwrap_or(true) {
                                Some(l.name.clone())
                            } else {
                                None
                            }
                        })
                        .collect();
                    (c.active_space, hidden)
                }
                BoardContent::Raster(r) => (r.active_page, Vec::new()),
            };
            board_snaps.push(BoardSnapshot {
                path: p.clone(),
                canvas_center: b.canvas_center,
                user_scale: b.user_scale,
                active_space,
                hidden_layers,
            });
        }
        if board_snaps.is_empty() {
            self.status_toast = Some("当前画布没有可保存的本地文件".to_string());
            return;
        }
        let snap = WorkspaceSnapshot {
            version: 1,
            camera_center: self.camera.center,
            camera_zoom: self.camera.zoom,
            dark_theme: self.dark_theme,
            monochrome_preview: self.monochrome_preview,
            display_unit: self.display_unit.suffix().to_string(),
            boards: board_snaps,
        };
        match snap.save_to_file(path) {
            Ok(()) => {
                self.status_toast = Some(format!("已保存工作台快照: {}", path.display()));
            }
            Err(e) => {
                self.status_toast = Some(format!("保存工作台失败: {}", e));
            }
        }
    }

    fn load_workspace_snapshot(&mut self, ctx: &egui::Context, path: &Path) {
        let snap = match WorkspaceSnapshot::load_from_file(path) {
            Ok(s) => s,
            Err(e) => {
                self.status_toast = Some(format!("读取工作台失败: {}", e));
                return;
            }
        };

        // 清空现有画布并释放 GPU 资源
        for b in self.boards.drain(..) {
            if b.is_cad() {
                self.pending_gpu_removals.push(b.id);
            }
        }
        self.active_board_id = None;
        self.selected_boards.clear();
        self.pending_batch_ids.clear();
        self.pending_batch_from_empty = false;
        self.dragging_board = None;
        self.marquee_drag_start = None;
        self.marquee_base_selection.clear();
        self.measure_dist = None;
        self.measure_area = None;
        self.search_highlight = None;
        self.search_results.clear();

        self.camera.center = snap.camera_center;
        self.camera.zoom = snap.camera_zoom.clamp(0.015, 2000.0);
        self.dark_theme = snap.dark_theme;
        self.monochrome_preview = snap.monochrome_preview;
        self.settings.dark_theme = snap.dark_theme;
        self.settings.display_unit = snap.display_unit.clone();
        self.display_unit = self.settings.unit_enum();
        self.settings.save();
        apply_theme(ctx, self.dark_theme);
        self.needs_initial_fit = false;

        let count = snap.boards.len();
        for bs in snap.boards {
            let p = bs.path.clone();
            self.spawn_load_file(ctx, p, Some(bs));
        }
        self.status_toast = Some(format!(
            "正在恢复工作台 ({} 张图纸): {}",
            count,
            path.file_name().and_then(|s| s.to_str()).unwrap_or("")
        ));
    }

    fn poll_bg_messages(&mut self) {
        let mut added_any = false;
        let was_empty = self.boards.is_empty();

        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMessage::CadLoaded {
                    load_seq,
                    asset,
                    restore,
                } => {
                    self.loading_count = self.loading_count.saturating_sub(1);
                    if let (false, Some(p)) = (asset.is_diff, &asset.path) {
                        self.settings.push_recent(p);
                        self.settings.save();
                    }

                    let id = self.next_board_id;
                    self.next_board_id += 1;

                    let mut board = if let Some(bs) = restore {
                        let mut b = DrawingBoard::new_cad(id, Arc::clone(&asset), bs.canvas_center);
                        b.user_scale = bs.user_scale.clamp(0.1, 20.0);
                        if let Some(cad) = b.as_cad_mut() {
                            cad.active_space =
                                bs.active_space.min(asset.spaces.len().saturating_sub(1));
                            if !bs.hidden_layers.is_empty() {
                                for (i, layer) in cad.asset.layers.iter().enumerate() {
                                    if bs.hidden_layers.iter().any(|h| h == &layer.name) {
                                        if let Some(vis) = cad.layer_visible.get_mut(i) {
                                            *vis = false;
                                        }
                                    }
                                }
                            }
                        }
                        b
                    } else {
                        let temp = DrawingBoard::new_cad(id, Arc::clone(&asset), [0.0, 0.0]);
                        let sz = temp.canvas_size();
                        let pos = next_board_placement(&self.boards, sz);
                        if !self.boards.iter().any(|b| b.is_cad()) {
                            self.display_unit = asset.units;
                        }
                        self.pending_batch_ids.push(id);
                        DrawingBoard::new_cad(id, Arc::clone(&asset), pos)
                    };
                    board.load_seq = load_seq;

                    self.pending_gpu_uploads.push((id, asset));
                    let insert_pos = self
                        .boards
                        .iter()
                        .position(|b| b.load_seq > load_seq)
                        .unwrap_or(self.boards.len());
                    self.boards.insert(insert_pos, board);
                    self.active_board_id = Some(id);
                    added_any = true;
                }
                BgMessage::RasterLoaded {
                    load_seq,
                    asset,
                    initial_page,
                    page_data,
                    restore,
                } => {
                    self.loading_count = self.loading_count.saturating_sub(1);
                    if let Some(p) = &asset.path {
                        self.settings.push_recent(p);
                        self.settings.save();
                    }

                    let id = self.next_board_id;
                    self.next_board_id += 1;

                    let mut board = if let Some(bs) = restore {
                        let mut b = DrawingBoard::new_raster(
                            id,
                            asset,
                            initial_page,
                            page_data,
                            bs.canvas_center,
                        );
                        b.user_scale = bs.user_scale.clamp(0.1, 20.0);
                        b
                    } else {
                        let mut b = DrawingBoard::new_raster(
                            id,
                            asset,
                            initial_page,
                            page_data,
                            [0.0, 0.0],
                        );
                        let sz = b.canvas_size();
                        b.canvas_center = next_board_placement(&self.boards, sz);
                        self.pending_batch_ids.push(id);
                        b
                    };
                    board.load_seq = load_seq;

                    let insert_pos = self
                        .boards
                        .iter()
                        .position(|b| b.load_seq > load_seq)
                        .unwrap_or(self.boards.len());
                    self.boards.insert(insert_pos, board);
                    self.active_board_id = Some(id);
                    added_any = true;
                }
                BgMessage::PdfPageReady {
                    board_id,
                    page_idx,
                    page_data,
                } => {
                    if let Some(b) = self.boards.iter_mut().find(|b| b.id == board_id) {
                        if let Some(r) = b.as_raster_mut() {
                            r.insert_page(page_idx, page_data);
                        }
                    }
                }
                BgMessage::PdfPageFailed {
                    board_id,
                    page_idx,
                    err,
                } => {
                    if let Some(b) = self.boards.iter_mut().find(|b| b.id == board_id) {
                        if let Some(r) = b.as_raster_mut() {
                            if r.loading_page == Some(page_idx) {
                                r.loading_page = None;
                            }
                        }
                    }
                    self.status_toast = Some(format!("渲染 PDF 第 {} 页失败: {}", page_idx + 1, err));
                }
                BgMessage::Failed(path, err) => {
                    self.loading_count = self.loading_count.saturating_sub(1);
                    self.status_toast = Some(format!(
                        "加载失败 {}: {}",
                        path.file_name().and_then(|s| s.to_str()).unwrap_or("文件"),
                        err
                    ));
                }
            }
        }

        // 等本批异步加载全部结束后：
        // - 空画布加载：按进入/自然顺序横向连续排成一行（顶部齐平）并适配视野；
        // - 已有画布追加多张（>=2）：在正下方新起一行横向连续排布（若数量与上方一致则按列槽居中对齐）并适配视野；
        // - 已有画布追加单张（==1）：保留在当前最右侧且顶部齐平。
        if self.loading_count == 0 && !self.pending_batch_ids.is_empty() {
            let batch_ids = std::mem::take(&mut self.pending_batch_ids);
            let from_empty = self.pending_batch_from_empty;
            self.pending_batch_from_empty = false;

            if from_empty {
                arrange_boards_row(&mut self.boards);
                self.needs_initial_fit = true;
            } else if batch_ids.len() > 1 {
                arrange_new_batch_below(&mut self.boards, &batch_ids);
                self.needs_initial_fit = true;
            }
        } else if added_any && was_empty {
            self.needs_initial_fit = true;
        }

        if added_any {
            if !self.search_query.trim().is_empty() {
                self.run_text_search();
            }
            self.status_toast = Some(format!("已加载共 {} 张图纸", self.boards.len()));
        }
    }

    fn active_board_index(&self) -> Option<usize> {
        let id = self.active_board_id?;
        self.boards.iter().position(|b| b.id == id)
    }

    fn close_board(&mut self, board_id: u64) {
        if let Some(pos) = self.boards.iter().position(|b| b.id == board_id) {
            let removed = self.boards.remove(pos);
            if removed.is_cad() {
                self.pending_gpu_removals.push(board_id);
            }
            self.selected_boards.retain(|&id| id != board_id);
            if self.active_board_id == Some(board_id) {
                self.active_board_id = self.boards.first().map(|b| b.id);
            }
            if self.dragging_board.is_some_and(|(id, _)| id == board_id) {
                self.dragging_board = None;
            }
            if self.measure_dist.as_ref().is_some_and(|m| m.board_id == board_id) {
                self.measure_dist = None;
            }
            if self.measure_area.as_ref().is_some_and(|m| m.board_id == board_id) {
                self.measure_area = None;
            }
            if self.search_highlight.as_ref().is_some_and(|h| h.board_id == board_id) {
                self.search_highlight = None;
            }
            if !self.search_query.trim().is_empty() {
                self.run_text_search();
            }
        }
    }

    fn clear_all_boards(&mut self) {
        let count = self.boards.len();
        for b in self.boards.drain(..) {
            if b.is_cad() {
                self.pending_gpu_removals.push(b.id);
            }
        }
        self.active_board_id = None;
        self.selected_boards.clear();
        self.pending_batch_ids.clear();
        self.pending_batch_from_empty = false;
        self.dragging_board = None;
        self.marquee_drag_start = None;
        self.marquee_base_selection.clear();
        self.measure_dist = None;
        self.measure_area = None;
        self.entity_area_toast = None;
        self.search_highlight = None;
        self.search_results.clear();
        self.snip_drag_start = None;
        self.pending_snip_rect = None;
        self.pending_copy_active_view = false;
        self.status_toast = Some(format!("已清空全部 {} 张图纸", count));
    }

    fn close_selected_boards(&mut self) {
        let ids = std::mem::take(&mut self.selected_boards);
        let count = ids.len();
        for id in ids {
            self.close_board(id);
        }
        if count > 0 {
            self.status_toast = Some(format!("已关闭选中的 {} 张图纸", count));
        }
    }

    fn copy_text_to_clipboard(&mut self, text: String, ok_toast: String) {
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)) {
            Ok(()) => {
                self.status_toast = Some(ok_toast);
            }
            Err(e) => {
                self.status_toast = Some(format!("写入剪贴板失败: {}", e));
            }
        }
    }

    fn copy_selected_board_names(&mut self) {
        let items: Vec<([f64; 2], f64, String)> = self
            .boards
            .iter()
            .filter(|b| self.selected_boards.contains(&b.id))
            .map(|b| (b.canvas_center, b.canvas_size()[1], b.display_name().to_string()))
            .collect();
        if items.is_empty() {
            return;
        }
        let ordered = sort_board_names_reading_order(items);
        let count = ordered.len();
        let joined = ordered.join("\n");
        self.copy_text_to_clipboard(joined, format!("已复制 {} 张图纸名称到剪贴板", count));
    }

    fn run_text_search(&mut self) {
        self.search_results.clear();
        let q = self.search_query.trim();
        if q.is_empty() {
            self.search_highlight = None;
            return;
        }
        for board in &self.boards {
            if !self.search_all_boards && Some(board.id) != self.active_board_id {
                continue;
            }
            let Some(cad) = board.as_cad() else {
                continue;
            };
            for (si, sp) in cad.asset.spaces.iter().enumerate() {
                let hits = search_texts_in_space(sp, si, &cad.layer_visible, q, false);
                for m in hits {
                    let layer_name = cad
                        .asset
                        .layers
                        .get(m.layer_idx as usize)
                        .map(|l| l.name.clone())
                        .unwrap_or_default();
                    self.search_results.push(GlobalTextHit {
                        board_id: board.id,
                        board_name: cad.asset.name.clone(),
                        layer_name,
                        space_name: sp.name.clone(),
                        matched: m,
                    });
                }
            }
        }
    }

    fn jump_to_search_hit(&mut self, hit: &GlobalTextHit) {
        self.active_board_id = Some(hit.board_id);
        let Some(bi) = self.boards.iter().position(|b| b.id == hit.board_id) else {
            return;
        };
        let board = &mut self.boards[bi];
        let Some(cad) = board.as_cad_mut() else {
            return;
        };
        cad.active_space = hit.matched.space_idx;
        cad.selected_entity = Some(hit.matched.entity_idx);
        cad.selected_layer = None;

        // 将画布相机精准飞跃聚焦到文字包围盒处
        let Some(cad) = board.as_cad() else {
            return;
        };
        let sp = cad.current_space();
        let lcx = 0.5 * (sp.bounds_min[0] + sp.bounds_max[0]) as f64;
        let lcy = 0.5 * (sp.bounds_min[1] + sp.bounds_max[1]) as f64;
        let s = board.local_to_canvas_scale();
        let target_cx = board.canvas_center[0] + (hit.matched.center[0] as f64 - lcx) * s;
        let target_cy = board.canvas_center[1] + (hit.matched.center[1] as f64 - lcy) * s;
        let bw = ((hit.matched.bounds_max[0] - hit.matched.bounds_min[0]).abs() as f64 * s).max(12.0);
        let bh = ((hit.matched.bounds_max[1] - hit.matched.bounds_min[1]).abs() as f64 * s).max(8.0);

        self.camera.center = [target_cx, target_cy];
        let vw = self.last_canvas_rect.width().max(200.0) as f64;
        let vh = self.last_canvas_rect.height().max(200.0) as f64;
        self.camera.zoom = ((vw * 0.25) / bw).min((vh * 0.25) / bh).clamp(0.5, 80.0);

        self.search_highlight = Some(HighlightBox {
            board_id: hit.board_id,
            space_idx: hit.matched.space_idx,
            min: hit.matched.bounds_min,
            max: hit.matched.bounds_max,
        });
    }

    fn format_length(&self, val_in_doc_units: f64, doc_units: DrawingUnits) -> String {
        let mm = val_in_doc_units * doc_units.to_mm_factor();
        let converted = mm / self.display_unit.to_mm_factor();
        format!("{:.3} {}", converted, self.display_unit.suffix())
    }

    fn format_area(&self, area_in_doc_units: f64, doc_units: DrawingUnits) -> String {
        let ratio = doc_units.to_mm_factor() / self.display_unit.to_mm_factor();
        let converted = area_in_doc_units * ratio * ratio;
        format!("{:.3} {}²", converted, self.display_unit.suffix())
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_about_dialog
            || self.show_export_dialog
            || self.show_diff_dialog
            || self.show_clear_all_dialog
        {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.show_about_dialog = false;
                self.show_export_dialog = false;
                self.show_diff_dialog = false;
                self.show_clear_all_dialog = false;
            }
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let mut smart_copy = false;
        let mut pdf_page_delta: i32 = 0;
        ctx.input(|i| {
            if i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::C) {
                self.tool = ToolMode::SnipClipboard;
                self.snip_drag_start = None;
                self.status_toast = Some("框选截图模式：拖拽框选任意区域复制到剪贴板 (Esc 取消)".to_string());
            } else if i.modifiers.command && i.key_pressed(egui::Key::C) {
                smart_copy = true;
            }
            if i.key_pressed(egui::Key::PageUp) {
                pdf_page_delta -= 1;
            }
            if i.key_pressed(egui::Key::PageDown) {
                pdf_page_delta += 1;
            }
            if i.modifiers.command && i.key_pressed(egui::Key::F) {
                self.zen_mode = false;
                self.show_search_panel = true;
                self.focus_search_input = true;
            }
            if i.key_pressed(egui::Key::Tab) || i.key_pressed(egui::Key::F11) {
                self.zen_mode = !self.zen_mode;
            }
            if i.key_pressed(egui::Key::V) && !i.modifiers.command && !i.modifiers.alt {
                self.tool = ToolMode::Select;
                self.snip_drag_start = None;
            }
            if i.key_pressed(egui::Key::D) && !i.modifiers.command && !i.modifiers.alt {
                self.tool = ToolMode::MeasureDistance;
                self.measure_dist = None;
                self.snip_drag_start = None;
                self.status_toast = Some("测距 (D)：按住 Shift 或按 F8 锁定水平/垂直正交，Esc 退出".to_string());
            }
            if i.key_pressed(egui::Key::A) && !i.modifiers.command && !i.modifiers.alt {
                self.tool = ToolMode::MeasureArea;
                self.measure_area = None;
                self.snip_drag_start = None;
                self.status_toast = Some("测面积 (A)：逐点拉多边形（按住 Shift/F8 正交，右键闭合），或 Alt+点击闭合图元直读面积".to_string());
            }
            if i.key_pressed(egui::Key::S) && !i.modifiers.command && !i.modifiers.alt {
                self.tool = ToolMode::SnipClipboard;
                self.snip_drag_start = None;
                self.status_toast = Some("框选截图 (S)：拖拽框选任意区域复制到剪贴板，Esc 取消".to_string());
            }
            if i.key_pressed(egui::Key::F3) {
                self.osnap_enabled = !self.osnap_enabled;
                self.status_toast = Some(format!(
                    "对象捕捉 (F3) 已{}",
                    if self.osnap_enabled { "开启" } else { "关闭" }
                ));
            }
            if i.key_pressed(egui::Key::F8) {
                self.ortho_enabled = !self.ortho_enabled;
                self.status_toast = Some(format!(
                    "正交锁定 (F8) 已{} — 测量时自动保持水平/垂直",
                    if self.ortho_enabled { "开启" } else { "关闭" }
                ));
            }
            if i.key_pressed(egui::Key::F) && !i.modifiers.command {
                fit_camera_to_all(&mut self.camera, &self.boards, self.last_canvas_rect);
            }
            if i.key_pressed(egui::Key::L) && !i.modifiers.command {
                self.show_left_panel = !self.show_left_panel;
            }
            if i.key_pressed(egui::Key::Escape) {
                let had_state = self.measure_dist.is_some()
                    || self.measure_area.is_some()
                    || self.entity_area_toast.is_some()
                    || self.search_highlight.is_some()
                    || self.snip_drag_start.is_some()
                    || self.marquee_drag_start.is_some()
                    || !self.selected_boards.is_empty()
                    || self.tool != ToolMode::Select
                    || self
                        .boards
                        .iter()
                        .any(|b| b.as_cad().is_some_and(|c| c.selected_entity.is_some() || c.selected_layer.is_some()));
                self.measure_dist = None;
                self.measure_area = None;
                self.entity_area_toast = None;
                self.search_highlight = None;
                self.snip_drag_start = None;
                self.marquee_drag_start = None;
                self.marquee_base_selection.clear();
                self.selected_boards.clear();
                for b in &mut self.boards {
                    if let Some(cad) = b.as_cad_mut() {
                        cad.selected_entity = None;
                        cad.selected_layer = None;
                    }
                }
                self.tool = ToolMode::Select;
                if !had_state && self.zen_mode {
                    self.zen_mode = false;
                }
            }
            if i.key_pressed(egui::Key::Enter) {
                if let Some(ref mut ma) = self.measure_area {
                    if ma.points.len() >= 3 {
                        ma.closed = true;
                    }
                }
            }
        });

        if pdf_page_delta != 0 {
            if let Some(bi) = self.active_board_index() {
                if let Some(r) = self.boards[bi].as_raster() {
                    if r.asset.kind == RasterKind::Pdf && r.asset.page_count() > 1 {
                        let cur = r.active_page as i32;
                        let max_idx = r.asset.page_count().saturating_sub(1) as i32;
                        let next = (cur + pdf_page_delta).clamp(0, max_idx) as usize;
                        if next != r.active_page {
                            self.switch_pdf_page(ctx, bi, next);
                        }
                    }
                }
            }
        }

        if smart_copy {
            self.trigger_smart_copy();
        }
    }

    fn trigger_smart_copy(&mut self) {
        // 若当前框选了多张图纸，Ctrl+C 直接复制全部选中图纸名称；
        // 若选中了单个 CAD 图元，复制其文字内容或属性摘要；否则把当前画板屏幕视野高清复制到剪贴板
        if self.selected_boards.len() >= 2 {
            self.copy_selected_board_names();
            return;
        }
        if let Some(bi) = self.active_board_index() {
            let b = &self.boards[bi];
            if let Some(cad) = b.as_cad() {
                if let Some(eid) = cad.selected_entity {
                    if let Some(ent) = cad.current_space().entities.get(eid as usize) {
                        let text_to_copy = if let Some(ref t) = ent.text_preview {
                            t.clone()
                        } else {
                            let layer = cad
                                .asset
                                .layers
                                .get(ent.layer_idx as usize)
                                .map(|l| l.name.as_str())
                                .unwrap_or("0");
                            let mut parts = vec![
                                format!("图纸: {}", cad.asset.name),
                                format!("图层: {}", layer),
                                format!("类型: {}", ent.kind.label_zh()),
                            ];
                            if let Some(r) = ent.radius {
                                parts.push(format!("半径: {}", self.format_length(r, cad.asset.units)));
                            }
                            if let Some(len) = ent.length {
                                parts.push(format!("长度: {}", self.format_length(len, cad.asset.units)));
                            }
                            if let Some(area) = ent.area {
                                parts.push(format!("面积: {}", self.format_area(area, cad.asset.units)));
                            }
                            parts.join(" | ")
                        };
                        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text_to_copy.clone())) {
                            Ok(()) => {
                                let preview: String = text_to_copy.chars().take(40).collect();
                                self.status_toast = Some(format!("已复制文本到剪贴板: {}", preview));
                            }
                            Err(e) => {
                                self.status_toast = Some(format!("写入剪贴板失败: {}", e));
                            }
                        }
                        return;
                    }
                }
            }
            self.pending_copy_active_view = true;
        }
    }

    fn draw_top_toolbar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = ThemePalette::for_mode(self.dark_theme);
        let frame = egui::Frame::new()
            .fill(p.surface_bar)
            .inner_margin(egui::Margin::symmetric(12, 0))
            .stroke(Stroke::NONE);

        egui::Panel::top("top_toolbar")
            .exact_size(44.0)
            .frame(frame)
            .show(ui, |ui| {
                // 底部 1px 极细优雅分割线
                let bar_rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        Pos2::new(bar_rect.min.x - 12.0, bar_rect.max.y - 0.5),
                        Pos2::new(bar_rect.max.x + 12.0, bar_rect.max.y - 0.5),
                    ],
                    Stroke::new(1.0, p.border),
                );

                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;

                    // 品牌高清图标与标识（点击打开「关于 ZenCAD」与快捷键速查）
                    let brand_galley = ui.painter().layout_no_wrap(
                        "ZenCAD".to_string(),
                        FontId::proportional(13.5),
                        p.text_primary,
                    );
                    let brand_w = 24.0 + 6.0 + brand_galley.size().x + 12.0;
                    let (brand_rect, brand_resp) =
                        ui.allocate_exact_size(Vec2::new(brand_w, 28.0), egui::Sense::click());
                    let brand_resp = brand_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "关于 ZenCAD ({}) · 开源仓库与快捷键速查",
                            APP_VERSION
                        ));
                    if brand_resp.hovered() || self.show_about_dialog {
                        ui.painter().rect_filled(
                            brand_rect,
                            CornerRadius::same(6),
                            if self.show_about_dialog {
                                p.accent_soft
                            } else {
                                p.surface_hover
                            },
                        );
                    }
                    let icon_rect = Rect::from_min_size(
                        Pos2::new(brand_rect.min.x + 6.0, brand_rect.center().y - 12.0),
                        Vec2::splat(24.0),
                    );
                    if let Some(ref tex) = self.brand_icon_tex {
                        ui.painter().image(
                            tex.id(),
                            icon_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ui.painter().galley(
                        Pos2::new(
                            icon_rect.max.x + 6.0,
                            brand_rect.center().y - 0.5 * brand_galley.size().y,
                        ),
                        brand_galley,
                        p.text_primary,
                    );
                    if brand_resp.clicked() {
                        self.about_tab = AboutTab::About;
                        self.show_about_dialog = true;
                    }
                    subtle_vsep(ui, &p);

                    // 打开 & 工作台菜单
                    if toolbar_btn(ui, &p, "打开", true)
                        .on_hover_text(
                            "支持多选 DWG / DXF / PDF / 图片与 .zencad 工作台，也可直接拖入文件或文件夹",
                        )
                        .clicked()
                    {
                        if let Some(files) = rfd::FileDialog::new()
                            .add_filter(
                                "全部支持格式 (CAD / PDF / 图片 / 工作台)",
                                &["dwg", "dxf", "pdf", "png", "jpg", "jpeg", "webp", "bmp", "zencad"],
                            )
                            .add_filter("CAD 图纸 (DWG / DXF)", &["dwg", "dxf"])
                            .add_filter("PDF 文档", &["pdf"])
                            .add_filter("图片 (PNG / JPG / WebP / BMP)", &["png", "jpg", "jpeg", "webp", "bmp"])
                            .add_filter("ZenCAD 工作台", &["zencad"])
                            .pick_files()
                        {
                            self.enqueue_paths(&ctx, files);
                        }
                    }

                    // 扁平无框工作台菜单（纯净极简：保存 / 打开 .zencad / 最近打开）
                    ui.scope(|ui| {
                        ui.style_mut().visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
                        ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                        ui.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                        ui.menu_button(
                            egui::RichText::new("工作台").size(12.5).color(p.text_primary),
                            |ui| {
                            ui.set_min_width(200.0);
                            let has_local = self
                                .boards
                                .iter()
                                .any(|b| !b.is_diff() && b.file_path().is_some());
                            if ui
                                .add_enabled(has_local, egui::Button::new("保存工作台 (.zencad)..."))
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_file_name("workspace.zencad")
                                    .add_filter("ZenCAD 工作台快照", &["zencad"])
                                    .save_file()
                                {
                                    self.save_workspace_snapshot(&path);
                                }
                                ui.close();
                            }
                            if ui.button("打开工作台 (.zencad)...").clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter("ZenCAD 工作台快照", &["zencad"])
                                    .pick_file()
                                {
                                    self.load_workspace_snapshot(&ctx, &path);
                                }
                                ui.close();
                            }
                            if !self.settings.recent_files.is_empty() {
                                ui.separator();
                                ui.label(
                                    egui::RichText::new("最近打开")
                                        .size(11.0)
                                        .color(p.text_muted),
                                );
                                let recents = self.settings.recent_files.clone();
                                for path in recents {
                                    let label = path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("图纸")
                                        .to_string();
                                    if ui
                                        .button(label)
                                        .on_hover_text(path.display().to_string())
                                        .clicked()
                                    {
                                        self.enqueue_paths(&ctx, vec![path]);
                                        ui.close();
                                    }
                                }
                            }
                            ui.separator();
                            if ui
                                .button(format!("关于 ZenCAD ({})...", APP_VERSION))
                                .clicked()
                            {
                                self.about_tab = AboutTab::About;
                                self.show_about_dialog = true;
                                ui.close();
                            }
                        },
                        );
                    });

                    subtle_vsep(ui, &p);

                    // 现代分段工具胶囊槽（选择 V / 测距 D / 测面积 A / 截图 S）
                    egui::Frame::new()
                        .fill(p.surface_subtle)
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(3, 2))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if segment_tab_key(ui, &p, self.tool == ToolMode::Select, "选择", "V")
                                .on_hover_text("选择图元查看图层与属性 (快捷键 V)")
                                .clicked()
                            {
                                self.tool = ToolMode::Select;
                                self.snip_drag_start = None;
                            }
                            if segment_tab_key(ui, &p, self.tool == ToolMode::MeasureDistance, "测距", "D")
                                .on_hover_text("高精度两点测距 (快捷键 D；测量时按住 Shift 或按 F8 锁定水平/垂直)")
                                .clicked()
                            {
                                self.tool = ToolMode::MeasureDistance;
                                self.measure_dist = None;
                                self.snip_drag_start = None;
                                self.status_toast = Some("测距 (D)：按住 Shift 或按 F8 锁定水平/垂直正交，Esc 退出".to_string());
                            }
                            if segment_tab_key(ui, &p, self.tool == ToolMode::MeasureArea, "测面积", "A")
                                .on_hover_text("多边形测面积 (快捷键 A；拉边时按住 Shift/F8 正交，右键闭合，或未落点时 Shift/Alt+点击闭合图元)")
                                .clicked()
                            {
                                self.tool = ToolMode::MeasureArea;
                                self.measure_area = None;
                                self.snip_drag_start = None;
                                self.status_toast = Some("测面积 (A)：逐点拉多边形（按住 Shift/F8 正交，右键闭合），或 Alt+点击闭合图元直读面积".to_string());
                            }
                            if segment_tab_key(ui, &p, self.tool == ToolMode::SnipClipboard, "截图", "S")
                                .on_hover_text("框选任意图纸区域高清复制到剪贴板 (快捷键 S 或 Ctrl+Shift+C)")
                                .clicked()
                            {
                                self.tool = ToolMode::SnipClipboard;
                                self.snip_drag_start = None;
                                self.status_toast =
                                    Some("框选截图 (S)：拖拽框选任意区域复制到剪贴板，Esc 取消".to_string());
                            }
                        });

                    if toolbar_toggle(ui, &p, self.osnap_enabled, "捕捉")
                        .on_hover_text("对象捕捉 OSNAP (快捷键 F3): 自动吸附端点、中点、圆心、象限点")
                        .clicked()
                    {
                        self.osnap_enabled = !self.osnap_enabled;
                    }
                    if toolbar_toggle(ui, &p, self.ortho_enabled, "正交")
                        .on_hover_text("正交约束 (快捷键 F8，或测量时临时按住 Shift): 保持水平 / 垂直测量")
                        .clicked()
                    {
                        self.ortho_enabled = !self.ortho_enabled;
                    }

                    let prev_unit = self.display_unit;
                    egui::ComboBox::from_id_salt("unit_combo")
                        .width(50.0)
                        .selected_text(self.display_unit.suffix())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.display_unit, DrawingUnits::Millimeters, "mm");
                            ui.selectable_value(&mut self.display_unit, DrawingUnits::Centimeters, "cm");
                            ui.selectable_value(&mut self.display_unit, DrawingUnits::Meters, "m");
                            ui.selectable_value(&mut self.display_unit, DrawingUnits::Inches, "in");
                        });
                    if self.display_unit != prev_unit {
                        self.settings.set_unit(self.display_unit);
                        self.settings.save();
                    }

                    subtle_vsep(ui, &p);

                    // 画布视图与高级工程操作
                    if toolbar_btn(ui, &p, "适应", !self.boards.is_empty())
                        .on_hover_text("适应全部画板 (F)")
                        .clicked()
                    {
                        fit_camera_to_all(&mut self.camera, &self.boards, self.last_canvas_rect);
                    }
                    if toolbar_btn(ui, &p, "平铺", self.boards.len() > 1)
                        .on_hover_text("将画板收拢为紧凑多行网格（框选多图时仅原地重排选中图纸）")
                        .clicked()
                    {
                        if self.selected_boards.len() >= 2 {
                            let count = self.selected_boards.len();
                            arrange_subset_in_place(&mut self.boards, &self.selected_boards);
                            self.status_toast = Some(format!("已自动排版选中的 {} 张图纸", count));
                        } else {
                            arrange_boards_grid(&mut self.boards);
                            fit_camera_to_all(&mut self.camera, &self.boards, self.last_canvas_rect);
                            self.status_toast =
                                Some(format!("已按顺序自动排版全部 {} 张图纸", self.boards.len()));
                        }
                    }

                    let non_diff_cad_ids: Vec<u64> = self
                        .boards
                        .iter()
                        .filter(|b| b.is_cad() && !b.is_diff())
                        .map(|b| b.id)
                        .collect();
                    if toolbar_btn(ui, &p, "比对", non_diff_cad_ids.len() >= 2)
                        .on_hover_text("两张 CAD 图纸一键叠图差异比对（红删 / 绿增 / 灰不变）")
                        .clicked()
                    {
                        if self.diff_base_board.is_none_or(|id| !non_diff_cad_ids.contains(&id)) {
                            self.diff_base_board = non_diff_cad_ids.first().copied();
                        }
                        if self.diff_target_board.is_none_or(|id| !non_diff_cad_ids.contains(&id))
                            || self.diff_target_board == self.diff_base_board
                        {
                            self.diff_target_board = non_diff_cad_ids.get(1).copied();
                        }
                        self.show_diff_dialog = true;
                    }

                    let active_is_cad = self
                        .active_board_index()
                        .is_some_and(|bi| self.boards[bi].is_cad());
                    if toolbar_btn(ui, &p, "导出", active_is_cad)
                        .on_hover_text("导出当前 CAD 矢量图纸为真矢量 PDF 或高清 PNG")
                        .clicked()
                    {
                        self.show_export_dialog = true;
                    }

                    // 右侧：面板、显示模式与极简模式
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if toolbar_btn(ui, &p, "极简", true)
                            .on_hover_text("隐藏全部面板，进入无干扰全画布看图 (Tab / F11)")
                            .clicked()
                        {
                            self.zen_mode = true;
                        }
                        let theme_lbl = if self.dark_theme { "深色" } else { "浅色" };
                        if toolbar_btn(ui, &p, theme_lbl, true)
                            .on_hover_text("切换深色工程主题 / 浅色工作室主题")
                            .clicked()
                        {
                            self.dark_theme = !self.dark_theme;
                            self.settings.dark_theme = self.dark_theme;
                            self.settings.save();
                            apply_theme(&ctx, self.dark_theme);
                        }
                        if toolbar_toggle(ui, &p, self.monochrome_preview, "黑白")
                            .on_hover_text("模拟工程黑白蓝图打印效果")
                            .clicked()
                        {
                            self.monochrome_preview = !self.monochrome_preview;
                        }
                        subtle_vsep(ui, &p);
                        if toolbar_toggle(ui, &p, self.show_search_panel, "搜索")
                            .on_hover_text("跨图纸文字检索定位 (Ctrl+F)")
                            .clicked()
                        {
                            self.show_search_panel = !self.show_search_panel;
                            if self.show_search_panel {
                                self.focus_search_input = true;
                            }
                        }
                        if toolbar_toggle(ui, &p, self.show_left_panel, "图层")
                            .on_hover_text("显示/隐藏左侧图纸与图层面板 (L)")
                            .clicked()
                        {
                            self.show_left_panel = !self.show_left_panel;
                        }
                    });
                });
            });
    }

    fn draw_left_panel(&mut self, ui: &mut egui::Ui) {
        if !self.show_left_panel {
            return;
        }
        let ctx = ui.ctx().clone();
        let p = ThemePalette::for_mode(self.dark_theme);
        let panel_frame = egui::Frame::new()
            .fill(p.surface_panel)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .stroke(Stroke::NONE);

        egui::Panel::left("left_panel")
            .resizable(true)
            .default_size(268.0)
            .min_size(220.0)
            .max_size(420.0)
            .frame(panel_frame)
            .show(ui, |ui| {
                // 右侧 1px 柔和边界线
                let pr = ui.max_rect();
                ui.painter().line_segment(
                    [
                        Pos2::new(pr.max.x + 11.5, pr.min.y - 10.0),
                        Pos2::new(pr.max.x + 11.5, pr.max.y + 10.0),
                    ],
                    Stroke::new(1.0, p.border),
                );

                // 1. 画布图纸列表（严格分栏截断，右上角提供「清空」按钮带二次确认）
                let count_str = format!("{}", self.boards.len());
                ui.horizontal(|ui| {
                    section_header(ui, &p, "画布图纸", Some(&count_str));
                    if !self.boards.is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let clear_btn = ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("清空")
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("清空画布中的全部图纸");
                            if clear_btn.clicked() {
                                self.show_clear_all_dialog = true;
                            }
                        });
                    }
                });
                ui.add_space(6.0);

                let mut to_focus: Option<usize> = None;
                let mut to_close: Option<u64> = None;

                egui::ScrollArea::vertical()
                    .id_salt("boards_scroll")
                    .max_height(144.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        if self.boards.is_empty() {
                            ui.label(
                                egui::RichText::new("暂无内容，请拖放 DWG / DXF / PDF / 图片到画布")
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        }
                        let has_multi_sel = !self.selected_boards.is_empty();
                        for (idx, b) in self.boards.iter().enumerate() {
                            let is_active = if has_multi_sel {
                                self.selected_boards.contains(&b.id)
                            } else {
                                Some(b.id) == self.active_board_id
                            };
                            let row_fill = if is_active {
                                p.accent_soft
                            } else {
                                Color32::TRANSPARENT
                            };
                            let row_stroke = if is_active {
                                Stroke::new(1.0, p.accent_border)
                            } else {
                                Stroke::NONE
                            };
                            egui::Frame::new()
                                .fill(row_fill)
                                .stroke(row_stroke)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(egui::Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let name_w = (ui.available_width() - 48.0).max(60.0);
                                        let name_color = if is_active {
                                            p.accent_text
                                        } else {
                                            p.text_primary
                                        };
                                        let name_resp = ui
                                            .allocate_ui_with_layout(
                                                Vec2::new(name_w, 20.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(b.display_name())
                                                                .size(12.5)
                                                                .color(name_color),
                                                        )
                                                        .truncate()
                                                        .sense(egui::Sense::click()),
                                                    )
                                                },
                                            )
                                            .inner;
                                        if name_resp.clicked() {
                                            if ui.input(|i| i.modifiers.command || i.modifiers.shift) {
                                                if let Some(pos) =
                                                    self.selected_boards.iter().position(|&id| id == b.id)
                                                {
                                                    self.selected_boards.remove(pos);
                                                } else {
                                                    if self.selected_boards.is_empty() {
                                                        if let Some(prev) = self.active_board_id {
                                                            if prev != b.id {
                                                                self.selected_boards.push(prev);
                                                            }
                                                        }
                                                    }
                                                    self.selected_boards.push(b.id);
                                                }
                                            } else {
                                                self.selected_boards.clear();
                                            }
                                            self.active_board_id = Some(b.id);
                                        }
                                        if name_resp.double_clicked() {
                                            self.selected_boards.clear();
                                            self.active_board_id = Some(b.id);
                                            to_focus = Some(idx);
                                        }
                                        let tip = b
                                            .file_path()
                                            .map(|pp| format!("{}\n双击聚焦此画板", pp.display()))
                                            .unwrap_or_else(|| {
                                                format!("{}\n双击聚焦此画板", b.display_name())
                                            });
                                        name_resp.on_hover_text(tip);

                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 2.0;
                                                if mini_icon_btn(ui, &p, "×", true, "关闭并释放内存")
                                                    .clicked()
                                                {
                                                    to_close = Some(b.id);
                                                }
                                                if mini_icon_btn(ui, &p, "⌖", false, "聚焦居中")
                                                    .clicked()
                                                {
                                                    self.active_board_id = Some(b.id);
                                                    to_focus = Some(idx);
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                    });

                if let Some(idx) = to_focus {
                    if let Some(b) = self.boards.get(idx) {
                        fit_camera_to_board(&mut self.camera, b, self.last_canvas_rect);
                    }
                }
                if let Some(id) = to_close {
                    self.close_board(id);
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // 2. 当前画板上下文面板（CAD 显示布局空间 + 图层控制；PDF 显示页码导航 + 文档信息；图片显示图片属性）
                let Some(bi) = self.active_board_index() else {
                    return;
                };

                if !self.boards[bi].is_cad() {
                    let mut switch_to_page: Option<usize> = None;
                    let mut copy_board_name: Option<String> = None;
                    if let Some(r) = self.boards[bi].as_raster() {
                        let kind = r.asset.kind;
                        let page_count = r.asset.page_count();
                        let active_page = r.active_page;
                        let loading_page = r.loading_page;
                        let render_dims = r.active_page_dims();
                        let orig_sz = r.asset.page_size(active_page);
                        let badge = r.asset.format_badge.clone();
                        let load_ms = r.asset.load_ms;
                        let name = r.asset.name.clone();

                        if kind == RasterKind::Pdf {
                            let page_badge = format!("{}/{}", active_page + 1, page_count);
                            section_header(ui, &p, "PDF 页面", Some(&page_badge));
                            ui.add_space(6.0);

                            if page_count > 1 {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if toolbar_btn(ui, &p, "上一页", active_page > 0)
                                        .on_hover_text("快捷键 PageUp")
                                        .clicked()
                                    {
                                        switch_to_page = Some(active_page.saturating_sub(1));
                                    }
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "第 {} / {} 页",
                                            active_page + 1,
                                            page_count
                                        ))
                                        .size(12.0)
                                        .color(p.text_secondary),
                                    );
                                    if toolbar_btn(ui, &p, "下一页", active_page + 1 < page_count)
                                        .on_hover_text("快捷键 PageDown")
                                        .clicked()
                                    {
                                        switch_to_page =
                                            Some((active_page + 1).min(page_count.saturating_sub(1)));
                                    }
                                });
                                ui.add_space(6.0);
                                egui::Frame::new()
                                    .fill(p.surface_subtle)
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(egui::Margin::same(4))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        egui::ScrollArea::vertical()
                                            .id_salt("pdf_pages_scroll")
                                            .max_height(168.0)
                                            .show(ui, |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        Vec2::new(3.0, 3.0);
                                                    for pi in 0..page_count {
                                                        if segment_tab(
                                                            ui,
                                                            &p,
                                                            active_page == pi,
                                                            &format!("{}", pi + 1),
                                                        )
                                                        .on_hover_text(format!("跳转到第 {} 页", pi + 1))
                                                        .clicked()
                                                        {
                                                            switch_to_page = Some(pi);
                                                        }
                                                    }
                                                });
                                            });
                                    });
                                if let Some(lp) = loading_page {
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            egui::RichText::new(format!("正在渲染第 {} 页...", lp + 1))
                                                .size(11.5)
                                                .color(p.accent_text),
                                        );
                                    });
                                }
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(6.0);
                            }

                            section_header(ui, &p, "文档信息", Some(&badge));
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(p.surface_subtle)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(egui::Margin::same(9))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::Grid::new("pdf_info_grid")
                                        .num_columns(2)
                                        .spacing([10.0, 5.0])
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new("文件类型")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new("系统原生 PDF")
                                                    .size(12.0)
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("文档页数")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!("{} 页", page_count))
                                                    .size(12.0)
                                                    .monospace()
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("渲染清晰度")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{} × {} px",
                                                    render_dims[0], render_dims[1]
                                                ))
                                                .size(12.0)
                                                .monospace()
                                                .color(p.text_primary),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("加载耗时")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!("{:.1} ms", load_ms))
                                                    .size(12.0)
                                                    .monospace()
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();
                                        });
                                });
                        } else {
                            section_header(ui, &p, "图片信息", Some(&badge));
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(p.surface_subtle)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(egui::Margin::same(9))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::Grid::new("image_info_grid")
                                        .num_columns(2)
                                        .spacing([10.0, 5.0])
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new("图像格式")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(&badge)
                                                    .size(12.0)
                                                    .strong()
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("原始分辨率")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "{:.0} × {:.0} px",
                                                    orig_sz[0], orig_sz[1]
                                                ))
                                                .size(12.0)
                                                .monospace()
                                                .color(p.text_primary),
                                            );
                                            ui.end_row();

                                            if render_dims[0] != orig_sz[0].round() as u32
                                                || render_dims[1] != orig_sz[1].round() as u32
                                            {
                                                ui.label(
                                                    egui::RichText::new("显示纹理")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} × {} px",
                                                        render_dims[0], render_dims[1]
                                                    ))
                                                    .size(12.0)
                                                    .monospace()
                                                    .color(p.text_primary),
                                                );
                                                ui.end_row();
                                            }

                                            ui.label(
                                                egui::RichText::new("解码耗时")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!("{:.1} ms", load_ms))
                                                    .size(12.0)
                                                    .monospace()
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();
                                        });
                                });
                        }

                        ui.add_space(8.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("复制文件名称")
                                        .size(12.0)
                                        .color(p.text_primary),
                                )
                                .min_size(Vec2::new(ui.available_width(), 27.0)),
                            )
                            .clicked()
                        {
                            copy_board_name = Some(name);
                        }
                        ui.add_space(6.0);
                        let hint = if kind == RasterKind::Pdf {
                            "支持拖拽排布、滚轮缩放、PageUp/Down 翻页与框选截图 (S)"
                        } else {
                            "支持拖拽排布、滚轮缩放、框选截图 (S) 与 Ctrl+C 复制视野"
                        };
                        ui.label(egui::RichText::new(hint).size(11.5).color(p.text_muted));
                    }
                    if let Some(target_page) = switch_to_page {
                        self.switch_pdf_page(&ctx, bi, target_page);
                    }
                    if let Some(name) = copy_board_name {
                        self.copy_text_to_clipboard(name.clone(), format!("已复制图纸名称: {}", name));
                    }
                    return;
                }

                section_header(ui, &p, "布局空间", None);
                ui.add_space(5.0);
                egui::Frame::new()
                    .fill(p.surface_subtle)
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(3, 3))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
                            let Some(cad) = self.boards[bi].as_cad() else {
                                return;
                            };
                            let spaces_meta: Vec<(String, bool, usize, usize, usize)> = cad
                                .asset
                                .spaces
                                .iter()
                                .map(|s| {
                                    let is_empty = s.segments.is_empty()
                                        && s.fill_vertices.is_empty()
                                        && s.texts.is_empty()
                                        && s.viewports.is_empty();
                                    (
                                        s.name.clone(),
                                        is_empty,
                                        s.segments.len(),
                                        s.texts.len(),
                                        s.viewports.len(),
                                    )
                                })
                                .collect();
                            let cur = cad.active_space;
                            for (si, (name, is_empty, segs, texts, vps)) in
                                spaces_meta.iter().enumerate()
                            {
                                let tip = if *is_empty {
                                    "空布局（无图元与视口）".to_string()
                                } else if *vps > 0 {
                                    format!("含 {} 个视口 · {} 线段 · {} 文字", vps, segs, texts)
                                } else {
                                    format!("{} 线段 · {} 文字", segs, texts)
                                };
                                if segment_tab(ui, &p, cur == si, name)
                                    .on_hover_text(tip)
                                    .clicked()
                                {
                                    if let Some(cad_mut) = self.boards[bi].as_cad_mut() {
                                        cad_mut.active_space = si;
                                        cad_mut.selected_entity = None;
                                        cad_mut.selected_layer = None;
                                    }
                                }
                            }
                        });
                    });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // 3. 当前画板图层控制
                let (total_layers, visible_layers) = self.boards[bi]
                    .as_cad()
                    .map(|c| {
                        (
                            c.asset.layers.len(),
                            c.layer_visible.iter().filter(|&&v| v).count(),
                        )
                    })
                    .unwrap_or((0, 0));
                let layer_badge = format!("{}/{}", visible_layers, total_layers);
                ui.horizontal(|ui| {
                    section_header(ui, &p, "图层", Some(&layer_badge));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("全隐").size(11.5).color(p.text_secondary),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            if let Some(cad) = self.boards[bi].as_cad_mut() {
                                for v in &mut cad.layer_visible {
                                    *v = false;
                                }
                            }
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("全显").size(11.5).color(p.text_secondary),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            if let Some(cad) = self.boards[bi].as_cad_mut() {
                                for v in &mut cad.layer_visible {
                                    *v = true;
                                }
                            }
                        }
                    });
                });

                // Diff 差异画板专属一键滤镜
                if let Some(cad) = self.boards[bi].as_cad_mut() {
                    if cad.asset.is_diff && cad.layer_visible.len() >= 3 {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let vis = &mut cad.layer_visible;
                            let u = DIFF_LAYER_UNCHANGED as usize;
                            let a = DIFF_LAYER_ADDED as usize;
                            let r = DIFF_LAYER_REMOVED as usize;
                            if ui.small_button("全部").clicked() {
                                vis[u] = true;
                                vis[a] = true;
                                vis[r] = true;
                            }
                            if ui.small_button("仅差异").clicked() {
                                vis[u] = false;
                                vis[a] = true;
                                vis[r] = true;
                            }
                            if ui.small_button("仅新增 +").clicked() {
                                vis[u] = false;
                                vis[a] = true;
                                vis[r] = false;
                            }
                            if ui.small_button("仅删除 -").clicked() {
                                vis[u] = false;
                                vis[a] = false;
                                vis[r] = true;
                            }
                        });
                    }
                }

                ui.add_space(5.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.layer_filter)
                        .hint_text("筛选图层名称...")
                        .margin(egui::Margin::symmetric(8, 5))
                        .desired_width(ui.available_width()),
                );
                ui.add_space(6.0);

                let filter_lower = self.layer_filter.trim().to_lowercase();
                let active_layer = self.boards[bi].as_cad().and_then(|cad| {
                    let entity_layer = cad
                        .selected_entity
                        .and_then(|eid| cad.current_space().entities.get(eid as usize))
                        .map(|e| e.layer_idx as usize);
                    cad.selected_layer.or(entity_layer)
                });

                egui::ScrollArea::vertical()
                    .id_salt("layers_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let Some(cad) = self.boards[bi].as_cad_mut() else {
                            return;
                        };
                        let mut isolate_layer: Option<usize> = None;

                        for (li, layer) in cad.asset.layers.iter().enumerate() {
                            if !filter_lower.is_empty()
                                && !layer.name.to_lowercase().contains(&filter_lower)
                            {
                                continue;
                            }
                            let is_sel_layer = active_layer == Some(li);
                            let is_vis = cad.layer_visible.get(li).copied().unwrap_or(true);
                            let has_entities = layer.entity_count > 0;

                            let row_bg = if is_sel_layer {
                                p.accent_soft
                            } else {
                                Color32::TRANSPARENT
                            };
                            let row_stroke = if is_sel_layer {
                                Stroke::new(1.0, p.accent_border)
                            } else {
                                Stroke::NONE
                            };
                            egui::Frame::new()
                                .fill(row_bg)
                                .stroke(row_stroke)
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(egui::Margin::symmetric(5, 3))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 7.0;
                                        if let Some(vis) = cad.layer_visible.get_mut(li) {
                                            layer_check(ui, &p, vis);
                                        }

                                        // 除最左显隐勾选框外的整行区域：原生 allocate_exact_size 保证 100% 响应单击/双击与悬停反馈
                                        let row_w = ui.available_width().max(80.0);
                                        let (row_rect, row_resp) = ui.allocate_exact_size(
                                            Vec2::new(row_w, 20.0),
                                            egui::Sense::click(),
                                        );
                                        let row_resp =
                                            row_resp.on_hover_cursor(egui::CursorIcon::PointingHand);

                                        let painter = ui.painter();
                                        if row_resp.hovered() && !is_sel_layer {
                                            painter.rect_filled(
                                                row_rect.expand2(Vec2::new(3.0, 1.0)),
                                                CornerRadius::same(4),
                                                p.surface_hover,
                                            );
                                        }

                                        let cy = row_rect.center().y;

                                        // 8.4px 精致圆形色标（带极细描边防止白/黑点隐身）
                                        let swatch_col = if layer.is_aci7 {
                                            if self.dark_theme {
                                                Color32::from_rgb(236, 240, 248)
                                            } else {
                                                Color32::from_rgb(24, 28, 36)
                                            }
                                        } else {
                                            Color32::from_rgb(
                                                layer.default_color[0],
                                                layer.default_color[1],
                                                layer.default_color[2],
                                            )
                                        };
                                        let dot_c = Pos2::new(row_rect.min.x + 5.0, cy);
                                        painter.circle_filled(dot_c, 4.2, swatch_col);
                                        painter.circle_stroke(
                                            dot_c,
                                            4.2,
                                            Stroke::new(0.75, p.border_strong),
                                        );

                                        // 右侧等宽计数
                                        let cnt_col = if is_sel_layer {
                                            p.accent_text
                                        } else if has_entities {
                                            p.text_secondary
                                        } else {
                                            p.text_muted
                                        };
                                        let cnt_galley = painter.layout_no_wrap(
                                            format!("{}", layer.entity_count),
                                            FontId::monospace(11.0),
                                            cnt_col,
                                        );
                                        let cnt_w = cnt_galley.size().x;
                                        let cnt_pos = Pos2::new(
                                            row_rect.max.x - cnt_w - 2.0,
                                            cy - 0.5 * cnt_galley.size().y,
                                        );
                                        painter.galley(cnt_pos, cnt_galley, cnt_col);

                                        // 图层名（单行裁剪防挤压计数，无图元图层自然弱化）
                                        let fg = if is_sel_layer {
                                            p.accent_text
                                        } else if !is_vis {
                                            p.text_muted
                                        } else if has_entities {
                                            p.text_primary
                                        } else {
                                            p.text_secondary
                                        };
                                        let name_x = row_rect.min.x + 16.0;
                                        let name_max_x = (row_rect.max.x - cnt_w - 10.0).max(name_x + 20.0);
                                        let name_galley = painter.layout_no_wrap(
                                            layer.name.clone(),
                                            FontId::proportional(12.5),
                                            fg,
                                        );
                                        let clipped = painter.with_clip_rect(Rect::from_min_max(
                                            Pos2::new(name_x, row_rect.min.y),
                                            Pos2::new(name_max_x, row_rect.max.y),
                                        ));
                                        clipped.galley(
                                            Pos2::new(name_x, cy - 0.5 * name_galley.size().y),
                                            name_galley,
                                            fg,
                                        );

                                        if row_resp.double_clicked() {
                                            isolate_layer = Some(li);
                                            cad.selected_layer = Some(li);
                                            cad.selected_entity = None;
                                        } else if row_resp.clicked() {
                                            if cad.selected_layer == Some(li) {
                                                cad.selected_layer = None;
                                            } else {
                                                cad.selected_layer = Some(li);
                                                cad.selected_entity = None;
                                            }
                                        }
                                        row_resp.on_hover_text(format!(
                                            "图层: {}\n线型: {}\n图元数: {}\n单击选中并在画布高亮此图层 · 双击孤立仅显示",
                                            layer.name, layer.linetype, layer.entity_count
                                        ));
                                    });
                                });
                        }

                        if let Some(target) = isolate_layer {
                            for (i, v) in cad.layer_visible.iter_mut().enumerate() {
                                *v = i == target;
                            }
                        }
                    });
            });
    }

    /// 右上角零抖动悬浮检视卡片（浮于画布上方，绝不挤压画布宽度，高度随内容紧凑自适应）
    fn draw_floating_inspector(&mut self, ctx: &egui::Context) {
        if self.zen_mode && !self.show_search_panel {
            return;
        }

        let selected_entity_info = self.active_board_index().and_then(|bi| {
            let cad = self.boards[bi].as_cad()?;
            let eid = cad.selected_entity?;
            let ent = cad.current_space().entities.get(eid as usize)?;
            let layer = cad.asset.layers.get(ent.layer_idx as usize)?;
            Some((bi, cad.asset.units, eid, ent.clone(), layer.clone()))
        });

        let selected_layer_info = if selected_entity_info.is_none() {
            self.active_board_index().and_then(|bi| {
                let cad = self.boards[bi].as_cad()?;
                let li = cad.selected_layer?;
                let layer = cad.asset.layers.get(li)?;
                let is_vis = cad.layer_visible.get(li).copied().unwrap_or(true);
                Some((bi, li, is_vis, layer.clone()))
            })
        } else {
            None
        };

        if !self.show_search_panel
            && selected_entity_info.is_none()
            && selected_layer_info.is_none()
        {
            return;
        }

        let p = ThemePalette::for_mode(self.dark_theme);
        let top_y = if self.zen_mode { 14.0 } else { 56.0 };
        let card_bg = if self.dark_theme {
            Color32::from_rgba_unmultiplied(25, 29, 38, 244)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 248)
        };
        let card_shadow = egui::epaint::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, if self.dark_theme { 115 } else { 28 }),
        };
        let card_inner_w = 266.0;

        egui::Area::new(egui::Id::new("floating_inspector"))
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-14.0, top_y))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(10))
                    .shadow(card_shadow)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(card_inner_w);
                        let has_top_section =
                            selected_entity_info.is_some() || selected_layer_info.is_some();

                        // 1. 选中图元属性卡
                        if let Some((bi, doc_units, eid, ent, layer)) = selected_entity_info {
                            ui.horizontal(|ui| {
                                section_header(ui, &p, "选中图元", Some(&format!("#{}", eid)));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if mini_icon_btn(ui, &p, "×", false, "取消选中 (Esc)")
                                            .clicked()
                                        {
                                            if let Some(cad) = self.boards[bi].as_cad_mut() {
                                                cad.selected_entity = None;
                                            }
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);

                            egui::Frame::new()
                                .fill(p.surface_subtle)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(egui::Margin::same(9))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::Grid::new("entity_props_grid")
                                        .num_columns(2)
                                        .spacing([10.0, 5.0])
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new("所属图层")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&layer.name)
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.text_primary),
                                                )
                                                .truncate(),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("图元类型")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(ent.kind.label_zh())
                                                    .size(12.5)
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("线型")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&ent.linetype)
                                                        .size(12.5)
                                                        .color(p.text_primary),
                                                )
                                                .truncate(),
                                            );
                                            ui.end_row();

                                            if let Some(ref bn) = ent.block_name {
                                                ui.label(
                                                    egui::RichText::new("所属块")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(bn)
                                                            .size(12.5)
                                                            .color(p.text_primary),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.end_row();
                                            }
                                            if let Some(r) = ent.radius {
                                                ui.label(
                                                    egui::RichText::new("半径 / 直径")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.monospace(format!(
                                                    "R {} / Ø {}",
                                                    self.format_length(r, doc_units),
                                                    self.format_length(r * 2.0, doc_units)
                                                ));
                                                ui.end_row();
                                            }
                                            if let Some(len) = ent.length {
                                                ui.label(
                                                    egui::RichText::new("长度 / 周长")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.monospace(self.format_length(len, doc_units));
                                                ui.end_row();
                                            }
                                            if let Some(area) = ent.area {
                                                ui.label(
                                                    egui::RichText::new("闭合面积")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.monospace(self.format_area(area, doc_units));
                                                ui.end_row();
                                            }
                                            if let Some(ref txt) = ent.text_preview {
                                                ui.label(
                                                    egui::RichText::new("内容")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(txt)
                                                            .size(12.5)
                                                            .color(p.text_primary),
                                                    )
                                                    .wrap(),
                                                );
                                                ui.end_row();
                                            }
                                        });
                                });

                            ui.add_space(8.0);
                            let lidx = ent.layer_idx as usize;
                            let btn_w = (card_inner_w - 6.0) * 0.5;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("隐藏图层").size(12.0),
                                        )
                                        .min_size(Vec2::new(btn_w, 27.0)),
                                    )
                                    .clicked()
                                {
                                    if let Some(cad) = self.boards[bi].as_cad_mut() {
                                        if let Some(slot) = cad.layer_visible.get_mut(lidx) {
                                            *slot = false;
                                        }
                                        cad.selected_entity = None;
                                    }
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("仅看此层").size(12.0),
                                        )
                                        .min_size(Vec2::new(btn_w, 27.0)),
                                    )
                                    .clicked()
                                {
                                    if let Some(cad) = self.boards[bi].as_cad_mut() {
                                        for (i, v) in cad.layer_visible.iter_mut().enumerate() {
                                            *v = i == lidx;
                                        }
                                    }
                                }
                            });
                        } else if let Some((bi, li, is_vis, layer)) = selected_layer_info {
                            // 2. 选中图层检视卡（单击左侧图层触发，画布同步琥珀高亮）
                            let swatch_col = if layer.is_aci7 {
                                if self.dark_theme {
                                    Color32::from_rgb(236, 240, 248)
                                } else {
                                    Color32::from_rgb(24, 28, 36)
                                }
                            } else {
                                Color32::from_rgb(
                                    layer.default_color[0],
                                    layer.default_color[1],
                                    layer.default_color[2],
                                )
                            };

                            ui.horizontal(|ui| {
                                let (dot_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                                let c = dot_rect.center();
                                ui.painter().circle_filled(c, 4.5, swatch_col);
                                ui.painter().circle_stroke(
                                    c,
                                    4.5,
                                    Stroke::new(0.8, p.border_strong),
                                );
                                section_header(ui, &p, "选中图层", None);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if mini_icon_btn(ui, &p, "×", false, "取消选中 (Esc)")
                                            .clicked()
                                        {
                                            if let Some(cad) = self.boards[bi].as_cad_mut() {
                                                cad.selected_layer = None;
                                            }
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);

                            egui::Frame::new()
                                .fill(p.surface_subtle)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(egui::Margin::same(9))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::Grid::new("layer_props_grid")
                                        .num_columns(2)
                                        .spacing([10.0, 5.0])
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new("图层名称")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&layer.name)
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.text_primary),
                                                )
                                                .truncate(),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("当前状态")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(if is_vis {
                                                    "显示中 · 已高亮"
                                                } else {
                                                    "已隐藏"
                                                })
                                                .size(12.5)
                                                .color(if is_vis {
                                                    p.success
                                                } else {
                                                    p.text_muted
                                                }),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("默认线型")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&layer.linetype)
                                                        .size(12.5)
                                                        .color(p.text_primary),
                                                )
                                                .truncate(),
                                            );
                                            ui.end_row();

                                            ui.label(
                                                egui::RichText::new("图元数量")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!("{}", layer.entity_count))
                                                    .size(12.5)
                                                    .monospace()
                                                    .color(p.text_primary),
                                            );
                                            ui.end_row();
                                        });
                                });

                            ui.add_space(8.0);
                            let btn_w = (card_inner_w - 12.0) / 3.0;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let toggle_lbl = if is_vis { "隐藏图层" } else { "显示图层" };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(toggle_lbl).size(12.0),
                                        )
                                        .min_size(Vec2::new(btn_w, 27.0)),
                                    )
                                    .clicked()
                                {
                                    if let Some(cad) = self.boards[bi].as_cad_mut() {
                                        if let Some(slot) = cad.layer_visible.get_mut(li) {
                                            *slot = !*slot;
                                        }
                                    }
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("仅看此层").size(12.0),
                                        )
                                        .min_size(Vec2::new(btn_w, 27.0)),
                                    )
                                    .clicked()
                                {
                                    if let Some(cad) = self.boards[bi].as_cad_mut() {
                                        for (i, v) in cad.layer_visible.iter_mut().enumerate() {
                                            *v = i == li;
                                        }
                                    }
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("全部显示").size(12.0),
                                        )
                                        .min_size(Vec2::new(btn_w, 27.0)),
                                    )
                                    .clicked()
                                {
                                    if let Some(cad) = self.boards[bi].as_cad_mut() {
                                        for v in &mut cad.layer_visible {
                                            *v = true;
                                        }
                                    }
                                }
                            });
                        }

                        if has_top_section && self.show_search_panel {
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(8.0);
                        }

                        // 3. 文字搜索悬浮卡
                        if self.show_search_panel {
                            let hit_str = format!("{}", self.search_results.len());
                            ui.horizontal(|ui| {
                                section_header(ui, &p, "文字搜索", Some(&hit_str));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if mini_icon_btn(ui, &p, "×", false, "关闭搜索").clicked()
                                        {
                                            self.show_search_panel = false;
                                            self.search_highlight = None;
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);

                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.search_query)
                                    .hint_text("输入关键字（支持中英文）...")
                                    .margin(egui::Margin::symmetric(8, 5))
                                    .desired_width(ui.available_width()),
                            );
                            if self.focus_search_input {
                                resp.request_focus();
                                self.focus_search_input = false;
                            }
                            let mut changed = resp.changed();
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .checkbox(&mut self.search_all_boards, "跨全部画布图纸搜索")
                                    .changed()
                                {
                                    changed = true;
                                }
                            });
                            if changed {
                                self.run_text_search();
                            }

                            if !self.search_results.is_empty() {
                                ui.add_space(6.0);
                                let mut clicked_hit: Option<GlobalTextHit> = None;
                                egui::ScrollArea::vertical()
                                    .id_salt("search_results_scroll")
                                    .max_height(300.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 5.0;
                                        for hit in &self.search_results {
                                            let title = hit.matched.text.replace('\n', " ");
                                            let sub = format!(
                                                "{} · {} · {}",
                                                hit.board_name, hit.space_name, hit.layer_name
                                            );
                                            let card_w = ui.available_width().max(120.0);
                                            let (card_rect, card_resp) = ui.allocate_exact_size(
                                                Vec2::new(card_w, 44.0),
                                                egui::Sense::click(),
                                            );
                                            let card_resp = card_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            let painter = ui.painter();
                                            let bg = if card_resp.hovered() {
                                                p.surface_hover
                                            } else {
                                                p.surface_subtle
                                            };
                                            painter.rect_filled(card_rect, CornerRadius::same(7), bg);
                                            painter.rect_stroke(
                                                card_rect,
                                                CornerRadius::same(7),
                                                Stroke::new(
                                                    1.0,
                                                    if card_resp.hovered() {
                                                        p.accent_border
                                                    } else {
                                                        p.border
                                                    },
                                                ),
                                                StrokeKind::Inside,
                                            );
                                            let clip = painter.with_clip_rect(card_rect.shrink(6.0));
                                            let title_g = painter.layout_no_wrap(
                                                title,
                                                FontId::proportional(12.5),
                                                p.text_primary,
                                            );
                                            clip.galley(
                                                Pos2::new(card_rect.min.x + 9.0, card_rect.min.y + 6.0),
                                                title_g,
                                                p.text_primary,
                                            );
                                            let sub_g = painter.layout_no_wrap(
                                                sub,
                                                FontId::proportional(11.0),
                                                p.text_muted,
                                            );
                                            clip.galley(
                                                Pos2::new(card_rect.min.x + 9.0, card_rect.min.y + 24.0),
                                                sub_g,
                                                p.text_muted,
                                            );
                                            if card_resp.clicked() {
                                                clicked_hit = Some(hit.clone());
                                            }
                                        }
                                    });
                                if let Some(hit) = clicked_hit {
                                    self.jump_to_search_hit(&hit);
                                }
                            } else if !self.search_query.trim().is_empty() {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new("未找到匹配文字")
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                            }
                        }
                    });
            });
    }

    fn draw_bottom_status(&mut self, ui: &mut egui::Ui) {
        let p = ThemePalette::for_mode(self.dark_theme);
        let frame = egui::Frame::new()
            .fill(p.surface_bar)
            .inner_margin(egui::Margin::symmetric(12, 0))
            .stroke(Stroke::NONE);

        egui::Panel::bottom("bottom_status")
            .exact_size(28.0)
            .frame(frame)
            .show(ui, |ui| {
                let sr = ui.max_rect();
                ui.painter().line_segment(
                    [
                        Pos2::new(sr.min.x - 12.0, sr.min.y + 0.5),
                        Pos2::new(sr.max.x + 12.0, sr.min.y + 0.5),
                    ],
                    Stroke::new(1.0, p.border),
                );

                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if self.loading_count > 0 {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new(format!("正在解析 {} 个图纸...", self.loading_count))
                                .size(11.5)
                                .color(p.accent_text),
                        );
                        subtle_vsep(ui, &p);
                    }

                    if let Some((ref name, [wx, wy])) = self.hover_world_coord {
                        ui.label(
                            egui::RichText::new(format!("X {:>9.3}   Y {:>9.3}", wx, wy))
                                .size(11.5)
                                .monospace()
                                .color(p.text_primary),
                        );
                        ui.label(egui::RichText::new(name).size(11.5).color(p.text_muted));
                    } else {
                        ui.label(
                            egui::RichText::new("中键/右键平移 · 滚轮缩放 · Tab 极简模式 · 拖放 DWG / DXF / PDF / 图片")
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }

                    if let Some((_, _, snap_kind)) = self.hover_snap {
                        subtle_vsep(ui, &p);
                        ui.label(
                            egui::RichText::new(format!("● 捕捉 {}", snap_kind.label_zh()))
                                .size(11.5)
                                .strong()
                                .color(p.success),
                        );
                    }

                    if let Some(ref toast) = self.entity_area_toast {
                        subtle_vsep(ui, &p);
                        ui.label(egui::RichText::new(toast).size(11.5).color(p.accent_text));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if let Some(ref msg) = self.status_toast {
                            ui.label(
                                egui::RichText::new(msg)
                                    .size(11.5)
                                    .color(p.text_secondary),
                            );
                            subtle_vsep(ui, &p);
                        }
                        if let Some(bi) = self.active_board_index() {
                            let summary = match &self.boards[bi].content {
                                BoardContent::Cad(cad) => {
                                    let sp = cad.current_space();
                                    format!(
                                        "{} · {} · {} 线段 · {} 文字 · {:.1}ms",
                                        cad.asset.version,
                                        sp.name,
                                        sp.segments.len(),
                                        sp.texts.len(),
                                        cad.asset.load_ms
                                    )
                                }
                                BoardContent::Raster(r) => {
                                    let dims = r.active_page_dims();
                                    match r.asset.kind {
                                        RasterKind::Pdf => {
                                            let total = r.asset.page_count();
                                            if total > 1 {
                                                format!(
                                                    "PDF · 第 {}/{} 页 · {}×{} px · {:.1}ms",
                                                    r.active_page + 1,
                                                    total,
                                                    dims[0],
                                                    dims[1],
                                                    r.asset.load_ms
                                                )
                                            } else {
                                                format!(
                                                    "PDF · {}×{} px · {:.1}ms",
                                                    dims[0], dims[1], r.asset.load_ms
                                                )
                                            }
                                        }
                                        RasterKind::Image => {
                                            let orig = r.asset.page_size(0);
                                            format!(
                                                "{} · {:.0}×{:.0} px · {:.1}ms",
                                                r.asset.format_badge,
                                                orig[0],
                                                orig[1],
                                                r.asset.load_ms
                                            )
                                        }
                                    }
                                }
                            };
                            ui.label(
                                egui::RichText::new(summary)
                                    .size(11.5)
                                    .color(p.text_muted),
                            );
                        }
                    });
                });
            });
    }

    fn draw_export_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.show_export_dialog {
            return;
        }
        let Some(bi) = self.active_board_index() else {
            self.show_export_dialog = false;
            return;
        };
        let Some(cad) = self.boards[bi].as_cad() else {
            self.show_export_dialog = false;
            return;
        };
        let board_name = cad.asset.name.clone();
        let space_name = cad.current_space().name.clone();

        let mut open = self.show_export_dialog;
        let mut trigger_export = false;

        egui::Window::new("导出当前单张图纸")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!("目标图纸: {} ({})", board_name, space_name));
                ui.separator();

                egui::Grid::new("export_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("导出格式:");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut self.export_format, ExportFormat::Pdf, "真矢量 PDF");
                            ui.radio_value(&mut self.export_format, ExportFormat::Png, "高清 PNG");
                        });
                        ui.end_row();

                        ui.label("导出范围:");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut self.export_scope, ExportScope::FullExtents, "整图范围");
                            ui.radio_value(&mut self.export_scope, ExportScope::CurrentView, "当前屏幕视野");
                        });
                        ui.end_row();

                        ui.label("颜色风格:");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut self.export_style, ExportStyle::WhiteColor, "白底原色");
                            ui.radio_value(&mut self.export_style, ExportStyle::WhiteMonochrome, "黑白工程");
                            if self.export_format == ExportFormat::Png {
                                ui.radio_value(&mut self.export_style, ExportStyle::DarkColor, "深色原色");
                                ui.radio_value(&mut self.export_style, ExportStyle::TransparentColor, "透明底");
                            }
                        });
                        ui.end_row();

                        if self.export_format == ExportFormat::Png {
                            ui.label("图片分辨率:");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut self.export_png_dim, 2400, "2400px");
                                ui.radio_value(&mut self.export_png_dim, 3840, "4K (3840px)");
                                ui.radio_value(&mut self.export_png_dim, 4800, "超清 (4800px)");
                            });
                            ui.end_row();
                        } else {
                            ui.label("PDF 幅面:");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut self.export_pdf_mm, 297.0, "A4 (297mm)");
                                ui.radio_value(&mut self.export_pdf_mm, 420.0, "A3 (420mm)");
                                ui.radio_value(&mut self.export_pdf_mm, 594.0, "A2 (594mm)");
                                ui.radio_value(&mut self.export_pdf_mm, 841.0, "A1 (841mm)");
                            });
                            ui.end_row();
                        }
                    });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("选择位置并导出").clicked() {
                        trigger_export = true;
                    }
                    if ui.button("取消").clicked() {
                        self.show_export_dialog = false;
                    }
                });
            });

        if !open {
            self.show_export_dialog = false;
        }

        if trigger_export {
            self.execute_export(bi, frame);
            self.show_export_dialog = false;
        }
    }

    fn execute_export(&mut self, bi: usize, frame: &eframe::Frame) {
        let board = &self.boards[bi];
        let Some(cad) = board.as_cad() else {
            return;
        };
        let stem = Path::new(&cad.asset.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("drawing");
        let sp = cad.current_space();

        let region_local = match self.export_scope {
            ExportScope::FullExtents => None,
            ExportScope::CurrentView => {
                let b_rect = board.screen_rect(&self.camera, self.last_canvas_rect);
                let vis = b_rect.intersect(self.last_canvas_rect);
                if vis.width() > 4.0 && vis.height() > 4.0 {
                    let tl = board.screen_to_local(vis.min, &self.camera, self.last_canvas_rect);
                    let br = board.screen_to_local(vis.max, &self.camera, self.last_canvas_rect);
                    Some([
                        tl[0].min(br[0]),
                        tl[1].min(br[1]),
                        tl[0].max(br[0]),
                        tl[1].max(br[1]),
                    ])
                } else {
                    None
                }
            }
        };

        match self.export_format {
            ExportFormat::Pdf => {
                let default_name = format!("{}_{}.pdf", stem, sp.name);
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(&default_name)
                    .add_filter("PDF 矢量图纸", &["pdf"])
                    .save_file()
                {
                    let opts = PdfExportOptions {
                        monochrome: self.export_style == ExportStyle::WhiteMonochrome,
                        region_local,
                        max_page_mm: self.export_pdf_mm,
                        margin_mm: 10.0,
                    };
                    match export_space_to_pdf(
                        &cad.asset,
                        cad.active_space,
                        &cad.layer_visible,
                        &opts,
                        self.cjk_font.as_deref(),
                        &path,
                    ) {
                        Ok([w, h]) => {
                            self.status_toast = Some(format!(
                                "已导出矢量 PDF ({:.0}x{:.0}mm): {}",
                                w,
                                h,
                                path.display()
                            ));
                        }
                        Err(e) => {
                            self.status_toast = Some(format!("导出 PDF 失败: {}", e));
                        }
                    }
                }
            }
            ExportFormat::Png => {
                let default_name = format!("{}_{}.png", stem, sp.name);
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(&default_name)
                    .add_filter("PNG 高清图像", &["png"])
                    .save_file()
                {
                    if let Some(rs) = frame.wgpu_render_state() {
                        let opts = PngExportOptions {
                            max_dimension_px: self.export_png_dim,
                            style: self.export_style,
                            region_local,
                            margin_ratio: 0.04,
                        };
                        match export_space_to_png(
                            &rs.device,
                            &rs.queue,
                            &cad.asset,
                            cad.active_space,
                            &cad.layer_visible,
                            &opts,
                            self.cjk_font.clone(),
                            &path,
                        ) {
                            Ok([w, h]) => {
                                self.status_toast = Some(format!(
                                    "已导出高清 PNG ({}x{}): {}",
                                    w,
                                    h,
                                    path.display()
                                ));
                            }
                            Err(e) => {
                                self.status_toast = Some(format!("导出 PNG 失败: {}", e));
                            }
                        }
                    }
                }
            }
        }
    }

    fn draw_diff_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_diff_dialog {
            return;
        }
        let candidates: Vec<(u64, String)> = self
            .boards
            .iter()
            .filter_map(|b| {
                let cad = b.as_cad()?;
                if cad.asset.is_diff {
                    return None;
                }
                Some((
                    b.id,
                    format!("{} [{}]", cad.asset.name, cad.current_space().name),
                ))
            })
            .collect();
        if candidates.len() < 2 {
            self.show_diff_dialog = false;
            return;
        }

        let name_of = |id: Option<u64>| -> String {
            id.and_then(|k| candidates.iter().find(|(cid, _)| *cid == k))
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| "请选择图纸".to_string())
        };

        let mut open = self.show_diff_dialog;
        let mut run_diff = false;

        egui::Window::new("两图叠图差异比对")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.weak("生成 3 图层差异画板：灰色=未变更 · 绿色=新增(+) · 红色=删除(-)");
                ui.separator();

                egui::Grid::new("diff_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("基准图 (旧版):");
                        egui::ComboBox::from_id_salt("diff_base_cb")
                            .width(260.0)
                            .selected_text(name_of(self.diff_base_board))
                            .show_ui(ui, |ui| {
                                for (cid, cname) in &candidates {
                                    ui.selectable_value(&mut self.diff_base_board, Some(*cid), cname);
                                }
                            });
                        ui.end_row();

                        ui.label("对比图 (新版):");
                        egui::ComboBox::from_id_salt("diff_target_cb")
                            .width(260.0)
                            .selected_text(name_of(self.diff_target_board))
                            .show_ui(ui, |ui| {
                                for (cid, cname) in &candidates {
                                    ui.selectable_value(&mut self.diff_target_board, Some(*cid), cname);
                                }
                            });
                        ui.end_row();

                        ui.label("坐标对齐方式:");
                        ui.vertical(|ui| {
                            for mode in [
                                DiffAlignMode::WorldCoords,
                                DiffAlignMode::BoundsCenter,
                                DiffAlignMode::BoundsBottomLeft,
                            ] {
                                ui.radio_value(&mut self.diff_align, mode, mode.label_zh());
                            }
                        });
                        ui.end_row();

                        ui.label("重合容差 (图元单位):");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut self.diff_tolerance)
                                    .speed(0.01)
                                    .range(0.0001..=100.0)
                                    .max_decimals(4),
                            );
                            for &preset in &[0.01, 0.05, 0.5, 2.0] {
                                if ui.small_button(format!("{}", preset)).clicked() {
                                    self.diff_tolerance = preset;
                                }
                            }
                        });
                        ui.end_row();
                    });

                ui.add_space(10.0);
                let valid = self.diff_base_board.is_some()
                    && self.diff_target_board.is_some()
                    && self.diff_base_board != self.diff_target_board;
                ui.horizontal(|ui| {
                    if ui.add_enabled(valid, egui::Button::new("生成叠图比对画板")).clicked() {
                        run_diff = true;
                    }
                    if ui.button("取消").clicked() {
                        self.show_diff_dialog = false;
                    }
                    if !valid {
                        ui.colored_label(Color32::from_rgb(245, 160, 75), "请选择两张不同的图纸");
                    }
                });
            });

        if !open {
            self.show_diff_dialog = false;
        }
        if run_diff {
            self.execute_diff();
            self.show_diff_dialog = false;
        }
    }

    fn execute_diff(&mut self) {
        let (Some(bid), Some(tid)) = (self.diff_base_board, self.diff_target_board) else {
            return;
        };
        let (Some(base_cad), Some(target_cad)) = (
            self.boards.iter().find(|b| b.id == bid).and_then(|b| b.as_cad()),
            self.boards.iter().find(|b| b.id == tid).and_then(|b| b.as_cad()),
        ) else {
            return;
        };

        let opts = DiffOptions {
            align: self.diff_align,
            tolerance: self.diff_tolerance,
        };
        let (diff_asset, stats) = compute_diff_asset(
            &base_cad.asset,
            base_cad.active_space,
            &base_cad.layer_visible,
            &target_cad.asset,
            target_cad.active_space,
            &target_cad.layer_visible,
            &opts,
        );
        let diff_arc = Arc::new(diff_asset);
        let id = self.next_board_id;
        self.next_board_id += 1;

        let temp = DrawingBoard::new_cad(id, Arc::clone(&diff_arc), [0.0, 0.0]);
        let pos = next_board_placement(&self.boards, temp.canvas_size());
        let mut board = DrawingBoard::new_cad(id, Arc::clone(&diff_arc), pos);
        board.load_seq = self.next_load_seq;
        self.next_load_seq += 1;
        fit_camera_to_board(&mut self.camera, &board, self.last_canvas_rect);

        self.pending_gpu_uploads.push((id, diff_arc));
        self.boards.push(board);
        self.active_board_id = Some(id);
        self.status_toast = Some(format!(
            "比对完成 ({:.1}ms): 未变更 {} | 新增 +{} 线/+{} 字 | 删除 -{} 线/-{} 字",
            stats.elapsed_ms,
            stats.unchanged_segments,
            stats.added_segments,
            stats.added_texts,
            stats.removed_segments,
            stats.removed_texts
        ));
    }

    fn draw_about_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_about_dialog {
            return;
        }
        let p = ThemePalette::for_mode(self.dark_theme);
        let backdrop = if self.dark_theme {
            Color32::from_rgba_unmultiplied(0, 0, 0, 128)
        } else {
            Color32::from_rgba_unmultiplied(15, 23, 42, 72)
        };
        let card_shadow = egui::epaint::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, if self.dark_theme { 150 } else { 42 }),
        };
        let modal_frame = egui::Frame::new()
            .fill(p.surface_elevated)
            .stroke(Stroke::new(1.0, p.border_strong))
            .corner_radius(CornerRadius::same(12))
            .shadow(card_shadow)
            .inner_margin(egui::Margin::same(18));

        let mut close_now = false;
        let modal = egui::Modal::new(egui::Id::new("about_zencad_modal"))
            .frame(modal_frame)
            .backdrop_color(backdrop)
            .show(ctx, |ui| {
                ui.set_width(430.0);

                // 顶栏：左侧「关于 / 快捷键」双标签胶囊，右侧极简关闭按钮
                ui.horizontal(|ui| {
                    egui::Frame::new()
                        .fill(p.surface_subtle)
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(3, 2))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if segment_tab(ui, &p, self.about_tab == AboutTab::About, "关于")
                                .clicked()
                            {
                                self.about_tab = AboutTab::About;
                            }
                            if segment_tab(ui, &p, self.about_tab == AboutTab::Shortcuts, "快捷键")
                                .clicked()
                            {
                                self.about_tab = AboutTab::Shortcuts;
                            }
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if mini_icon_btn(ui, &p, "×", false, "关闭 (Esc)").clicked() {
                            close_now = true;
                        }
                    });
                });

                ui.add_space(14.0);

                match self.about_tab {
                    AboutTab::About => {
                        // 1. 品牌标识头：Logo + ZenCAD + 版本/协议胶囊 + 产品定位
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            self.paint_brand_icon(ui, 52.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    ui.label(
                                        egui::RichText::new("ZenCAD")
                                            .size(20.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    paint_pill(
                                        ui,
                                        p.accent_soft,
                                        Some(p.accent_border),
                                        p.accent_text,
                                        APP_VERSION,
                                    );
                                    paint_pill(
                                        ui,
                                        p.surface_subtle,
                                        Some(p.border),
                                        p.text_secondary,
                                        APP_LICENSE,
                                    );
                                });
                                ui.label(
                                    egui::RichText::new(APP_TAGLINE)
                                        .size(13.0)
                                        .color(p.text_secondary),
                                );
                            });
                        });

                        ui.add_space(16.0);

                        // 2. 开源仓库与问题反馈卡片
                        egui::Frame::new()
                            .fill(p.surface_subtle)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(egui::Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 8.0;

                                // 行 1：GitHub 开源仓库 + 复制按钮
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("开源仓库")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    ui.add_space(6.0);
                                    let link = ui
                                        .add(
                                            egui::Label::new(
                                                egui::RichText::new("github.com/alaonx/ZenCAD")
                                                    .size(12.5)
                                                    .color(p.accent_text),
                                            )
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!("在浏览器中打开 {}", GITHUB_REPO_URL));
                                    if link.clicked() {
                                        open_external_url(GITHUB_REPO_URL);
                                        self.status_toast =
                                            Some("正在浏览器打开 GitHub 开源仓库".to_string());
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new("复制")
                                                            .size(11.5)
                                                            .color(p.text_secondary),
                                                    )
                                                    .min_size(Vec2::new(46.0, 22.0)),
                                                )
                                                .on_hover_text("复制 GitHub 仓库地址")
                                                .clicked()
                                            {
                                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                                    let _ = cb.set_text(GITHUB_REPO_URL.to_string());
                                                    self.status_toast = Some(format!(
                                                        "已复制仓库地址: {}",
                                                        GITHUB_REPO_URL
                                                    ));
                                                }
                                            }
                                        },
                                    );
                                });

                                ui.separator();

                                // 行 2：问题反馈 (GitHub Issues)
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("问题反馈")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    ui.add_space(6.0);
                                    let issue_link = ui
                                        .add(
                                            egui::Label::new(
                                                egui::RichText::new("GitHub Issues · 反馈图纸问题或建议")
                                                    .size(12.5)
                                                    .color(p.accent_text),
                                            )
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "在浏览器中打开 {}",
                                            GITHUB_ISSUES_URL
                                        ));
                                    if issue_link.clicked() {
                                        open_external_url(GITHUB_ISSUES_URL);
                                        self.status_toast =
                                            Some("正在浏览器打开 GitHub Issues".to_string());
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new("↗")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                        },
                                    );
                                });

                                ui.separator();

                                // 行 3：纯手动检查更新（平时零联网，仅点击触发）
                                let mut trigger_check = false;
                                let mut open_download: Option<String> = None;
                                let mut release_summary: Option<String> = None;

                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("版本更新")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    ui.add_space(6.0);
                                    match &self.update_state {
                                        UpdateUiState::Idle => {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "当前 {}",
                                                    APP_VERSION
                                                ))
                                                .size(12.0)
                                                .color(p.text_secondary),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                egui::RichText::new("检查更新")
                                                                    .size(11.5)
                                                                    .color(p.text_primary),
                                                            )
                                                            .min_size(Vec2::new(64.0, 22.0)),
                                                        )
                                                        .on_hover_text(
                                                            "手动查询 GitHub Releases 是否有新版本（不会在后台自动联网）",
                                                        )
                                                        .clicked()
                                                    {
                                                        trigger_check = true;
                                                    }
                                                },
                                            );
                                        }
                                        UpdateUiState::Checking => {
                                            ui.spinner();
                                            ui.label(
                                                egui::RichText::new("正在检查 GitHub 最新版本...")
                                                    .size(12.0)
                                                    .color(p.text_secondary),
                                            );
                                        }
                                        UpdateUiState::Done(UpdateCheckResult::UpToDate {
                                            latest_tag,
                                        }) => {
                                            let msg = match latest_tag {
                                                Some(tag) => format!("已是最新版本 ({})", tag),
                                                None => "已是最新版本".to_string(),
                                            };
                                            ui.label(
                                                egui::RichText::new(msg)
                                                    .size(12.0)
                                                    .color(p.success),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                egui::RichText::new("重新检查")
                                                                    .size(11.5)
                                                                    .color(p.text_secondary),
                                                            )
                                                            .min_size(Vec2::new(64.0, 22.0)),
                                                        )
                                                        .clicked()
                                                    {
                                                        trigger_check = true;
                                                    }
                                                },
                                            );
                                        }
                                        UpdateUiState::Done(UpdateCheckResult::Available(info)) => {
                                            release_summary = info.summary.clone();
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "发现新版本 {}",
                                                    info.tag_name
                                                ))
                                                .size(12.5)
                                                .strong()
                                                .color(p.accent_text),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                egui::RichText::new("前往下载 ↗")
                                                                    .size(11.5)
                                                                    .strong()
                                                                    .color(p.accent_text),
                                                            )
                                                            .fill(p.accent_soft)
                                                            .stroke(Stroke::new(
                                                                1.0,
                                                                p.accent_border,
                                                            ))
                                                            .min_size(Vec2::new(76.0, 22.0)),
                                                        )
                                                        .on_hover_text(&info.html_url)
                                                        .clicked()
                                                    {
                                                        open_download = Some(info.html_url.clone());
                                                    }
                                                },
                                            );
                                        }
                                        UpdateUiState::Done(UpdateCheckResult::Failed(err)) => {
                                            let err_w = (ui.available_width() - 62.0).max(80.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(err_w, 20.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(err)
                                                                .size(11.5)
                                                                .color(p.danger),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(err);
                                                },
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                egui::RichText::new("重试")
                                                                    .size(11.5)
                                                                    .color(p.text_secondary),
                                                            )
                                                            .min_size(Vec2::new(46.0, 22.0)),
                                                        )
                                                        .clicked()
                                                    {
                                                        trigger_check = true;
                                                    }
                                                },
                                            );
                                        }
                                    }
                                });

                                if let Some(summary) = release_summary {
                                    ui.add_space(4.0);
                                    egui::Frame::new()
                                        .fill(p.surface_elevated)
                                        .stroke(Stroke::new(1.0, p.border))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(egui::Margin::symmetric(9, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.label(
                                                egui::RichText::new(summary)
                                                    .size(11.5)
                                                    .color(p.text_secondary),
                                            );
                                        });
                                }

                                if trigger_check {
                                    self.start_update_check(ctx);
                                }
                                if let Some(url) = open_download {
                                    open_external_url(&url);
                                    self.status_toast =
                                        Some("正在浏览器打开 GitHub Releases 下载页".to_string());
                                }
                            });

                        ui.add_space(14.0);

                        // 3. 底栏本地离线隐私承诺
                        ui.horizontal(|ui| {
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                            ui.painter()
                                .circle_filled(dot_rect.center(), 3.2, p.success);
                            ui.label(
                                egui::RichText::new(APP_PRIVACY_NOTE)
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        });
                    }
                    AboutTab::Shortcuts => {
                        let sections: &[(&str, &[(&str, &str)])] = &[
                            (
                                "工具与测量",
                                &[
                                    ("V / D / A / S", "切换 选择 / 测距 / 测面积 / 框选截图"),
                                    ("按住 Shift / F8", "临时或常驻正交锁定（水平 / 垂直）"),
                                    ("F3", "开启 / 关闭对象捕捉 (OSNAP)"),
                                    ("右键 / Enter", "测面积闭合多边形（Alt+点闭合图元直读）"),
                                ],
                            ),
                            (
                                "视图与效率",
                                &[
                                    ("F / L", "适应全部画板 / 显隐左侧图层面板"),
                                    ("Tab / F11", "进入或退出无干扰极简模式"),
                                    ("Ctrl+F", "跨全部画布图纸文字搜索"),
                                    ("Ctrl+C / Ctrl+Shift+C", "智能复制图元或视野 / 框选高清截图"),
                                ],
                            ),
                            (
                                "画布与图层",
                                &[
                                    ("中键 / 右键 / Space+左键", "平移无限画布（滚轮以光标为中心缩放）"),
                                    ("左键拖拽画布", "自由框选多张图纸（批量复制名称 / 关闭）"),
                                    ("PageUp / PageDown", "多页 PDF 画板快速切换上下页"),
                                    ("单击 / 双击图层行", "画布高亮选中图层 / 孤立仅显示该图层"),
                                    ("Esc", "取消测量、清除选中或关闭当前弹窗"),
                                ],
                            ),
                        ];

                        ui.spacing_mut().item_spacing.y = 10.0;
                        for (title, rows) in sections {
                            ui.label(
                                egui::RichText::new(*title)
                                    .size(12.0)
                                    .strong()
                                    .color(p.text_secondary),
                            );
                            egui::Frame::new()
                                .fill(p.surface_subtle)
                                .stroke(Stroke::new(1.0, p.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    for (keys, desc) in *rows {
                                        ui.horizontal(|ui| {
                                            paint_keycap(ui, &p, keys);
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        egui::RichText::new(*desc)
                                                            .size(12.0)
                                                            .color(p.text_primary),
                                                    );
                                                },
                                            );
                                        });
                                    }
                                });
                        }
                    }
                }
            });

        if close_now || modal.should_close() {
            self.show_about_dialog = false;
        }
    }

    fn draw_clear_all_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_clear_all_dialog {
            return;
        }
        if self.boards.is_empty() {
            self.show_clear_all_dialog = false;
            return;
        }
        let p = ThemePalette::for_mode(self.dark_theme);
        let backdrop = if self.dark_theme {
            Color32::from_rgba_unmultiplied(0, 0, 0, 128)
        } else {
            Color32::from_rgba_unmultiplied(15, 23, 42, 72)
        };
        let card_shadow = egui::epaint::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, if self.dark_theme { 150 } else { 42 }),
        };
        let modal_frame = egui::Frame::new()
            .fill(p.surface_elevated)
            .stroke(Stroke::new(1.0, p.border_strong))
            .corner_radius(CornerRadius::same(12))
            .shadow(card_shadow)
            .inner_margin(egui::Margin::same(18));

        let board_count = self.boards.len();
        let mut cancel_now = false;
        let mut confirm_now = false;

        let modal = egui::Modal::new(egui::Id::new("clear_all_boards_modal"))
            .frame(modal_frame)
            .backdrop_color(backdrop)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("清空全部图纸")
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if mini_icon_btn(ui, &p, "×", false, "取消 (Esc)").clicked() {
                            cancel_now = true;
                        }
                    });
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(format!(
                        "确定要清空画布中的全部 {} 张图纸并释放内存吗？",
                        board_count
                    ))
                    .size(12.5)
                    .color(p.text_secondary),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let danger_bg = Color32::from_rgba_unmultiplied(
                            220,
                            38,
                            38,
                            if self.dark_theme { 56 } else { 24 },
                        );
                        let danger_border = Color32::from_rgba_unmultiplied(
                            239,
                            68,
                            68,
                            if self.dark_theme { 160 } else { 110 },
                        );
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("确认清空")
                                        .size(12.5)
                                        .strong()
                                        .color(p.danger),
                                )
                                .fill(danger_bg)
                                .stroke(Stroke::new(1.0, danger_border))
                                .min_size(Vec2::new(82.0, 28.0)),
                            )
                            .clicked()
                        {
                            confirm_now = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("取消")
                                        .size(12.5)
                                        .color(p.text_primary),
                                )
                                .min_size(Vec2::new(68.0, 28.0)),
                            )
                            .clicked()
                        {
                            cancel_now = true;
                        }
                    });
                });
            });

        if confirm_now {
            self.clear_all_boards();
            self.show_clear_all_dialog = false;
        } else if cancel_now || modal.should_close() {
            self.show_clear_all_dialog = false;
        }
    }

    /// 框选多张图纸时在画布底部居中浮出的零抖动批量操作胶囊（不遮挡画板标题栏）
    fn draw_multi_select_bar(&mut self, ctx: &egui::Context) {
        let count = self.selected_boards.len();
        if count < 2 {
            return;
        }
        let p = ThemePalette::for_mode(self.dark_theme);
        let bg = if self.dark_theme {
            Color32::from_rgba_unmultiplied(25, 29, 38, 244)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 248)
        };
        let shadow = egui::epaint::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, if self.dark_theme { 115 } else { 28 }),
        };
        let screen_cx = ctx.content_rect().center().x;
        let canvas_cx = self.last_canvas_rect.center().x;
        let offset_x = canvas_cx - screen_cx;
        let bottom_offset = if self.zen_mode { -18.0 } else { -44.0 };

        let mut copy_all = false;
        let mut close_selected = false;
        let mut clear_sel = false;

        egui::Area::new(egui::Id::new("multi_select_bar"))
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(offset_x, bottom_offset))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0, p.accent_border))
                    .corner_radius(CornerRadius::same(18))
                    .shadow(shadow)
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            paint_pill(
                                ui,
                                p.accent_soft,
                                Some(p.accent_border),
                                p.accent_text,
                                &format!("已选 {} 张", count),
                            );
                            subtle_vsep(ui, &p);
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("复制全部名称")
                                            .size(12.0)
                                            .strong()
                                            .color(p.accent_text),
                                    )
                                    .fill(p.accent_soft)
                                    .stroke(Stroke::new(1.0, p.accent_border))
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(Vec2::new(92.0, 24.0)),
                                )
                                .on_hover_text("按画布顺序换行复制全部选中图纸名称 (Ctrl+C)")
                                .clicked()
                            {
                                copy_all = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("关闭选中")
                                            .size(12.0)
                                            .color(p.danger),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(Vec2::new(62.0, 24.0)),
                                )
                                .on_hover_text("关闭当前选中的全部图纸")
                                .clicked()
                            {
                                close_selected = true;
                            }
                            if mini_icon_btn(ui, &p, "×", false, "取消多选 (Esc)").clicked() {
                                clear_sel = true;
                            }
                        });
                    });
            });

        if copy_all {
            self.copy_selected_board_names();
        }
        if close_selected {
            self.close_selected_boards();
        }
        if clear_sel {
            self.selected_boards.clear();
        }
    }

    fn draw_zen_floating_bar(&mut self, ctx: &egui::Context) {
        if !self.zen_mode {
            return;
        }
        let p = ThemePalette::for_mode(self.dark_theme);
        let bg = if self.dark_theme {
            Color32::from_rgba_unmultiplied(22, 26, 34, 232)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 238)
        };

        egui::Area::new(egui::Id::new("zen_floating_bar"))
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let (zen_icon_rect, zen_icon_resp) = ui.allocate_exact_size(
                                Vec2::splat(22.0),
                                egui::Sense::click(),
                            );
                            let zen_icon_resp = zen_icon_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("关于 ZenCAD ({}) 与快捷键速查", APP_VERSION));
                            if zen_icon_resp.hovered() {
                                ui.painter().rect_filled(
                                    zen_icon_rect.expand(2.0),
                                    CornerRadius::same(5),
                                    p.surface_hover,
                                );
                            }
                            if let Some(ref tex) = self.brand_icon_tex {
                                ui.painter().image(
                                    tex.id(),
                                    zen_icon_rect.shrink(1.0),
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            if zen_icon_resp.clicked() {
                                self.about_tab = AboutTab::About;
                                self.show_about_dialog = true;
                            }
                            subtle_vsep(ui, &p);
                            if segment_tab_key(ui, &p, self.tool == ToolMode::Select, "选择", "V").clicked() {
                                self.tool = ToolMode::Select;
                                self.snip_drag_start = None;
                            }
                            if segment_tab_key(ui, &p, self.tool == ToolMode::MeasureDistance, "测距", "D")
                                .clicked()
                            {
                                self.tool = ToolMode::MeasureDistance;
                                self.measure_dist = None;
                                self.snip_drag_start = None;
                            }
                            if segment_tab_key(ui, &p, self.tool == ToolMode::MeasureArea, "测面积", "A")
                                .clicked()
                            {
                                self.tool = ToolMode::MeasureArea;
                                self.measure_area = None;
                                self.snip_drag_start = None;
                            }
                            if segment_tab_key(ui, &p, self.tool == ToolMode::SnipClipboard, "截图", "S")
                                .clicked()
                            {
                                self.tool = ToolMode::SnipClipboard;
                                self.snip_drag_start = None;
                            }
                            if toolbar_toggle(ui, &p, self.ortho_enabled, "正交")
                                .on_hover_text("正交锁定 (F8 / 按住 Shift)")
                                .clicked()
                            {
                                self.ortho_enabled = !self.ortho_enabled;
                            }
                            subtle_vsep(ui, &p);
                            if toolbar_btn(ui, &p, "适应", true).clicked() {
                                fit_camera_to_all(&mut self.camera, &self.boards, self.last_canvas_rect);
                            }
                            let theme_lbl = if self.dark_theme { "深色" } else { "浅色" };
                            if toolbar_btn(ui, &p, theme_lbl, true).clicked() {
                                self.dark_theme = !self.dark_theme;
                                self.settings.dark_theme = self.dark_theme;
                                self.settings.save();
                                apply_theme(ctx, self.dark_theme);
                            }
                            if let Some((_, [wx, wy])) = self.hover_world_coord {
                                subtle_vsep(ui, &p);
                                ui.label(
                                    egui::RichText::new(format!("{:.1}, {:.1}", wx, wy))
                                        .size(11.5)
                                        .monospace()
                                        .color(p.text_secondary),
                                );
                            }
                            subtle_vsep(ui, &p);
                            if toolbar_btn(ui, &p, "退出极简", true)
                                .on_hover_text("快捷键 Tab / F11")
                                .clicked()
                            {
                                self.zen_mode = false;
                            }
                        });
                    });
            });
    }

    fn process_pending_clipboard(&mut self, frame: &eframe::Frame) {
        let mut target_screen: Option<(usize, Rect)> = None;

        if let Some(sel_rect) = self.pending_snip_rect.take() {
            // 找到与框选区域相交面积最大的画板
            let mut best: Option<(usize, f32, Rect)> = None;
            for (idx, b) in self.boards.iter().enumerate() {
                let br = b.screen_rect(&self.camera, self.last_canvas_rect);
                let inter = br.intersect(sel_rect);
                if inter.width() > 2.0 && inter.height() > 2.0 {
                    let area = inter.width() * inter.height();
                    if best.is_none_or(|(_, ba, _)| area > ba) {
                        best = Some((idx, area, inter));
                    }
                }
            }
            if let Some((bi, _, inter)) = best {
                target_screen = Some((bi, inter));
            } else {
                self.status_toast = Some("选区未覆盖任何画板，已取消截图".to_string());
                return;
            }
        } else if self.pending_copy_active_view {
            self.pending_copy_active_view = false;
            if let Some(bi) = self.active_board_index() {
                let b = &self.boards[bi];
                let br = b.screen_rect(&self.camera, self.last_canvas_rect);
                let vis = br.intersect(self.last_canvas_rect);
                if vis.width() > 4.0 && vis.height() > 4.0 {
                    target_screen = Some((bi, vis));
                }
            }
        }

        let Some((bi, sub_rect)) = target_screen else {
            return;
        };

        let board = &self.boards[bi];
        // 1. 图片 / PDF 光栅画板：直接从原分辨率 RGBA 精准裁切，零失真写入剪贴板
        if !board.is_cad() {
            if let Some((w, h, rgba)) =
                board.crop_raster_region_rgba(sub_rect, &self.camera, self.last_canvas_rect)
            {
                let clip_img = arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: Cow::Owned(rgba),
                };
                match arboard::Clipboard::new().and_then(|mut cb| cb.set_image(clip_img)) {
                    Ok(()) => {
                        self.status_toast = Some(format!(
                            "已复制高清区域截图到剪贴板 ({}x{})，可直接 Ctrl+V 粘贴",
                            w, h
                        ));
                    }
                    Err(e) => {
                        self.status_toast = Some(format!("写入系统剪贴板失败: {}", e));
                    }
                }
            } else {
                self.status_toast = Some("当前页面仍在渲染中，请稍后再试".to_string());
            }
            return;
        }

        // 2. CAD 矢量画板：走 wgpu 高清离屏矢量渲染
        let Some(cad) = board.as_cad() else {
            return;
        };
        let tl = board.screen_to_local(sub_rect.min, &self.camera, self.last_canvas_rect);
        let br = board.screen_to_local(sub_rect.max, &self.camera, self.last_canvas_rect);
        let region_local = [
            tl[0].min(br[0]),
            tl[1].min(br[1]),
            tl[0].max(br[0]),
            tl[1].max(br[1]),
        ];

        let Some(rs) = frame.wgpu_render_state() else {
            self.status_toast = Some("GPU 渲染上下文不可用，无法截图".to_string());
            return;
        };

        let style = if self.monochrome_preview {
            ExportStyle::WhiteMonochrome
        } else if self.dark_theme {
            ExportStyle::DarkColor
        } else {
            ExportStyle::WhiteColor
        };
        let opts = PngExportOptions {
            max_dimension_px: 2400,
            style,
            region_local: Some(region_local),
            margin_ratio: 0.0,
        };
        match render_space_to_rgba(
            &rs.device,
            &rs.queue,
            &cad.asset,
            cad.active_space,
            &cad.layer_visible,
            &opts,
            self.cjk_font.clone(),
        ) {
            Ok(img) => {
                let w = img.width;
                let h = img.height;
                let clip_img = arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: Cow::Owned(img.rgba),
                };
                match arboard::Clipboard::new().and_then(|mut cb| cb.set_image(clip_img)) {
                    Ok(()) => {
                        self.status_toast = Some(format!(
                            "已复制高清区域截图到剪贴板 ({}x{})，可直接 Ctrl+V 粘贴",
                            w, h
                        ));
                    }
                    Err(e) => {
                        self.status_toast = Some(format!("写入系统剪贴板失败: {}", e));
                    }
                }
            }
            Err(e) => {
                self.status_toast = Some(format!("离屏渲染截图失败: {}", e));
            }
        }
    }

    fn draw_canvas(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = ThemePalette::for_mode(self.dark_theme);
        let canvas_bg = p.canvas_bg;
        let board_bg = p.board_bg;

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(canvas_bg))
            .show(ui, |ui| {
                let rect = ui.available_rect_before_wrap();
                self.last_canvas_rect = rect;

                if self.needs_initial_fit && !self.boards.is_empty() && rect.width() > 50.0 {
                    if self.boards.len() == 1 {
                        fit_camera_to_board(&mut self.camera, &self.boards[0], rect);
                    } else {
                        fit_camera_to_all(&mut self.camera, &self.boards, rect);
                    }
                    self.needs_initial_fit = false;
                }

                let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                let pointer_over_canvas = response.hovered();
                let pointer_pos = ui.input(|i| i.pointer.hover_pos());
                let space_down = ui.input(|i| i.key_down(egui::Key::Space));
                let shift_down = ui.input(|i| i.modifiers.shift);
                let alt_down = ui.input(|i| i.modifiers.alt);
                let ortho_active = self.ortho_enabled || shift_down;

                // 1. 滚轮以光标为中心丝滑缩放
                if pointer_over_canvas {
                    let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll_y.abs() > 0.01 {
                        let factor = (1.0 + scroll_y as f64 * 0.0022).clamp(0.75, 1.35);
                        let anchor = pointer_pos.unwrap_or(rect.center());
                        self.camera.zoom_at(anchor, rect, factor);
                    }
                }

                // 2. 中键 / 右键 / 空格+左键 平移无限画布
                let panning = response.dragged_by(egui::PointerButton::Middle)
                    || (response.dragged_by(egui::PointerButton::Secondary) && self.tool != ToolMode::MeasureArea)
                    || (space_down && response.dragged_by(egui::PointerButton::Primary));
                if panning {
                    let delta = ui.input(|i| i.pointer.delta());
                    self.camera.center[0] -= delta.x as f64 / self.camera.zoom;
                    self.camera.center[1] += delta.y as f64 / self.camera.zoom;
                }

                // 3. 框选高清截图模式 / 画板标题栏拖拽与按钮点击 / 左键自由框选多张图纸
                let mut close_req: Option<u64> = None;
                let mut focus_req: Option<usize> = None;
                let mut copy_name_req: Option<String> = None;
                let mut title_consumed_click = false;
                let mut marquee_just_finished = false;
                let cmd_down = ui.input(|i| i.modifiers.command);

                if self.tool == ToolMode::SnipClipboard && !space_down {
                    if pointer_over_canvas {
                        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                    if let Some(pos) = pointer_pos {
                        if pointer_over_canvas
                            && ui.input(|i| i.pointer.primary_pressed())
                            && rect.contains(pos)
                        {
                            self.snip_drag_start = Some(pos);
                        }
                        if !ui.input(|i| i.pointer.primary_down()) {
                            if let Some(start) = self.snip_drag_start.take() {
                                let sel = Rect::from_two_pos(start, pos).intersect(rect);
                                if sel.width() >= 8.0 && sel.height() >= 8.0 {
                                    self.pending_snip_rect = Some(sel);
                                    self.tool = ToolMode::Select;
                                }
                            }
                        }
                    }
                } else if let Some(pos) = pointer_pos {
                    // 开始拖拽画板标题栏或点击标题栏右侧快捷按钮（复制名称 / 聚焦 / 关闭）
                    if pointer_over_canvas
                        && ui.input(|i| i.pointer.primary_pressed())
                        && !space_down
                    {
                        for (idx, b) in self.boards.iter().enumerate().rev() {
                            let tr = b.title_bar_rect(&self.camera, rect);
                            if tr.contains(pos) {
                                let close_r = Rect::from_min_max(
                                    Pos2::new(tr.max.x - 24.0, tr.min.y),
                                    tr.max,
                                );
                                let focus_r = Rect::from_min_max(
                                    Pos2::new(tr.max.x - 48.0, tr.min.y),
                                    Pos2::new(tr.max.x - 24.0, tr.max.y),
                                );
                                let copy_r = Rect::from_min_max(
                                    Pos2::new(tr.max.x - 72.0, tr.min.y),
                                    Pos2::new(tr.max.x - 48.0, tr.max.y),
                                );
                                self.active_board_id = Some(b.id);
                                title_consumed_click = true;
                                if tr.width() >= 96.0 && close_r.contains(pos) {
                                    close_req = Some(b.id);
                                } else if tr.width() >= 96.0 && focus_r.contains(pos) {
                                    focus_req = Some(idx);
                                } else if tr.width() >= 120.0 && copy_r.contains(pos) {
                                    copy_name_req = Some(b.display_name().to_string());
                                } else if cmd_down || shift_down {
                                    if let Some(p_idx) =
                                        self.selected_boards.iter().position(|&id| id == b.id)
                                    {
                                        self.selected_boards.remove(p_idx);
                                    } else {
                                        self.selected_boards.push(b.id);
                                    }
                                } else {
                                    self.selected_boards.clear();
                                    let c = self.camera.screen_to_canvas(pos, rect);
                                    let offset = [b.canvas_center[0] - c[0], b.canvas_center[1] - c[1]];
                                    self.dragging_board = Some((b.id, offset));
                                }
                                break;
                            }
                        }

                        // 选择模式下，未点中画板标题栏时按住左键可自由拉出矩形框选多张图纸
                        if !title_consumed_click
                            && self.tool == ToolMode::Select
                            && rect.contains(pos)
                        {
                            self.marquee_drag_start = Some(pos);
                            self.marquee_base_selection = if shift_down || cmd_down {
                                self.selected_boards.clone()
                            } else {
                                Vec::new()
                            };
                        }
                    }

                    // 实时更新自由框选状态（拖动距离 >= 6px 视为有效框选，避免误伤短点击选图元）
                    if let Some(start) = self.marquee_drag_start {
                        let moved = (pos - start).length();
                        if ui.input(|i| i.pointer.primary_down()) {
                            if moved >= 6.0 {
                                let sel = Rect::from_two_pos(start, pos).intersect(rect);
                                let mut next_sel = self.marquee_base_selection.clone();
                                for b in &self.boards {
                                    let br = b.screen_rect(&self.camera, rect);
                                    let tr = b.title_bar_rect(&self.camera, rect);
                                    if br.intersects(sel) || tr.intersects(sel) {
                                        if !next_sel.contains(&b.id) {
                                            next_sel.push(b.id);
                                        }
                                    }
                                }
                                self.selected_boards = next_sel;
                                if let Some(&first_id) = self.selected_boards.first() {
                                    self.active_board_id = Some(first_id);
                                    for b in &mut self.boards {
                                        if let Some(cad) = b.as_cad_mut() {
                                            cad.selected_entity = None;
                                            cad.selected_layer = None;
                                        }
                                    }
                                }
                            }
                        } else {
                            self.marquee_drag_start = None;
                            self.marquee_base_selection.clear();
                            if moved >= 6.0 {
                                marquee_just_finished = true;
                            }
                        }
                    }

                    // 双击画板标题栏一键聚焦全屏
                    if response.double_clicked() {
                        for (idx, b) in self.boards.iter().enumerate().rev() {
                            let tr = b.title_bar_rect(&self.camera, rect);
                            let in_action_btns =
                                tr.width() >= 120.0 && pos.x >= tr.max.x - 72.0;
                            if tr.contains(pos) && !in_action_btns {
                                self.active_board_id = Some(b.id);
                                focus_req = Some(idx);
                                title_consumed_click = true;
                                break;
                            }
                        }
                    }

                    // 鼠标悬停画板顶栏快捷按钮时显示手型光标
                    if pointer_over_canvas
                        && self.dragging_board.is_none()
                        && self.marquee_drag_start.is_none()
                    {
                        for b in self.boards.iter().rev() {
                            let tr = b.title_bar_rect(&self.camera, rect);
                            if tr.contains(pos) {
                                let btn_min_x = if tr.width() >= 120.0 {
                                    tr.max.x - 72.0
                                } else if tr.width() >= 96.0 {
                                    tr.max.x - 48.0
                                } else {
                                    tr.max.x
                                };
                                if pos.x >= btn_min_x {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                break;
                            }
                        }
                    }
                } else if !ui.input(|i| i.pointer.primary_down()) {
                    self.marquee_drag_start = None;
                    self.marquee_base_selection.clear();
                }

                if let Some((drag_id, offset)) = self.dragging_board {
                    if ui.input(|i| i.pointer.primary_down()) {
                        if let Some(pos) = pointer_pos {
                            let c = self.camera.screen_to_canvas(pos, rect);
                            if let Some(b) = self.boards.iter_mut().find(|b| b.id == drag_id) {
                                b.canvas_center = [c[0] + offset[0], c[1] + offset[1]];
                            }
                        }
                    } else {
                        self.dragging_board = None;
                    }
                }

                if let Some(name) = copy_name_req {
                    self.copy_text_to_clipboard(name.clone(), format!("已复制图纸名称: {}", name));
                }
                if let Some(idx) = focus_req {
                    if let Some(b) = self.boards.get(idx) {
                        fit_camera_to_board(&mut self.camera, b, rect);
                    }
                }
                if let Some(id) = close_req {
                    self.close_board(id);
                }

                // 4. 光标悬停：计算真实 CAD 世界坐标与实时 OSNAP 对象捕捉
                self.hover_world_coord = None;
                self.hover_snap = None;
                let mut hovered_board_idx: Option<usize> = None;

                if let Some(pos) = pointer_pos {
                    if pointer_over_canvas && rect.contains(pos) {
                        for (idx, b) in self.boards.iter().enumerate().rev() {
                            if b.screen_rect(&self.camera, rect).contains(pos) {
                                hovered_board_idx = Some(idx);
                                if let Some(cad) = b.as_cad() {
                                    let local = b.screen_to_local(pos, &self.camera, rect);
                                    let sp = cad.current_space();
                                    let world = sp.local_to_world(local);
                                    self.hover_world_coord = Some((cad.asset.name.clone(), world));

                                    if self.osnap_enabled
                                        && matches!(
                                            self.tool,
                                            ToolMode::MeasureDistance | ToolMode::MeasureArea
                                        )
                                    {
                                        let tol = b.local_units_per_logical_px(&self.camera) * 12.0;
                                        if let Some(snap) =
                                            find_snap_point(sp, &cad.layer_visible, local, tol)
                                        {
                                            self.hover_snap = Some((b.id, snap.pos_local, snap.kind));
                                        }
                                    }
                                }
                                break;
                            }
                        }
                    }
                }

                // 5. 画板内左键点击处理（选择看图层 / 测距 / 测面积）
                if response.clicked_by(egui::PointerButton::Primary)
                    && !space_down
                    && !title_consumed_click
                    && !marquee_just_finished
                {
                    if let (Some(pos), Some(bi)) = (pointer_pos, hovered_board_idx) {
                        let board_id = self.boards[bi].id;
                        self.active_board_id = Some(board_id);
                        let active_cad_space = self.boards[bi].as_cad().map(|c| c.active_space);

                        match self.tool {
                            ToolMode::Select => {
                                self.selected_boards.clear();
                                let hit = if let Some(cad) = self.boards[bi].as_cad() {
                                    let raw_local =
                                        self.boards[bi].screen_to_local(pos, &self.camera, rect);
                                    let tol =
                                        self.boards[bi].local_units_per_logical_px(&self.camera) * 7.0;
                                    hit_test_space(cad.current_space(), &cad.layer_visible, raw_local, tol)
                                } else {
                                    None
                                };
                                for (i, b) in self.boards.iter_mut().enumerate() {
                                    if let Some(cad) = b.as_cad_mut() {
                                        cad.selected_layer = None;
                                        if i == bi {
                                            cad.selected_entity = hit.map(|h| h.entity_idx);
                                        } else {
                                            cad.selected_entity = None;
                                        }
                                    }
                                }
                            }
                            ToolMode::MeasureDistance => {
                                if let Some(active_space) = active_cad_space {
                                    let raw_local =
                                        self.boards[bi].screen_to_local(pos, &self.camera, rect);
                                    let snapped_local = self
                                        .hover_snap
                                        .and_then(|(sid, p, _)| if sid == board_id { Some(p) } else { None })
                                        .unwrap_or(raw_local);
                                    match self.measure_dist {
                                        Some(ref mut md)
                                            if md.board_id == board_id
                                                && md.space_idx == active_space
                                                && md.p1.is_none() =>
                                        {
                                            let final_p1 = if ortho_active {
                                                apply_ortho_constraint(md.p0, snapped_local).0
                                            } else {
                                                snapped_local
                                            };
                                            md.p1 = Some(final_p1);
                                        }
                                        _ => {
                                            self.measure_dist = Some(MeasureDistanceState {
                                                board_id,
                                                space_idx: active_space,
                                                p0: snapped_local,
                                                p1: None,
                                            });
                                        }
                                    }
                                } else {
                                    self.status_toast =
                                        Some("精准矢量测量仅支持 DWG / DXF 图纸".to_string());
                                }
                            }
                            ToolMode::MeasureArea => {
                                if let Some(active_space) = active_cad_space {
                                    let raw_local =
                                        self.boards[bi].screen_to_local(pos, &self.camera, rect);
                                    let snapped_local = self
                                        .hover_snap
                                        .and_then(|(sid, p, _)| if sid == board_id { Some(p) } else { None })
                                        .unwrap_or(raw_local);
                                    // 未开始描点时按住 Shift，或随时按住 Alt，点击闭合图元可直接读取精确面积；
                                    // 正在描点过程中按住 Shift（或开启 F8 正交）则自动锁定当前边为水平或垂直。
                                    let drawing_open_poly = self.measure_area.as_ref().is_some_and(|ma| {
                                        ma.board_id == board_id
                                            && ma.space_idx == active_space
                                            && !ma.closed
                                            && !ma.points.is_empty()
                                    });
                                    let pick_closed_entity = alt_down || (shift_down && !drawing_open_poly);
                                    if pick_closed_entity {
                                        let tol =
                                            self.boards[bi].local_units_per_logical_px(&self.camera) * 7.0;
                                        let hit_info = self.boards[bi].as_cad().and_then(|cad| {
                                            let hit = hit_test_space(
                                                cad.current_space(),
                                                &cad.layer_visible,
                                                raw_local,
                                                tol,
                                            )?;
                                            let ent = &cad.current_space().entities[hit.entity_idx as usize];
                                            let area = ent.area?;
                                            Some((
                                                hit.entity_idx,
                                                ent.kind.label_zh(),
                                                area,
                                                ent.length,
                                                cad.asset.units,
                                            ))
                                        });
                                        if let Some((eid, kind_lbl, area, length, units)) = hit_info {
                                            let a_str = self.format_area(area, units);
                                            let l_str = length
                                                .map(|l| format!(" | 周长: {}", self.format_length(l, units)))
                                                .unwrap_or_default();
                                            self.entity_area_toast = Some(format!(
                                                "闭合图元面积 ({}): {}{}",
                                                kind_lbl, a_str, l_str
                                            ));
                                            if let Some(cad) = self.boards[bi].as_cad_mut() {
                                                cad.selected_entity = Some(eid);
                                                cad.selected_layer = None;
                                            }
                                        }
                                    } else {
                                        self.entity_area_toast = None;
                                        match self.measure_area {
                                            Some(ref mut ma)
                                                if ma.board_id == board_id
                                                    && ma.space_idx == active_space
                                                    && !ma.closed =>
                                            {
                                                let next_pt = if ortho_active {
                                                    if let Some(&prev) = ma.points.last() {
                                                        apply_ortho_constraint(prev, snapped_local).0
                                                    } else {
                                                        snapped_local
                                                    }
                                                } else {
                                                    snapped_local
                                                };
                                                ma.points.push(next_pt);
                                            }
                                            _ => {
                                                self.measure_area = Some(MeasureAreaState {
                                                    board_id,
                                                    space_idx: active_space,
                                                    points: vec![snapped_local],
                                                    closed: false,
                                                });
                                            }
                                        }
                                    }
                                } else {
                                    self.status_toast =
                                        Some("精准矢量测量仅支持 DWG / DXF 图纸".to_string());
                                }
                            }
                            ToolMode::SnipClipboard => {}
                        }
                    } else if self.tool == ToolMode::Select {
                        // 点击画布空白背景时清除当前图元、图层与多选图纸（悬浮卡片自动淡出，画布零抖动）
                        self.selected_boards.clear();
                        for b in &mut self.boards {
                            if let Some(cad) = b.as_cad_mut() {
                                cad.selected_entity = None;
                                cad.selected_layer = None;
                            }
                        }
                    }
                }

                // 测面积模式下右键闭合多边形
                if self.tool == ToolMode::MeasureArea
                    && response.clicked_by(egui::PointerButton::Secondary)
                {
                    if let Some(ref mut ma) = self.measure_area {
                        if ma.points.len() >= 3 {
                            ma.closed = true;
                        }
                    }
                }

                // 6. 绘制无限画布精密点阵 + 纸张弥散阴影画板卡片（在 GPU 矢量图元之下）
                let painter = ui.painter_at(rect);
                paint_canvas_dot_grid(&painter, rect, &self.camera, &p);

                let has_multi_sel = !self.selected_boards.is_empty();
                for b in &mut self.boards {
                    let br = b.screen_rect(&self.camera, rect);
                    if !br.intersects(rect) {
                        continue;
                    }
                    let is_multi_sel = self.selected_boards.contains(&b.id);
                    let is_active = !has_multi_sel && Some(b.id) == self.active_board_id;
                    // 柔和多层弥散软阴影（营造工程图纸悬浮于画布工作台的层次感）
                    let shadow_outer = br.translate(Vec2::new(0.0, 3.0)).expand(5.0);
                    let shadow_inner = br.translate(Vec2::new(0.0, 1.5)).expand(2.0);
                    painter.rect_filled(shadow_outer, CornerRadius::same(7), p.board_shadow_outer);
                    painter.rect_filled(shadow_inner, CornerRadius::same(5), p.board_shadow_inner);

                    if is_multi_sel {
                        painter.rect_filled(
                            br.expand(4.0),
                            CornerRadius::same(7),
                            Color32::from_rgba_unmultiplied(59, 130, 246, if p.dark { 46 } else { 32 }),
                        );
                    }
                    let card_fill = if b.as_raster().is_some_and(|r| r.asset.kind == RasterKind::Pdf) {
                        Color32::WHITE
                    } else {
                        board_bg
                    };
                    painter.rect_filled(br, CornerRadius::same(4), card_fill);

                    // 图片与系统原生 PDF 直接走 GPU 纹理高清绘制
                    if !b.is_cad() {
                        if let Some(tex_id) = b.ensure_active_raster_texture(&ctx) {
                            painter.image(
                                tex_id,
                                br.shrink(1.0),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else if let Some(r) = b.as_raster() {
                            if br.width() >= 140.0 && br.height() >= 70.0 {
                                painter.text(
                                    br.center(),
                                    egui::Align2::CENTER_CENTER,
                                    format!("正在渲染第 {} 页...", r.active_page + 1),
                                    FontId::proportional(13.0),
                                    Color32::from_rgb(100, 116, 139),
                                );
                            }
                        }
                    }

                    let border_col = if is_multi_sel || is_active {
                        p.accent
                    } else {
                        p.border_strong
                    };
                    let border_w = if is_multi_sel {
                        2.0
                    } else if is_active {
                        1.5
                    } else {
                        1.0
                    };
                    painter.rect_stroke(
                        br,
                        CornerRadius::same(4),
                        Stroke::new(border_w, border_col),
                        StrokeKind::Outside,
                    );
                }

                // 7. 提交 wgpu 2D 矢量渲染回调（抗锯齿线段 + 填充 + 旋转中文字形 + Layout 视口）
                let ppp = ctx.pixels_per_point();
                let screen_rect = ctx.content_rect();
                let target_size_px = [
                    (screen_rect.width() * ppp).round().max(1.0) as u32,
                    (screen_rect.height() * ppp).round().max(1.0) as u32,
                ];
                let mut draw_reqs = Vec::with_capacity(self.boards.len());
                for b in &self.boards {
                    if let Some(req) = b.build_draw_request(
                        &self.camera,
                        rect,
                        ppp,
                        target_size_px,
                        self.dark_theme,
                        self.monochrome_preview,
                    ) {
                        draw_reqs.push(req);
                    }
                }

                let pending_uploads = std::mem::take(&mut self.pending_gpu_uploads);
                let pending_removals = std::mem::take(&mut self.pending_gpu_removals);
                if !draw_reqs.is_empty() || !pending_uploads.is_empty() || !pending_removals.is_empty()
                {
                    let cb = CadPaintCallback {
                        requests: draw_reqs,
                        pending_uploads,
                        pending_removals,
                    };
                    painter.add(egui_wgpu::Callback::new_paint_callback(rect, cb));
                }

                // 8. 叠加层：画板标题栏、搜索高亮框、测量标尺、OSNAP 捕捉符、正交参考线
                let canvas_pointer = if pointer_over_canvas { pointer_pos } else { None };
                self.paint_canvas_overlays(&painter, rect, canvas_pointer, ortho_active);

                // 9. 空画布极简引导卡片
                if self.boards.is_empty() && self.loading_count == 0 {
                    let center = rect.center();
                    let card = Rect::from_center_size(center, Vec2::new(460.0, 128.0));
                    painter.rect_filled(card.translate(Vec2::new(0.0, 3.0)).expand(4.0), CornerRadius::same(14), p.board_shadow_outer);
                    painter.rect_filled(card, CornerRadius::same(12), p.surface_elevated);
                    painter.rect_stroke(card, CornerRadius::same(12), Stroke::new(1.0, p.border), StrokeKind::Inside);

                    painter.text(
                        center - Vec2::new(0.0, 20.0),
                        egui::Align2::CENTER_CENTER,
                        "拖放 DWG / DXF / PDF / 图片或 .zencad 工作台到此处",
                        FontId::proportional(17.5),
                        p.text_primary,
                    );
                    painter.text(
                        center + Vec2::new(0.0, 14.0),
                        egui::Align2::CENTER_CENTER,
                        "无限画布多图混排 · 原生 SHX 与 PDF · 叠图比对 · Ctrl+Shift+C 框选截图 · Tab 极简模式",
                        FontId::proportional(12.0),
                        p.text_muted,
                    );
                }

                // 10. 拖放文件悬停高亮提示
                let hovering_files = ui.input(|i| !i.raw.hovered_files.is_empty());
                if hovering_files {
                    painter.rect_filled(
                        rect,
                        CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(35, 130, 246, 38),
                    );
                    painter.rect_stroke(
                        rect.shrink(6.0),
                        CornerRadius::same(8),
                        Stroke::new(2.5, Color32::from_rgb(65, 165, 255)),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "松开鼠标，将图纸添加到无限画布",
                        FontId::proportional(22.0),
                        Color32::WHITE,
                    );
                }
            });
    }

    fn paint_canvas_overlays(
        &self,
        painter: &egui::Painter,
        viewport: Rect,
        pointer_pos: Option<Pos2>,
        ortho_active: bool,
    ) {
        let p = ThemePalette::for_mode(self.dark_theme);

        // A. Figma 风格悬浮画板顶标签（清爽通透，支持拖拽移动 / 双击聚焦 / 定位 / 关闭）
        let has_multi_sel = !self.selected_boards.is_empty();
        for b in &self.boards {
            let br = b.screen_rect(&self.camera, viewport);
            if !br.intersects(viewport) || br.width() < 70.0 {
                continue;
            }
            let tr = b.title_bar_rect(&self.camera, viewport);
            let is_active = if has_multi_sel {
                self.selected_boards.contains(&b.id)
            } else {
                Some(b.id) == self.active_board_id
            };

            let title_col = if is_active {
                p.accent_text
            } else {
                p.text_secondary
            };

            let cy = tr.center().y - 1.0;
            let mut cursor_x = tr.min.x + 2.0;

            // 激活态圆点指示器
            if is_active {
                painter.circle_filled(Pos2::new(cursor_x + 4.0, cy), 3.2, p.accent);
                cursor_x += 13.0;
            }

            // 空间 / 格式小胶囊尺寸预计算（紧跟文件名后，留出右侧按钮空间）
            let badge_text = b.title_badge();
            let badge_galley = painter.layout_no_wrap(
                badge_text,
                FontId::proportional(10.5),
                if is_active { p.accent_text } else { p.text_muted },
            );
            let badge_w = badge_galley.size().x + 12.0;
            let right_reserve = if tr.width() >= 120.0 {
                78.0
            } else if tr.width() >= 96.0 {
                54.0
            } else {
                6.0
            };
            let name_max_x = (tr.max.x - right_reserve - badge_w - 8.0).max(cursor_x + 20.0);

            let name_galley = painter.layout_no_wrap(
                b.display_name().to_string(),
                FontId::proportional(12.5),
                title_col,
            );
            let drawn_name_w = name_galley.size().x.min((name_max_x - cursor_x).max(0.0));
            let clipped = painter.with_clip_rect(Rect::from_min_max(
                Pos2::new(cursor_x, tr.min.y),
                Pos2::new(name_max_x, tr.max.y),
            ));
            clipped.galley(
                Pos2::new(cursor_x, cy - 0.5 * name_galley.size().y),
                name_galley,
                title_col,
            );

            // 柔和圆角空间标签胶囊（如 Model / Layout1）
            let badge_x = cursor_x + drawn_name_w + 7.0;
            if badge_x + badge_w <= tr.max.x - right_reserve {
                let badge_rect = Rect::from_min_size(
                    Pos2::new(badge_x, cy - 8.5),
                    Vec2::new(badge_w, 17.0),
                );
                painter.rect_filled(
                    badge_rect,
                    CornerRadius::same(4),
                    if is_active { p.accent_soft } else { p.surface_subtle },
                );
                if is_active {
                    painter.rect_stroke(
                        badge_rect,
                        CornerRadius::same(4),
                        Stroke::new(0.8, p.accent_border),
                        StrokeKind::Inside,
                    );
                }
                painter.galley(
                    Pos2::new(badge_rect.min.x + 6.0, cy - 0.5 * badge_galley.size().y),
                    badge_galley,
                    if is_active { p.accent_text } else { p.text_muted },
                );
            }

            // 右侧极简圆角按钮（复制图纸名称 / 定位 / 关闭），带实时 hover 反馈
            if tr.width() >= 96.0 {
                if tr.width() >= 120.0 {
                    let copy_r =
                        Rect::from_center_size(Pos2::new(tr.max.x - 59.0, cy), Vec2::splat(20.0));
                    let hover_copy = pointer_pos.is_some_and(|pt| copy_r.contains(pt));
                    let icon_bg = if hover_copy {
                        painter.rect_filled(copy_r, CornerRadius::same(4), p.surface_hover);
                        p.surface_hover
                    } else {
                        p.canvas_bg
                    };
                    let icon_col = if hover_copy {
                        p.accent_text
                    } else {
                        p.text_muted
                    };
                    paint_copy_icon(painter, copy_r.center(), icon_col, icon_bg);
                    if hover_copy {
                        paint_mini_tip(
                            painter,
                            Pos2::new(copy_r.center().x, copy_r.min.y - 12.0),
                            "复制图纸名称",
                        );
                    }
                }

                let focus_r = Rect::from_center_size(Pos2::new(tr.max.x - 35.0, cy), Vec2::splat(20.0));
                let close_r = Rect::from_center_size(Pos2::new(tr.max.x - 11.0, cy), Vec2::splat(20.0));
                let hover_focus = pointer_pos.is_some_and(|pt| focus_r.contains(pt));
                let hover_close = pointer_pos.is_some_and(|pt| close_r.contains(pt));

                if hover_focus {
                    painter.rect_filled(focus_r, CornerRadius::same(4), p.surface_hover);
                }
                painter.text(
                    focus_r.center(),
                    egui::Align2::CENTER_CENTER,
                    "⌖",
                    FontId::proportional(13.0),
                    if hover_focus { p.text_primary } else { p.text_muted },
                );

                if hover_close {
                    painter.rect_filled(
                        close_r,
                        CornerRadius::same(4),
                        Color32::from_rgba_unmultiplied(239, 68, 68, if p.dark { 58 } else { 36 }),
                    );
                }
                painter.text(
                    close_r.center(),
                    egui::Align2::CENTER_CENTER,
                    "×",
                    FontId::proportional(14.0),
                    if hover_close { p.danger } else { p.text_muted },
                );
            }

            // 空布局 / 空空间居中极淡轻提示（仅 CAD 画板，避免白纸引发误解）
            if let Some(cad) = b.as_cad() {
                let cur_sp = cad.current_space();
                let sp_empty = cur_sp.segments.is_empty()
                    && cur_sp.fill_vertices.is_empty()
                    && cur_sp.texts.is_empty()
                    && cur_sp.viewports.is_empty();
                if sp_empty && br.width() >= 180.0 && br.height() >= 90.0 {
                    let model_has_content = cad.asset.spaces.first().is_some_and(|m| {
                        m.is_model
                            && (!m.segments.is_empty()
                                || !m.fill_vertices.is_empty()
                                || !m.texts.is_empty())
                    });
                    let title = if cur_sp.is_model {
                        "当前模型空间暂无图元".to_string()
                    } else {
                        format!("{} 为空布局", cur_sp.name)
                    };
                    let subtitle = if !cur_sp.is_model && model_has_content {
                        "图纸内容位于 Model 空间，可在左侧切回查看"
                    } else {
                        "该空间未包含线段、文字或视口"
                    };
                    let board_clip = painter.with_clip_rect(br.intersect(viewport));
                    let center = br.center();
                    board_clip.text(
                        center - Vec2::new(0.0, 11.0),
                        egui::Align2::CENTER_CENTER,
                        title,
                        FontId::proportional(14.5),
                        p.text_muted,
                    );
                    board_clip.text(
                        center + Vec2::new(0.0, 12.0),
                        egui::Align2::CENTER_CENTER,
                        subtitle,
                        FontId::proportional(12.0),
                        p.text_muted.gamma_multiply(0.85),
                    );
                }
            }
        }

        // B. 文字搜索定位高亮框
        if let Some(hl) = self.search_highlight {
            if let Some(b) = self.boards.iter().find(|b| {
                b.id == hl.board_id && b.as_cad().is_some_and(|c| c.active_space == hl.space_idx)
            }) {
                let p0 = b.local_to_screen(hl.min, &self.camera, viewport);
                let p1 = b.local_to_screen(hl.max, &self.camera, viewport);
                let r = Rect::from_two_pos(p0, p1).expand(5.0);
                painter.rect_filled(
                    r,
                    CornerRadius::same(3),
                    Color32::from_rgba_unmultiplied(255, 200, 30, 50),
                );
                painter.rect_stroke(
                    r,
                    CornerRadius::same(3),
                    Stroke::new(2.0, Color32::from_rgb(255, 205, 45)),
                    StrokeKind::Outside,
                );
            }
        }

        // C. 实时 OSNAP 捕捉标识
        if let Some((bid, snap_local, kind)) = self.hover_snap {
            if let Some(b) = self.boards.iter().find(|b| b.id == bid) {
                let sp = b.local_to_screen(snap_local, &self.camera, viewport);
                let col = Color32::from_rgb(60, 235, 130);
                let stroke = Stroke::new(1.8, col);
                match kind {
                    SnapKind::Endpoint => {
                        painter.rect_stroke(
                            Rect::from_center_size(sp, Vec2::splat(10.0)),
                            CornerRadius::ZERO,
                            stroke,
                            StrokeKind::Middle,
                        );
                    }
                    SnapKind::Center => {
                        painter.circle_stroke(sp, 6.0, stroke);
                    }
                    SnapKind::Midpoint => {
                        let pts = vec![
                            sp + Vec2::new(0.0, -6.5),
                            sp + Vec2::new(6.0, 5.0),
                            sp + Vec2::new(-6.0, 5.0),
                        ];
                        painter.add(egui::Shape::closed_line(pts, stroke));
                    }
                    SnapKind::Quadrant => {
                        let pts = vec![
                            sp + Vec2::new(0.0, -6.0),
                            sp + Vec2::new(6.0, 0.0),
                            sp + Vec2::new(0.0, 6.0),
                            sp + Vec2::new(-6.0, 0.0),
                        ];
                        painter.add(egui::Shape::closed_line(pts, stroke));
                    }
                }
            }
        }

        // D. 测距覆盖层（支持 Shift 临时正交 / F8 常驻正交水平与垂直锁定，带正交垂足引导线）
        if let Some(ref md) = self.measure_dist {
            if let Some(b) = self.boards.iter().find(|b| {
                b.id == md.board_id && b.as_cad().is_some_and(|c| c.active_space == md.space_idx)
            }) {
                if let Some(cad) = b.as_cad() {
                    let p0_s = b.local_to_screen(md.p0, &self.camera, viewport);
                    let raw_target = md.p1.or_else(|| {
                        self.hover_snap
                            .and_then(|(sid, p, _)| if sid == b.id { Some(p) } else { None })
                            .or_else(|| pointer_pos.map(|pp| b.screen_to_local(pp, &self.camera, viewport)))
                    });
                    if let Some(raw_l) = raw_target {
                        let (p1_l, ortho_tag) = if md.p1.is_none() && ortho_active {
                            let (proj, axis) = apply_ortho_constraint(md.p0, raw_l);
                            let tag = match axis {
                                OrthoAxis::Horizontal => " [正交 H]",
                                OrthoAxis::Vertical => " [正交 V]",
                            };
                            (proj, tag)
                        } else {
                            (raw_l, "")
                        };
                        let p1_s = b.local_to_screen(p1_l, &self.camera, viewport);
                        let col = Color32::from_rgb(255, 195, 45);

                        // 若处于正交模式且原始光标/捕捉点与垂足不同，绘制柔和的垂足投影辅助线
                        if !ortho_tag.is_empty() {
                            let raw_s = b.local_to_screen(raw_l, &self.camera, viewport);
                            if (raw_s - p1_s).length() > 3.0 {
                                let guide_col = Color32::from_rgba_unmultiplied(125, 211, 252, 160);
                                painter.line_segment([p1_s, raw_s], Stroke::new(1.0, guide_col));
                                painter.circle_stroke(raw_s, 3.0, Stroke::new(1.0, guide_col));
                            }
                        }

                        painter.line_segment([p0_s, p1_s], Stroke::new(2.0, col));
                        painter.circle_filled(p0_s, 3.5, col);
                        painter.circle_filled(p1_s, 3.5, col);

                        let m = measure_distance(cad.current_space(), md.p0, p1_l);
                        let hint = if md.p1.is_none() && ortho_tag.is_empty() {
                            " · 按住 Shift 锁定水平/垂直"
                        } else {
                            ""
                        };
                        let label = format!(
                            "距离: {}   (ΔX: {}, ΔY: {}, {:.1}°){}{}",
                            self.format_length(m.distance, cad.asset.units),
                            self.format_length(m.dx.abs(), cad.asset.units),
                            self.format_length(m.dy.abs(), cad.asset.units),
                            m.angle_deg,
                            ortho_tag,
                            hint
                        );
                        let mid = Pos2::new(0.5 * (p0_s.x + p1_s.x), 0.5 * (p0_s.y + p1_s.y) - 18.0);
                        paint_badge(painter, mid, &label);
                    }
                }
            }
        }

        // E. 测面积覆盖层（支持描边时 Shift/F8 正交水平与垂直锁定）
        if let Some(ref ma) = self.measure_area {
            if let Some(b) = self.boards.iter().find(|b| {
                b.id == ma.board_id && b.as_cad().is_some_and(|c| c.active_space == ma.space_idx)
            }) {
                if let Some(cad) = b.as_cad() {
                    let mut pts_local = ma.points.clone();
                    let mut ortho_tag = "";
                    if !ma.closed {
                        if let Some(raw_cur) = self
                            .hover_snap
                            .and_then(|(sid, p, _)| if sid == b.id { Some(p) } else { None })
                            .or_else(|| pointer_pos.map(|pp| b.screen_to_local(pp, &self.camera, viewport)))
                        {
                            let p_cur = if ortho_active {
                                if let Some(&prev) = ma.points.last() {
                                    let (proj, axis) = apply_ortho_constraint(prev, raw_cur);
                                    ortho_tag = match axis {
                                        OrthoAxis::Horizontal => " [正交 H]",
                                        OrthoAxis::Vertical => " [正交 V]",
                                    };
                                    proj
                                } else {
                                    raw_cur
                                }
                            } else {
                                raw_cur
                            };
                            pts_local.push(p_cur);
                        }
                    }
                    let screen_pts: Vec<Pos2> = pts_local
                        .iter()
                        .map(|&p| b.local_to_screen(p, &self.camera, viewport))
                        .collect();

                    let col = Color32::from_rgb(70, 220, 160);
                    if screen_pts.len() >= 3 {
                        let pts_xy: Vec<[f32; 2]> = screen_pts.iter().map(|p| [p.x, p.y]).collect();
                        let tris = cad_core::triangulate_polygon_2d(&pts_xy);
                        if !tris.is_empty() {
                            let fill_col = Color32::from_rgba_unmultiplied(60, 210, 150, 42);
                            let mut mesh = egui::Mesh::default();
                            for &p in &screen_pts {
                                mesh.colored_vertex(p, fill_col);
                            }
                            for idx in tris {
                                mesh.indices.push(idx as u32);
                            }
                            painter.add(egui::Shape::mesh(mesh));
                        }
                        painter.add(egui::Shape::closed_line(
                            screen_pts.clone(),
                            Stroke::new(2.0, col),
                        ));
                    } else if screen_pts.len() == 2 {
                        painter.line_segment([screen_pts[0], screen_pts[1]], Stroke::new(2.0, col));
                    }
                    for &pt in &screen_pts {
                        painter.circle_filled(pt, 3.5, col);
                    }

                    if pts_local.len() >= 2 {
                        let am = measure_polygon_area(cad.current_space(), &pts_local);
                        let cx = screen_pts.iter().map(|p| p.x).sum::<f32>() / (screen_pts.len() as f32);
                        let cy = screen_pts.iter().map(|p| p.y).sum::<f32>() / (screen_pts.len() as f32);
                        let suffix = if ma.closed {
                            ""
                        } else if !ortho_tag.is_empty() {
                            ortho_tag
                        } else {
                            " (按住 Shift 正交 · 右键闭合)"
                        };
                        let label = format!(
                            "面积: {}   周长: {}{}",
                            self.format_area(am.area, cad.asset.units),
                            self.format_length(am.perimeter, cad.asset.units),
                            suffix
                        );
                        paint_badge(painter, Pos2::new(cx, cy - 16.0), &label);
                    }
                }
            }
        }

        // F. 框选区域高清截图遮罩与选框
        if self.tool == ToolMode::SnipClipboard {
            let dim = Color32::from_rgba_unmultiplied(8, 12, 20, 115);
            if let (Some(start), Some(cur)) = (self.snip_drag_start, pointer_pos) {
                let sel = Rect::from_two_pos(start, cur).intersect(viewport);
                // 四周半透明暗幕（高亮中间选区）
                painter.rect_filled(
                    Rect::from_min_max(viewport.min, Pos2::new(viewport.max.x, sel.min.y)),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(viewport.min.x, sel.max.y), viewport.max),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(viewport.min.x, sel.min.y), Pos2::new(sel.min.x, sel.max.y)),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(sel.max.x, sel.min.y), Pos2::new(viewport.max.x, sel.max.y)),
                    CornerRadius::ZERO,
                    dim,
                );
                painter.rect_stroke(
                    sel,
                    CornerRadius::ZERO,
                    Stroke::new(2.0, Color32::from_rgb(64, 175, 255)),
                    StrokeKind::Outside,
                );
                let tip = format!("选区 {:.0} × {:.0} pt（松手即复制高清图）", sel.width(), sel.height());
                paint_badge(painter, Pos2::new(sel.center().x, (sel.min.y - 16.0).max(viewport.min.y + 18.0)), &tip);
            } else {
                paint_badge(
                    painter,
                    Pos2::new(viewport.center().x, viewport.min.y + 24.0),
                    "框选高清截图模式：按住左键拖拽选区，松开即复制到剪贴板（Esc 取消）",
                );
            }
        }

        // G. 自由框选多张图纸的 Figma 风格半透明蓝色选框
        if self.tool == ToolMode::Select {
            if let (Some(start), Some(cur)) = (self.marquee_drag_start, pointer_pos) {
                if (cur - start).length() >= 6.0 {
                    let sel = Rect::from_two_pos(start, cur).intersect(viewport);
                    painter.rect_filled(
                        sel,
                        CornerRadius::same(2),
                        Color32::from_rgba_unmultiplied(59, 130, 246, if p.dark { 42 } else { 30 }),
                    );
                    painter.rect_stroke(
                        sel,
                        CornerRadius::same(2),
                        Stroke::new(1.5, p.accent),
                        StrokeKind::Inside,
                    );
                }
            }
        }
    }
}

impl eframe::App for CadViewerApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.titlebar_synced {
            if sync_native_titlebar_theme(self.dark_theme) {
                self.titlebar_synced = true;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
            }
        }
        self.poll_ipc_requests(&ctx);
        self.poll_bg_messages();
        self.poll_update_check();
        self.handle_shortcuts(&ctx);

        // 处理系统多文件/文件夹拖放
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.enqueue_paths(&ctx, dropped);
        }

        if !self.zen_mode {
            self.draw_top_toolbar(ui);
            self.draw_bottom_status(ui);
            self.draw_left_panel(ui);
        }
        self.draw_canvas(ui);
        self.draw_floating_inspector(&ctx);
        self.draw_multi_select_bar(&ctx);
        self.draw_zen_floating_bar(&ctx);
        self.draw_export_dialog(&ctx, frame);
        self.draw_diff_dialog(&ctx);
        self.draw_about_dialog(&ctx);
        self.draw_clear_all_dialog(&ctx);
        self.process_pending_clipboard(frame);
    }
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    apply_zencad_theme(ctx, dark);
    let _ = sync_native_titlebar_theme(dark);
}

fn paint_pill(
    ui: &mut egui::Ui,
    fill: Color32,
    border: Option<Color32>,
    fg: Color32,
    text: &str,
) {
    let mut frame = egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(7, 2));
    if let Some(b) = border {
        frame = frame.stroke(Stroke::new(1.0, b));
    }
    frame.show(ui, |ui| {
        ui.label(egui::RichText::new(text).size(11.0).strong().color(fg));
    });
}

fn paint_keycap(ui: &mut egui::Ui, p: &ThemePalette, text: &str) {
    egui::Frame::new()
        .fill(p.surface_elevated)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(11.0)
                    .monospace()
                    .color(p.text_primary),
            );
        });
}

/// 纯零依赖调用系统默认浏览器打开外链（Windows 原生 ShellExecuteW，无黑框闪烁）
fn open_external_url(url: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
        let target: Vec<u16> = OsStr::new(url).encode_wide().chain(Some(0)).collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// 纯矢量绘制极简双叠方框复制图标（零字体依赖，高 DPI 锐利）
fn paint_copy_icon(painter: &egui::Painter, center: Pos2, stroke_col: Color32, fill_bg: Color32) {
    let back = Rect::from_min_size(center + Vec2::new(-1.5, -5.0), Vec2::new(6.2, 7.2));
    let front = Rect::from_min_size(center + Vec2::new(-4.5, -2.0), Vec2::new(6.2, 7.2));
    let stroke = Stroke::new(1.15, stroke_col);
    painter.rect_stroke(back, CornerRadius::same(1), stroke, StrokeKind::Inside);
    painter.rect_filled(front, CornerRadius::same(1), fill_bg);
    painter.rect_stroke(front, CornerRadius::same(1), stroke, StrokeKind::Inside);
}

fn paint_mini_tip(painter: &egui::Painter, center: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(
        text.to_string(),
        FontId::proportional(11.0),
        Color32::from_rgb(248, 250, 255),
    );
    let bg_rect = Rect::from_center_size(center, galley.size() + Vec2::new(12.0, 6.0));
    painter.rect_filled(
        bg_rect,
        CornerRadius::same(5),
        Color32::from_rgba_unmultiplied(15, 23, 42, 230),
    );
    painter.galley(bg_rect.min + Vec2::new(6.0, 3.0), galley, Color32::WHITE);
}

/// 将选中的画板名称按画布自然阅读顺序排序：自上而下按行归簇，每行内自左向右
fn sort_board_names_reading_order(mut items: Vec<([f64; 2], f64, String)>) -> Vec<String> {
    if items.len() <= 1 {
        return items.into_iter().map(|(_, _, n)| n).collect();
    }
    let avg_h = items.iter().map(|(_, h, _)| *h).sum::<f64>() / (items.len() as f64);
    let row_tol = (avg_h * 0.45).max(30.0);

    // 画布坐标 Y 向上为正，先按 Y 降序排（上方的画板排前面）
    items.sort_by(|a, b| {
        b.0[1]
            .partial_cmp(&a.0[1])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0[0].partial_cmp(&b.0[0]).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut rows: Vec<(f64, Vec<([f64; 2], String)>)> = Vec::new();
    for (pos, _h, name) in items {
        if let Some((row_y, row_items)) = rows.last_mut() {
            if (*row_y - pos[1]).abs() <= row_tol {
                row_items.push((pos, name));
                continue;
            }
        }
        rows.push((pos[1], vec![(pos, name)]));
    }

    let mut out = Vec::new();
    for (_, mut row_items) in rows {
        row_items.sort_by(|a, b| {
            a.0[0]
                .partial_cmp(&b.0[0])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        for (_, name) in row_items {
            out.push(name);
        }
    }
    out
}

fn paint_badge(painter: &egui::Painter, center: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(
        text.to_string(),
        FontId::proportional(12.0),
        Color32::from_rgb(248, 250, 255),
    );
    let bg_rect = Rect::from_center_size(center, galley.size() + Vec2::new(16.0, 9.0));
    painter.rect_filled(
        bg_rect,
        CornerRadius::same(6),
        Color32::from_rgba_unmultiplied(15, 23, 42, 235),
    );
    painter.rect_stroke(
        bg_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, Color32::from_rgb(59, 130, 246)),
        StrokeKind::Inside,
    );
    painter.galley(bg_rect.min + Vec2::new(8.0, 4.5), galley, Color32::WHITE);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrthoAxis {
    Horizontal,
    Vertical,
}

/// 将目标点相对于起点约束到绝对水平或绝对垂直轴线（支持与 OSNAP 捕捉点组合求精准正交垂足）
fn apply_ortho_constraint(origin: [f32; 2], target: [f32; 2]) -> ([f32; 2], OrthoAxis) {
    let dx = (target[0] - origin[0]).abs();
    let dy = (target[1] - origin[1]).abs();
    if dx >= dy {
        ([target[0], origin[1]], OrthoAxis::Horizontal)
    } else {
        ([origin[0], target[1]], OrthoAxis::Vertical)
    }
}

/// 自然排序比较（支持文件名中的数字按数值大小比较，如 "2_a.dxf" < "10_a.dxf"，不区分英文字母大小写）
fn natural_str_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut a_num = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        a_num.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut b_num = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        b_num.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let a_trim = a_num.trim_start_matches('0');
                let b_trim = b_num.trim_start_matches('0');
                let ord = a_trim
                    .len()
                    .cmp(&b_trim.len())
                    .then_with(|| a_trim.cmp(b_trim))
                    .then_with(|| a_num.len().cmp(&b_num.len()));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(ac), Some(bc)) => {
                ai.next();
                bi.next();
                let ord = ac.to_ascii_lowercase().cmp(&bc.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn natural_path_cmp(a: &Path, b: &Path) -> std::cmp::Ordering {
    let an = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let bn = b.file_name().and_then(|s| s.to_str()).unwrap_or("");
    natural_str_cmp(an, bn).then_with(|| a.cmp(b))
}

fn collect_supported_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            let mut sub: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            sub.sort_by(|a, b| natural_path_cmp(a, b));
            for p in sub {
                collect_supported_files(&p, out);
            }
        }
    } else if is_supported_board_file(path) {
        out.push(path.to_path_buf());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ortho_constraint_horizontal_and_vertical() {
        // 水平方向位移更大：锁定 y = origin.y，保留精准捕捉 x
        let (pt_h, ax_h) = apply_ortho_constraint([10.0, 20.0], [85.5, 27.3]);
        assert_eq!(ax_h, OrthoAxis::Horizontal);
        assert_eq!(pt_h, [85.5, 20.0]);

        // 垂直方向位移更大：锁定 x = origin.x，保留精准捕捉 y
        let (pt_v, ax_v) = apply_ortho_constraint([10.0, 20.0], [14.2, -50.25]);
        assert_eq!(ax_v, OrthoAxis::Vertical);
        assert_eq!(pt_v, [10.0, -50.25]);
    }

    #[test]
    fn test_sort_board_names_reading_order() {
        // 模拟两行略微高低错落的画板（Y 向上为正）
        let items = vec![
            ([300.0, 0.0], 200.0, "row2_right.dxf".to_string()),
            ([20.0, 500.0], 200.0, "row1_left.dxf".to_string()),
            ([310.0, 480.0], 200.0, "row1_right.dxf".to_string()),
            ([10.0, 20.0], 200.0, "row2_left.dxf".to_string()),
        ];
        assert_eq!(
            sort_board_names_reading_order(items),
            vec![
                "row1_left.dxf",
                "row1_right.dxf",
                "row2_left.dxf",
                "row2_right.dxf"
            ]
        );
    }

    #[test]
    fn test_natural_str_cmp_ordering() {
        let mut names = vec![
            "10_TEJ.dxf",
            "2_TEB.dxf",
            "01_TEB.dxf",
            "14_TEJ.dxf",
            "09_TEJ.dxf",
        ];
        names.sort_by(|a, b| natural_str_cmp(a, b));
        assert_eq!(
            names,
            vec![
                "01_TEB.dxf",
                "2_TEB.dxf",
                "09_TEJ.dxf",
                "10_TEJ.dxf",
                "14_TEJ.dxf"
            ]
        );
    }
}
