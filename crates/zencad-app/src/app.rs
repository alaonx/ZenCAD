//! ZenCAD 一体式 2D + 3D 旗舰桌面端主应用。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use eframe::egui::{self, Color32, CornerRadius, Margin, Pos2, Rect, Sense, Stroke, Vec2};
use eframe::egui_wgpu;
use zencad_2d::{
    Doc2D, Entity2DKind, LineStyle, PdfExportOptions, export_dwg, export_dxf, export_pdf,
    import_cad_file,
};
use zencad_3d::{
    BoolKind, Doc3D, ExportFormat3D, Feature3DKind, MATERIAL_PRESETS, OcctKernelStatus,
    PairMeasurement, PickHit, SceneDocument, ScenePicker, SingleElementInfo, Transform3D,
    estimate_weight_grams, export_scene, inspect_single_hit, load_3d_file, measure_pair_hits,
    occt_kernel_status, project_scene_to_doc2d,
};
use zencad_render::{
    ClipAxis, ClipConfig, OrbitCamera, ProjectionMode, RenderStyle, ShadingMode, ViewPreset,
    ViewportRenderParams, ZenCad3dRenderer, load_system_cjk_font,
};

use crate::canvas2d::{Canvas2dState, Tool2D};
use crate::project::ZenCadProject;
use crate::theme::{
    ThemePalette, apply_zencad_theme, card_frame, floating_bar_frame, kv_row, mode_pill_btn,
    paint_brand_mark, primary_cta_btn, section_header, subtle_vsep, tiny_check, toolbar_btn,
    toolbar_toggle,
};
use crate::updater::{UpdateCheckResult, check_latest_release};
use crate::viewcube::draw_viewcube;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkMode {
    Mode2D,
    Mode3D,
}

#[derive(Debug, Clone, Copy)]
pub struct LaunchConfig {
    pub initial_mode: WorkMode,
    pub dark_theme: bool,
    pub english: bool,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        Self {
            initial_mode: WorkMode::Mode2D,
            dark_theme: false,
            english: false,
        }
    }
}

struct Viewport3dPaintCallback {
    renderer: Arc<Mutex<ZenCad3dRenderer>>,
    doc_version: u64,
    doc: Arc<SceneDocument>,
    camera: OrbitCamera,
    rect_px: [f32; 4],
    params: ViewportRenderParams,
}

impl egui_wgpu::CallbackTrait for Viewport3dPaintCallback {
    fn prepare(
        &self,
        device: &egui_wgpu::wgpu::Device,
        _queue: &egui_wgpu::wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut egui_wgpu::wgpu::CommandEncoder,
        _callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<egui_wgpu::wgpu::CommandBuffer> {
        let w = (self.rect_px[2].round() as u32).max(16);
        let h = (self.rect_px[3].round() as u32).max(16);
        if let Ok(mut renderer) = self.renderer.lock() {
            renderer.render_slot(
                device,
                egui_encoder,
                0,
                self.doc_version,
                &self.doc,
                &self.camera,
                w,
                h,
                &self.params,
            );
        }
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        render_pass: &mut egui_wgpu::wgpu::RenderPass<'static>,
        _callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let vp = info.viewport_in_pixels();
        let rect_px = [
            vp.left_px as f32,
            vp.top_px as f32,
            vp.width_px as f32,
            vp.height_px as f32,
        ];
        if let Ok(renderer) = self.renderer.lock() {
            renderer.blit_slot_to_pass(render_pass, 0, rect_px, info.screen_size_px);
        }
    }
}

pub struct ZenCadApp {
    renderer: Arc<Mutex<ZenCad3dRenderer>>,
    mode: WorkMode,
    dark_theme: bool,
    english: bool,
    project_path: Option<PathBuf>,
    project_name: String,

    // 2D 工作台状态
    doc_2d: Doc2D,
    canvas_2d: Canvas2dState,
    last_2d_rect: Rect,
    quick_rect_w: f64,
    quick_rect_h: f64,
    quick_circle_r: f64,
    extrude_depth: f64,
    extrude_bevel: f64,
    new_layer_name: String,

    // 3D 工作台状态
    doc_3d: Doc3D,
    scene_3d: Arc<SceneDocument>,
    scene_3d_version: u64,
    picker_3d: ScenePicker,
    camera_3d: OrbitCamera,
    selected_feature_id: Option<u64>,
    render_style: RenderStyle,
    shading_mode: ShadingMode,
    show_grid_3d: bool,
    clip_3d: ClipConfig,
    measure_mode_3d: bool,
    pick_a_3d: Option<PickHit>,
    single_info_3d: Option<SingleElementInfo>,
    pair_measure_3d: Option<PairMeasurement>,
    material_idx: usize,
    kernel_status: OcctKernelStatus,

    // 全局弹窗与提示
    show_about: bool,
    update_checking: bool,
    update_rx: Option<mpsc::Receiver<UpdateCheckResult>>,
    update_result: Option<UpdateCheckResult>,
    toast_msg: Option<(String, Instant)>,
    last_frame_time: Instant,
}

impl ZenCadApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_file: Option<PathBuf>,
        cfg: LaunchConfig,
    ) -> Self {
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .expect("ZenCAD 需要 wgpu 渲染后端");
        let renderer = ZenCad3dRenderer::new(&render_state.device, render_state.target_format);

        let proj = ZenCadProject::demo();
        let scene_3d = proj.doc_3d.rebuild_scene();
        let picker_3d = ScenePicker::build(&scene_3d);
        let mut camera_3d = OrbitCamera::default();
        camera_3d.fit_bounds(&scene_3d.bounds, false);
        let first_feat_id = proj.doc_3d.features.first().map(|f| f.id);

        let mut app = Self {
            renderer: Arc::new(Mutex::new(renderer)),
            mode: cfg.initial_mode,
            dark_theme: cfg.dark_theme,
            english: cfg.english,
            project_path: None,
            project_name: proj.name,
            doc_2d: proj.doc_2d,
            canvas_2d: Canvas2dState::default(),
            last_2d_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            quick_rect_w: 80.0,
            quick_rect_h: 50.0,
            quick_circle_r: 20.0,
            extrude_depth: 16.0,
            extrude_bevel: 0.0,
            new_layer_name: "辅助层".to_string(),
            doc_3d: proj.doc_3d,
            scene_3d: Arc::new(scene_3d),
            scene_3d_version: 1,
            picker_3d,
            camera_3d,
            selected_feature_id: first_feat_id,
            render_style: RenderStyle::ShadedWithEdges,
            shading_mode: ShadingMode::MetallicPbr,
            show_grid_3d: true,
            clip_3d: ClipConfig::default(),
            measure_mode_3d: false,
            pick_a_3d: None,
            single_info_3d: None,
            pair_measure_3d: None,
            material_idx: 0,
            kernel_status: occt_kernel_status(),
            show_about: false,
            update_checking: false,
            update_rx: None,
            update_result: None,
            toast_msg: None,
            last_frame_time: Instant::now(),
        };

        if let Some(path) = initial_file {
            app.open_any_file(&path);
        }
        app
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast_msg = Some((msg.into(), Instant::now()));
    }

    fn rebuild_3d_scene(&mut self, refit_camera: bool) {
        let scene = self.doc_3d.rebuild_scene();
        self.picker_3d = ScenePicker::build(&scene);
        if refit_camera && scene.bounds.is_valid() {
            self.camera_3d.fit_bounds(&scene.bounds, true);
        }
        self.scene_3d = Arc::new(scene);
        self.scene_3d_version = self.scene_3d_version.wrapping_add(1);
    }

    fn selected_node_for_feature(&self) -> Option<usize> {
        let fid = self.selected_feature_id?;
        self.scene_3d
            .nodes
            .iter()
            .find(|n| n.feature_id == Some(fid))
            .map(|n| n.id)
    }

    fn open_any_file(&mut self, path: &Path) {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "zencad" => match ZenCadProject::load_from_path(path) {
                Ok(proj) => {
                    self.project_name = proj.name;
                    self.project_path = Some(path.to_path_buf());
                    self.doc_2d = proj.doc_2d;
                    self.doc_3d = proj.doc_3d;
                    self.canvas_2d.selected.clear();
                    self.canvas_2d.needs_initial_fit = true;
                    self.selected_feature_id = self.doc_3d.features.first().map(|f| f.id);
                    self.rebuild_3d_scene(true);
                    self.set_toast(format!("已打开工程: {}", self.project_name));
                }
                Err(e) => self.set_toast(e),
            },
            "dwg" | "dxf" => match import_cad_file(path) {
                Ok(doc) => {
                    let count = doc.entities.len();
                    self.doc_2d = doc;
                    self.canvas_2d.selected.clear();
                    self.canvas_2d.needs_initial_fit = true;
                    self.mode = WorkMode::Mode2D;
                    self.set_toast(format!("已导入 2D CAD 图纸（共 {count} 个可编辑图元）"));
                }
                Err(e) => self.set_toast(format!("导入 2D 图纸失败: {e}")),
            },
            "step" | "stp" | "iges" | "igs" | "brep" | "stl" | "obj" | "ply" | "3mf" | "gltf"
            | "glb" => match load_3d_file(path) {
                Ok(scene) => {
                    let ids = self.doc_3d.import_scene_as_features(&scene);
                    self.selected_feature_id = ids.first().copied();
                    self.rebuild_3d_scene(true);
                    self.mode = WorkMode::Mode3D;
                    self.set_toast(format!("已导入 3D 模型（{} 个零件）", ids.len()));
                }
                Err(e) => self.set_toast(format!("导入 3D 模型失败: {e}")),
            },
            _ => self.set_toast(format!("不支持的文件格式: .{ext}")),
        }
    }

    fn action_2d_to_3d_extrude(&mut self) {
        let ids = self
            .doc_3d
            .extrude_from_doc2d(&self.doc_2d, self.extrude_depth, self.extrude_bevel);
        if ids.is_empty() {
            self.set_toast("当前 2D 图纸中未检测到闭合轮廓（矩形/闭合多段线/圆）");
            return;
        }
        self.selected_feature_id = ids.first().copied();
        self.rebuild_3d_scene(true);
        self.mode = WorkMode::Mode3D;
        self.set_toast(format!(
            "已从 2D 闭合轮廓拉伸生成 {} 个带孔 3D 实体 (深度 {:.1} mm)",
            ids.len(),
            self.extrude_depth
        ));
    }

    fn action_3d_to_2d_three_views(&mut self) {
        if self.scene_3d.is_empty() {
            self.set_toast("当前 3D 场景无可见实体可投影");
            return;
        }
        self.doc_2d = project_scene_to_doc2d(&self.scene_3d);
        self.canvas_2d.selected.clear();
        self.canvas_2d.needs_initial_fit = true;
        self.mode = WorkMode::Mode2D;
        self.set_toast("已按第一角法自动投影主/俯/左三视图与外包标注");
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            if ctrl && i.key_pressed(egui::Key::Z) {
                match self.mode {
                    WorkMode::Mode2D => {
                        if self.doc_2d.undo() {
                            self.set_toast("已撤销 2D 操作");
                        }
                    }
                    WorkMode::Mode3D => {
                        if self.doc_3d.undo() {
                            self.rebuild_3d_scene(false);
                            self.set_toast("已撤销 3D 操作");
                        }
                    }
                }
            }
            if ctrl && i.key_pressed(egui::Key::Y) {
                match self.mode {
                    WorkMode::Mode2D => {
                        if self.doc_2d.redo() {
                            self.set_toast("已重做 2D 操作");
                        }
                    }
                    WorkMode::Mode3D => {
                        if self.doc_3d.redo() {
                            self.rebuild_3d_scene(false);
                            self.set_toast("已重做 3D 操作");
                        }
                    }
                }
            }

            if self.mode == WorkMode::Mode2D {
                if i.key_pressed(egui::Key::Escape) {
                    self.canvas_2d.cancel_current(&mut self.doc_2d);
                } else if i.key_pressed(egui::Key::V) {
                    self.canvas_2d.set_tool(Tool2D::Select);
                } else if i.key_pressed(egui::Key::L) {
                    self.canvas_2d.set_tool(Tool2D::Line);
                } else if i.key_pressed(egui::Key::R) {
                    self.canvas_2d.set_tool(Tool2D::Rect);
                } else if i.key_pressed(egui::Key::C) {
                    self.canvas_2d.set_tool(Tool2D::Circle);
                } else if i.key_pressed(egui::Key::A) {
                    self.canvas_2d.set_tool(Tool2D::Arc);
                } else if i.key_pressed(egui::Key::P) {
                    self.canvas_2d.set_tool(Tool2D::Polyline);
                } else if i.key_pressed(egui::Key::T) {
                    self.canvas_2d.set_tool(Tool2D::Text);
                } else if i.key_pressed(egui::Key::D) {
                    self.canvas_2d.set_tool(Tool2D::LinearDim);
                } else if i.key_pressed(egui::Key::M) {
                    self.canvas_2d.set_tool(Tool2D::Move);
                } else if i.key_pressed(egui::Key::O) {
                    self.canvas_2d.set_tool(Tool2D::Offset);
                } else if i.key_pressed(egui::Key::F) {
                    self.canvas_2d.camera.fit_bounds(self.doc_2d.bounds(), self.last_2d_rect);
                } else if i.key_pressed(egui::Key::F3) {
                    self.canvas_2d.osnap = !self.canvas_2d.osnap;
                } else if i.key_pressed(egui::Key::F8) {
                    self.canvas_2d.ortho = !self.canvas_2d.ortho;
                } else if i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace) {
                    let ids: Vec<u64> = self.canvas_2d.selected.iter().copied().collect();
                    let removed = self.doc_2d.remove_entities(&ids);
                    if removed > 0 {
                        self.canvas_2d.selected.clear();
                        self.set_toast(format!("已删除 {removed} 个 2D 图元"));
                    }
                }
            } else {
                if i.key_pressed(egui::Key::F) {
                    self.camera_3d.fit_bounds(&self.scene_3d.bounds, true);
                } else if i.key_pressed(egui::Key::Escape) {
                    self.measure_mode_3d = false;
                    self.pick_a_3d = None;
                    self.pair_measure_3d = None;
                }
            }
        });
    }

    fn draw_top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &ThemePalette) {
        let en = self.english;
        egui::Panel::top("zencad_top_bar")
            .exact_size(44.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_bar)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    paint_brand_mark(ui, p, 22.0);
                    ui.label(
                        egui::RichText::new("ZenCAD")
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    subtle_vsep(ui, p);

                    // 文件下拉菜单（禁止出现 U+25BE 字符）
                    ui.menu_button(
                        egui::RichText::new(if en { "File" } else { "文件" })
                            .size(12.3)
                            .color(p.text_primary),
                        |ui| {
                            if ui.button(if en { "New Demo Project" } else { "新建演示工程 (法兰轴承座)" }).clicked() {
                                let proj = ZenCadProject::demo();
                                self.project_name = proj.name;
                                self.project_path = None;
                                self.doc_2d = proj.doc_2d;
                                self.doc_3d = proj.doc_3d;
                                self.canvas_2d.selected.clear();
                                self.canvas_2d.needs_initial_fit = true;
                                self.selected_feature_id = self.doc_3d.features.first().map(|f| f.id);
                                self.rebuild_3d_scene(true);
                                ui.close();
                            }
                            if ui.button(if en { "New Blank Project" } else { "新建空白工程" }).clicked() {
                                let proj = ZenCadProject::blank();
                                self.project_name = proj.name;
                                self.project_path = None;
                                self.doc_2d = proj.doc_2d;
                                self.doc_3d = proj.doc_3d;
                                self.canvas_2d.selected.clear();
                                self.selected_feature_id = None;
                                self.rebuild_3d_scene(true);
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(if en { "Open Project (.zencad)..." } else { "打开工程 (.zencad)..." }).clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter("ZenCAD Project", &["zencad"])
                                    .pick_file()
                                {
                                    self.open_any_file(&path);
                                }
                                ui.close();
                            }
                            if ui.button(if en { "Import CAD / 3D..." } else { "导入 DWG / DXF / STEP / STL..." }).clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter("CAD & 3D Files", &["dwg", "dxf", "step", "stp", "iges", "igs", "stl", "obj", "ply", "3mf", "glb", "gltf"])
                                    .pick_file()
                                {
                                    self.open_any_file(&path);
                                }
                                ui.close();
                            }
                            if ui.button(if en { "Save Project (.zencad)..." } else { "保存工程 (.zencad)..." }).clicked() {
                                let target = self.project_path.clone().or_else(|| {
                                    rfd::FileDialog::new()
                                        .set_file_name(format!("{}.zencad", self.project_name))
                                        .add_filter("ZenCAD Project", &["zencad"])
                                        .save_file()
                                });
                                if let Some(path) = target {
                                    let proj = ZenCadProject {
                                        schema_version: crate::project::PROJECT_SCHEMA_VERSION,
                                        name: self.project_name.clone(),
                                        doc_2d: self.doc_2d.clone(),
                                        doc_3d: self.doc_3d.clone(),
                                    };
                                    match proj.save_to_path(&path) {
                                        Ok(()) => {
                                            self.project_path = Some(path.clone());
                                            self.set_toast(format!("已保存工程至 {}", path.display()));
                                        }
                                        Err(e) => self.set_toast(e),
                                    }
                                }
                                ui.close();
                            }
                            ui.separator();
                            ui.label(egui::RichText::new(if en { "Export 2D" } else { "导出 2D 图纸" }).size(11.0).color(p.text_muted));
                            if ui.button("导出标准 DXF (.dxf)").clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_file_name("drawing.dxf").add_filter("DXF", &["dxf"]).save_file() {
                                    match export_dxf(&self.doc_2d, &path) {
                                        Ok(()) => self.set_toast(format!("已导出 DXF: {}", path.display())),
                                        Err(e) => self.set_toast(format!("导出失败: {e}")),
                                    }
                                }
                                ui.close();
                            }
                            if ui.button("导出标准 DWG (.dwg)").clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_file_name("drawing.dwg").add_filter("DWG", &["dwg"]).save_file() {
                                    match export_dwg(&self.doc_2d, &path) {
                                        Ok(()) => self.set_toast(format!("已导出 DWG: {}", path.display())),
                                        Err(e) => self.set_toast(format!("导出失败: {e}")),
                                    }
                                }
                                ui.close();
                            }
                            if ui.button("导出高清矢量 PDF (.pdf)").clicked() {
                                if let Some(path) = rfd::FileDialog::new().set_file_name("drawing.pdf").add_filter("PDF", &["pdf"]).save_file() {
                                    let font = load_system_cjk_font();
                                    match export_pdf(&self.doc_2d, &path, &PdfExportOptions::default(), font.as_deref()) {
                                        Ok([w, h]) => self.set_toast(format!("已导出矢量 PDF ({w:.0}×{h:.0} mm)")),
                                        Err(e) => self.set_toast(format!("导出 PDF 失败: {e}")),
                                    }
                                }
                                ui.close();
                            }
                            ui.separator();
                            ui.label(egui::RichText::new(if en { "Export 3D" } else { "导出 3D 模型" }).size(11.0).color(p.text_muted));
                            for fmt in [
                                ExportFormat3D::Step,
                                ExportFormat3D::StlBinary,
                                ExportFormat3D::Obj,
                                ExportFormat3D::ThreeMf,
                                ExportFormat3D::Glb,
                            ] {
                                if ui.button(fmt.label()).clicked() {
                                    let ext = fmt.extension();
                                    if let Some(path) = rfd::FileDialog::new()
                                        .set_file_name(format!("model.{ext}"))
                                        .add_filter(fmt.label(), &[ext])
                                        .save_file()
                                    {
                                        match export_scene(&self.scene_3d, &path, fmt) {
                                            Ok(()) => self.set_toast(format!("已导出 {}", fmt.label())),
                                            Err(e) => self.set_toast(format!("导出失败: {e}")),
                                        }
                                    }
                                    ui.close();
                                }
                            }
                        },
                    );

                    // 撤销 / 重做
                    let can_undo = match self.mode {
                        WorkMode::Mode2D => self.doc_2d.can_undo(),
                        WorkMode::Mode3D => self.doc_3d.can_undo(),
                    };
                    let can_redo = match self.mode {
                        WorkMode::Mode2D => self.doc_2d.can_redo(),
                        WorkMode::Mode3D => self.doc_3d.can_redo(),
                    };
                    if toolbar_btn(ui, p, if en { "Undo" } else { "撤销" }, can_undo).clicked() {
                        match self.mode {
                            WorkMode::Mode2D => { self.doc_2d.undo(); }
                            WorkMode::Mode3D => { self.doc_3d.undo(); self.rebuild_3d_scene(false); }
                        }
                    }
                    if toolbar_btn(ui, p, if en { "Redo" } else { "重做" }, can_redo).clicked() {
                        match self.mode {
                            WorkMode::Mode2D => { self.doc_2d.redo(); }
                            WorkMode::Mode3D => { self.doc_3d.redo(); self.rebuild_3d_scene(false); }
                        }
                    }

                    subtle_vsep(ui, p);

                    // 模式切换胶囊：2D 绘图与编辑 | 3D 实体建模
                    egui::Frame::new()
                        .fill(p.surface_subtle)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                if mode_pill_btn(
                                    ui,
                                    p,
                                    self.mode == WorkMode::Mode2D,
                                    if en { "2D Draft & Edit" } else { "2D 绘图与编辑" },
                                )
                                .clicked()
                                {
                                    self.mode = WorkMode::Mode2D;
                                }
                                if mode_pill_btn(
                                    ui,
                                    p,
                                    self.mode == WorkMode::Mode3D,
                                    if en { "3D Solid Modeling" } else { "3D 实体建模" },
                                )
                                .clicked()
                                {
                                    self.mode = WorkMode::Mode3D;
                                }
                            });
                        });

                    subtle_vsep(ui, p);

                    // 2D ↔ 3D 一键协同主按钮
                    match self.mode {
                        WorkMode::Mode2D => {
                            if primary_cta_btn(
                                ui,
                                p,
                                if en { "2D -> 3D Extrude" } else { "2D → 3D 拉伸" },
                            )
                            .clicked()
                            {
                                self.action_2d_to_3d_extrude();
                            }
                        }
                        WorkMode::Mode3D => {
                            if primary_cta_btn(
                                ui,
                                p,
                                if en { "3D -> 2D 3-Views" } else { "3D → 2D 三视图" },
                            )
                            .clicked()
                            {
                                self.action_3d_to_2d_three_views();
                            }
                        }
                    }

                    // 右侧系统控制：语言 / 主题 / 关于
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if toolbar_btn(ui, p, if en { "About" } else { "关于" }, true).clicked() {
                            self.show_about = true;
                        }
                        if toolbar_btn(
                            ui,
                            p,
                            if self.dark_theme {
                                if en { "Light" } else { "浅色" }
                            } else if en {
                                "Dark"
                            } else {
                                "深色"
                            },
                            true,
                        )
                        .clicked()
                        {
                            self.dark_theme = !self.dark_theme;
                            apply_zencad_theme(ctx, self.dark_theme);
                        }
                        if toolbar_btn(ui, p, if en { "中文" } else { "EN" }, true).clicked() {
                            self.english = !self.english;
                        }
                    });
                });
            });
    }

    // ───────────────────── 2D 工作台 ─────────────────────

    fn draw_2d_workbench(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let en = self.english;

        // 1. 左侧工具栏 + 图层管理
        egui::Panel::left("zencad_2d_left")
            .default_size(206.0)
            .size_range(180.0..=260.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_panel)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::same(8)),
            )
            .show(ui, |ui| {
                section_header(ui, p, if en { "Draw & Edit Tools" } else { "绘图与编辑工具" }, None);
                ui.add_space(4.0);

                let tools = [
                    Tool2D::Select, Tool2D::Line,
                    Tool2D::Rect, Tool2D::Circle,
                    Tool2D::Arc, Tool2D::Polyline,
                    Tool2D::Text, Tool2D::LinearDim,
                    Tool2D::Move, Tool2D::Copy,
                    Tool2D::Rotate, Tool2D::Offset,
                ];
                egui::Grid::new("zencad_2d_tool_grid")
                    .num_columns(2)
                    .spacing([5.0, 5.0])
                    .show(ui, |ui| {
                        for (idx, tool) in tools.iter().enumerate() {
                            let active = self.canvas_2d.tool == *tool;
                            let btn = egui::Button::new(
                                egui::RichText::new(tool.label(en))
                                    .size(11.5)
                                    .color(if active { p.accent_text } else { p.text_primary }),
                            )
                            .fill(if active { p.accent_soft } else { p.surface_elevated })
                            .stroke(Stroke::new(1.0, if active { p.accent } else { p.border }))
                            .min_size(Vec2::new(88.0, 26.0));
                            if ui.add(btn).clicked() {
                                self.canvas_2d.set_tool(*tool);
                            }
                            if idx % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });

                ui.add_space(6.0);
                egui::Grid::new("zencad_2d_util_grid")
                    .num_columns(2)
                    .spacing([5.0, 4.0])
                    .show(ui, |ui| {
                        if ui
                            .add(egui::Button::new(egui::RichText::new(if en { "Delete" } else { "删除 Del" }).size(11.2).color(p.danger)).min_size(Vec2::new(88.0, 24.0)))
                            .clicked()
                        {
                            let ids: Vec<u64> = self.canvas_2d.selected.iter().copied().collect();
                            let n = self.doc_2d.remove_entities(&ids);
                            self.canvas_2d.selected.clear();
                            if n > 0 {
                                self.set_toast(format!("已删除 {n} 个图元"));
                            }
                        }
                        if ui
                            .add(egui::Button::new(egui::RichText::new(if en { "Fit View F" } else { "适应视口 F" }).size(11.2)).min_size(Vec2::new(88.0, 24.0)))
                            .clicked()
                        {
                            self.canvas_2d.camera.fit_bounds(self.doc_2d.bounds(), self.last_2d_rect);
                        }
                        ui.end_row();

                        if toolbar_toggle(ui, p, self.canvas_2d.ortho, if en { "Ortho F8" } else { "正交 F8" }).clicked() {
                            self.canvas_2d.ortho = !self.canvas_2d.ortho;
                        }
                        if toolbar_toggle(ui, p, self.canvas_2d.osnap, if en { "OSNAP F3" } else { "捕捉 F3" }).clicked() {
                            self.canvas_2d.osnap = !self.canvas_2d.osnap;
                        }
                        ui.end_row();
                    });

                if self.canvas_2d.tool == Tool2D::Offset {
                    ui.add_space(6.0);
                    card_frame(p).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new("偏移距离 (mm)").size(11.5).color(p.text_secondary));
                            ui.add(egui::DragValue::new(&mut self.canvas_2d.offset_distance).speed(0.5).range(0.1..=500.0));
                        });
                    });
                }

                ui.add_space(10.0);
                let l_badge = format!("{}", self.doc_2d.layers.len());
                section_header(ui, p, if en { "Layers" } else { "图层管理" }, Some(&l_badge));
                ui.add_space(4.0);

                egui::ScrollArea::vertical().id_salt("zencad_2d_layers").show(ui, |ui| {
                    let mut toggle_vis = None;
                    let mut toggle_lock = None;
                    for layer in &self.doc_2d.layers {
                        let is_cur = self.canvas_2d.active_layer == layer.id;
                        egui::Frame::new()
                            .fill(if is_cur { p.accent_soft } else { Color32::TRANSPARENT })
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(5, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let mut vis = layer.visible;
                                    if tiny_check(ui, p, &mut vis).changed() {
                                        toggle_vis = Some((layer.id, vis));
                                    }
                                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        dot.center(),
                                        4.5,
                                        Color32::from_rgb(layer.color[0], layer.color[1], layer.color[2]),
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(&layer.name)
                                                    .size(11.8)
                                                    .color(if is_cur { p.accent_text } else { p.text_primary }),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        self.canvas_2d.active_layer = layer.id;
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new(if layer.locked { "锁" } else { "开" })
                                                        .size(10.5)
                                                        .color(if layer.locked { p.warning } else { p.text_muted }),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            toggle_lock = Some((layer.id, !layer.locked));
                                        }
                                    });
                                });
                            });
                    }
                    if let Some((lid, v)) = toggle_vis {
                        if let Some(l) = self.doc_2d.layer_by_id_mut(lid) {
                            l.visible = v;
                        }
                    }
                    if let Some((lid, lk)) = toggle_lock {
                        if let Some(l) = self.doc_2d.layer_by_id_mut(lid) {
                            l.locked = lk;
                        }
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.new_layer_name).desired_width(118.0));
                        if ui.button(if en { "+ Add" } else { "+ 图层" }).clicked() && !self.new_layer_name.trim().is_empty() {
                            let name = self.new_layer_name.trim().to_string();
                            let lid = self.doc_2d.add_layer(name, [168, 85, 247, 255], LineStyle::Solid);
                            self.canvas_2d.active_layer = lid;
                        }
                    });
                });
            });

        // 2. 右侧属性检查与快速精确创建面板
        egui::Panel::right("zencad_2d_right")
            .default_size(258.0)
            .size_range(220.0..=320.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_panel)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::same(10)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("zencad_2d_inspector").show(ui, |ui| {
                    section_header(ui, p, if en { "Properties" } else { "图元属性检查" }, None);
                    ui.add_space(4.0);

                    if self.canvas_2d.selected.len() == 1 {
                        let sel_id = *self.canvas_2d.selected.iter().next().unwrap();
                        if let Some(mut ent) = self.doc_2d.get_entity(sel_id).cloned() {
                            let mut dirty = false;
                            card_frame(p).show(ui, |ui| {
                                ui.vertical(|ui| {
                                    kv_row(ui, p, if en { "Type" } else { "类型" }, ent.kind_name());
                                    kv_row(ui, p, "ID", &format!("#{}", ent.id));
                                    ui.add_space(4.0);

                                    // 所属图层切换
                                    let cur_layer_name = self
                                        .doc_2d
                                        .layer_by_id(ent.layer_id)
                                        .map(|l| l.name.clone())
                                        .unwrap_or_else(|| "0".into());
                                    egui::ComboBox::from_label(if en { "Layer" } else { "图层" })
                                        .selected_text(cur_layer_name)
                                        .show_ui(ui, |ui| {
                                            for l in &self.doc_2d.layers {
                                                if ui.selectable_value(&mut ent.layer_id, l.id, &l.name).changed() {
                                                    dirty = true;
                                                }
                                            }
                                        });
                                    ui.add_space(4.0);

                                    match &mut ent.kind {
                                        Entity2DKind::Line { p0, p1 } => {
                                            ui.horizontal(|ui| {
                                                ui.label("起点:");
                                                dirty |= ui.add(egui::DragValue::new(&mut p0[0]).speed(0.5).prefix("X ")).changed();
                                                dirty |= ui.add(egui::DragValue::new(&mut p0[1]).speed(0.5).prefix("Y ")).changed();
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label("终点:");
                                                dirty |= ui.add(egui::DragValue::new(&mut p1[0]).speed(0.5).prefix("X ")).changed();
                                                dirty |= ui.add(egui::DragValue::new(&mut p1[1]).speed(0.5).prefix("Y ")).changed();
                                            });
                                            kv_row(ui, p, "长度", &format!("{:.2} mm", zencad_2d::dist2(*p0, *p1)));
                                        }
                                        Entity2DKind::Circle { center, radius } => {
                                            ui.horizontal(|ui| {
                                                ui.label("圆心:");
                                                dirty |= ui.add(egui::DragValue::new(&mut center[0]).speed(0.5).prefix("X ")).changed();
                                                dirty |= ui.add(egui::DragValue::new(&mut center[1]).speed(0.5).prefix("Y ")).changed();
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label("半径 R:");
                                                dirty |= ui.add(egui::DragValue::new(radius).speed(0.5).range(0.1..=10000.0)).changed();
                                            });
                                            kv_row(ui, p, "直径 Ø", &format!("{:.2} mm", *radius * 2.0));
                                        }
                                        Entity2DKind::Arc { center, radius, start_angle, end_angle } => {
                                            ui.horizontal(|ui| {
                                                ui.label("圆心:");
                                                dirty |= ui.add(egui::DragValue::new(&mut center[0]).speed(0.5).prefix("X ")).changed();
                                                dirty |= ui.add(egui::DragValue::new(&mut center[1]).speed(0.5).prefix("Y ")).changed();
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label("半径 R:");
                                                dirty |= ui.add(egui::DragValue::new(radius).speed(0.5).range(0.1..=10000.0)).changed();
                                            });
                                            let mut sa_deg = start_angle.to_degrees();
                                            let mut ea_deg = end_angle.to_degrees();
                                            ui.horizontal(|ui| {
                                                ui.label("角度°:");
                                                if ui.add(egui::DragValue::new(&mut sa_deg).speed(1.0).prefix("起 ")).changed() {
                                                    *start_angle = sa_deg.to_radians();
                                                    dirty = true;
                                                }
                                                if ui.add(egui::DragValue::new(&mut ea_deg).speed(1.0).prefix("终 ")).changed() {
                                                    *end_angle = ea_deg.to_radians();
                                                    dirty = true;
                                                }
                                            });
                                        }
                                        Entity2DKind::Polyline { points, closed } => {
                                            kv_row(ui, p, "顶点数", &format!("{}", points.len()));
                                            if ui.checkbox(closed, "闭合轮廓").changed() {
                                                dirty = true;
                                            }
                                            if *closed {
                                                let area = zencad_2d::signed_polygon_area(points).abs();
                                                kv_row(ui, p, "围合面积", &format!("{area:.1} mm²"));
                                            }
                                        }
                                        Entity2DKind::Text { pos, content, height, .. } => {
                                            ui.horizontal(|ui| {
                                                ui.label("位置:");
                                                dirty |= ui.add(egui::DragValue::new(&mut pos[0]).speed(0.5).prefix("X ")).changed();
                                                dirty |= ui.add(egui::DragValue::new(&mut pos[1]).speed(0.5).prefix("Y ")).changed();
                                            });
                                            ui.label("文本内容:");
                                            if ui.text_edit_singleline(content).changed() {
                                                dirty = true;
                                            }
                                            ui.horizontal(|ui| {
                                                ui.label("字高:");
                                                dirty |= ui.add(egui::DragValue::new(height).speed(0.2).range(1.0..=200.0)).changed();
                                            });
                                        }
                                        Entity2DKind::LinearDim { p1, p2, dim_line_pos, override_text } => {
                                            let (_, _, val) = zencad_2d::linear_dim_geometry(*p1, *p2, *dim_line_pos);
                                            kv_row(ui, p, "实测尺寸", &format!("{val:.2} mm"));
                                            let mut ov = override_text.clone().unwrap_or_default();
                                            ui.label("自定义覆盖文本:");
                                            if ui.text_edit_singleline(&mut ov).changed() {
                                                *override_text = if ov.trim().is_empty() { None } else { Some(ov) };
                                                dirty = true;
                                            }
                                        }
                                    }
                                });
                            });
                            if dirty {
                                self.doc_2d.replace_entity(ent);
                            }
                        }
                    } else if self.canvas_2d.selected.len() > 1 {
                        card_frame(p).show(ui, |ui| {
                            ui.vertical(|ui| {
                                kv_row(ui, p, "已选中图元", &format!("{} 个", self.canvas_2d.selected.len()));
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("左右镜像").clicked() {
                                        let ids: Vec<u64> = self.canvas_2d.selected.iter().copied().collect();
                                        let new_ids = self.doc_2d.mirror_entities(&ids, [0.0, 0.0], [0.0, 100.0], true);
                                        self.canvas_2d.selected = new_ids.into_iter().collect();
                                    }
                                    if ui.button("等比×1.2").clicked() {
                                        let ids: Vec<u64> = self.canvas_2d.selected.iter().copied().collect();
                                        self.doc_2d.scale_entities(&ids, [0.0, 0.0], 1.2);
                                    }
                                });
                            });
                        });
                    } else {
                        ui.label(
                            egui::RichText::new(if en {
                                "Click any 2D entity to edit coordinates precisely."
                            } else {
                                "点选任意 2D 图元可精确修改坐标与半径。"
                            })
                            .size(11.5)
                            .color(p.text_muted),
                        );
                    }

                    ui.add_space(10.0);
                    section_header(ui, p, if en { "Quick Precision Create" } else { "快速数值创建" }, None);
                    ui.add_space(4.0);
                    card_frame(p).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label("矩形:");
                                ui.add(egui::DragValue::new(&mut self.quick_rect_w).speed(1.0).range(1.0..=2000.0).prefix("W "));
                                ui.add(egui::DragValue::new(&mut self.quick_rect_h).speed(1.0).range(1.0..=2000.0).prefix("H "));
                            });
                            if ui.button(if en { "+ Add Centered Rect" } else { "+ 添加居中矩形" }).clicked() {
                                let hw = self.quick_rect_w * 0.5;
                                let hh = self.quick_rect_h * 0.5;
                                let id = self.doc_2d.add_entity(
                                    self.canvas_2d.active_layer,
                                    Entity2DKind::Polyline {
                                        points: vec![[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]],
                                        closed: true,
                                    },
                                );
                                self.canvas_2d.selected.clear();
                                self.canvas_2d.selected.insert(id);
                            }
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label("圆 R:");
                                ui.add(egui::DragValue::new(&mut self.quick_circle_r).speed(0.5).range(0.5..=2000.0));
                                if ui.button(if en { "+ Circle" } else { "+ 添加圆" }).clicked() {
                                    let id = self.doc_2d.add_entity(
                                        self.canvas_2d.active_layer,
                                        Entity2DKind::Circle {
                                            center: [0.0, 0.0],
                                            radius: self.quick_circle_r,
                                        },
                                    );
                                    self.canvas_2d.selected.clear();
                                    self.canvas_2d.selected.insert(id);
                                }
                            });
                        });
                    });

                    ui.add_space(10.0);
                    section_header(ui, p, if en { "2D -> 3D Extrude" } else { "2D → 3D 拉伸协同" }, None);
                    ui.add_space(4.0);
                    let profiles = self.doc_2d.extract_closed_profiles();
                    let total_holes: usize = profiles.iter().map(|pr| pr.holes.len()).sum();
                    card_frame(p).show(ui, |ui| {
                        ui.vertical(|ui| {
                            kv_row(ui, p, "识别闭合外轮廓", &format!("{} 个", profiles.len()));
                            kv_row(ui, p, "识别嵌套内孔", &format!("{total_holes} 个"));
                            ui.horizontal(|ui| {
                                ui.label("拉伸深度:");
                                ui.add(egui::DragValue::new(&mut self.extrude_depth).speed(0.5).range(0.5..=1000.0).suffix(" mm"));
                            });
                            ui.add_space(4.0);
                            if primary_cta_btn(ui, p, if en { "Extrude to 3D Solid" } else { "一键拉伸为 3D 实体" }).clicked() {
                                self.action_2d_to_3d_extrude();
                            }
                        });
                    });
                });
            });

        // 3. 底部 CAD 命令输入框与引导条
        egui::Panel::bottom("zencad_2d_cmd")
            .exact_size(34.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_bar)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new(if en { "CMD:" } else { "命令:" })
                            .size(12.0)
                            .strong()
                            .color(p.accent_text),
                    );
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.canvas_2d.command_input)
                            .hint_text(if en {
                                "L / C / R / O or 0,0 / @100,0 / 25"
                            } else {
                                "输入 L/C/R/O 或坐标 0,0 / @100,0 / 半径 25 回车"
                            })
                            .desired_width(270.0),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let cmd = std::mem::take(&mut self.canvas_2d.command_input);
                        self.canvas_2d
                            .execute_command(&mut self.doc_2d, &cmd, self.last_2d_rect);
                        resp.request_focus();
                    }
                    subtle_vsep(ui, p);
                    let prompt = self.canvas_2d.tool.prompt(self.canvas_2d.draft_points.len(), en);
                    ui.label(egui::RichText::new(prompt).size(11.5).color(p.text_secondary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(&self.canvas_2d.last_status)
                                .size(11.2)
                                .color(p.text_muted),
                        );
                    });
                });
            });

        // 4. 中央无限 2D 矢量画布
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.last_2d_rect = self.canvas_2d.draw_canvas(ui, &mut self.doc_2d, p, en);
            });
    }

    // ───────────────────── 3D 工作台 ─────────────────────

    fn draw_3d_workbench(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        let en = self.english;

        // 1. 左侧参数建模按钮组 + 特征树
        egui::Panel::left("zencad_3d_left")
            .default_size(226.0)
            .size_range(190.0..=290.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_panel)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::same(8)),
            )
            .show(ui, |ui| {
                section_header(ui, p, if en { "Create Solid" } else { "创建 3D 参数特征" }, None);
                ui.add_space(4.0);

                egui::Grid::new("zencad_3d_create_grid")
                    .num_columns(2)
                    .spacing([5.0, 5.0])
                    .show(ui, |ui| {
                        let mut created_id: Option<u64> = None;
                        if ui.add(egui::Button::new(if en { "+ Box" } else { "+ 长方体" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            created_id = Some(self.doc_3d.add_feature(
                                format!("长方体 #{}", self.doc_3d.next_id),
                                None,
                                Transform3D::default(),
                                Feature3DKind::Box { width: 50.0, depth: 40.0, height: 30.0, chamfer: 2.0 },
                            ));
                        }
                        if ui.add(egui::Button::new(if en { "+ Cylinder" } else { "+ 圆柱" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            created_id = Some(self.doc_3d.add_feature(
                                format!("圆柱 #{}", self.doc_3d.next_id),
                                None,
                                Transform3D::default(),
                                Feature3DKind::Cylinder { radius: 20.0, height: 45.0, segments: 48 },
                            ));
                        }
                        ui.end_row();

                        if ui.add(egui::Button::new(if en { "+ Tube" } else { "+ 空心圆管" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            created_id = Some(self.doc_3d.add_feature(
                                format!("圆管 #{}", self.doc_3d.next_id),
                                None,
                                Transform3D::default(),
                                Feature3DKind::Tube { outer_radius: 26.0, inner_radius: 15.0, height: 40.0, segments: 48 },
                            ));
                        }
                        if ui.add(egui::Button::new(if en { "+ Cone" } else { "+ 圆锥/台" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            created_id = Some(self.doc_3d.add_feature(
                                format!("圆台 #{}", self.doc_3d.next_id),
                                None,
                                Transform3D::default(),
                                Feature3DKind::Cone { bottom_radius: 24.0, top_radius: 12.0, height: 35.0, segments: 48 },
                            ));
                        }
                        ui.end_row();

                        if ui.add(egui::Button::new(if en { "+ Sphere" } else { "+ 球体" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            created_id = Some(self.doc_3d.add_feature(
                                format!("球体 #{}", self.doc_3d.next_id),
                                None,
                                Transform3D::default(),
                                Feature3DKind::Sphere { radius: 22.0, segments: 40 },
                            ));
                        }
                        if ui.add(egui::Button::new(if en { "+ Revolve" } else { "+ 旋转体" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            created_id = Some(self.doc_3d.add_feature(
                                format!("阶梯轴 #{}", self.doc_3d.next_id),
                                None,
                                Transform3D::default(),
                                Feature3DKind::Revolve2D {
                                    profile: vec![[8.0, 0.0], [22.0, 0.0], [22.0, 12.0], [14.0, 12.0], [14.0, 38.0], [8.0, 38.0]],
                                    angle_deg: 360.0,
                                    segments: 48,
                                },
                            ));
                        }
                        ui.end_row();

                        if ui.add(egui::Button::new(if en { "Bool Subtract" } else { "布尔切除" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            if self.doc_3d.features.len() >= 2 {
                                let n = self.doc_3d.features.len();
                                let t_id = self.doc_3d.features[n - 2].id;
                                let c_id = self.doc_3d.features[n - 1].id;
                                created_id = Some(self.doc_3d.add_feature(
                                    format!("布尔切除 #{}", self.doc_3d.next_id),
                                    None,
                                    Transform3D::default(),
                                    Feature3DKind::BooleanOp { op: BoolKind::Subtract, target_id: t_id, tool_id: c_id },
                                ));
                            } else {
                                self.set_toast("需要至少 2 个特征才能执行布尔切除");
                            }
                        }
                        if ui.add(egui::Button::new(if en { "From 2D" } else { "2D 轮廓拉伸" }).min_size(Vec2::new(98.0, 25.0))).clicked() {
                            self.action_2d_to_3d_extrude();
                        }
                        ui.end_row();

                        if let Some(fid) = created_id {
                            self.selected_feature_id = Some(fid);
                            self.rebuild_3d_scene(true);
                        }
                    });

                ui.add_space(10.0);
                let badge = format!("{} 项", self.doc_3d.features.len());
                section_header(ui, p, if en { "Feature Tree" } else { "参数特征树" }, Some(&badge));
                ui.add_space(4.0);

                // 特征树操作按钮行
                if let Some(sel_id) = self.selected_feature_id {
                    ui.horizontal(|ui| {
                        if ui.small_button(if en { "Dup" } else { "复制" }).clicked() {
                            if let Some(nid) = self.doc_3d.duplicate_feature(sel_id) {
                                self.selected_feature_id = Some(nid);
                                self.rebuild_3d_scene(false);
                            }
                        }
                        if ui.small_button(if en { "Up" } else { "上移" }).clicked() {
                            if self.doc_3d.move_feature_order(sel_id, -1) {
                                self.rebuild_3d_scene(false);
                            }
                        }
                        if ui.small_button(if en { "Down" } else { "下移" }).clicked() {
                            if self.doc_3d.move_feature_order(sel_id, 1) {
                                self.rebuild_3d_scene(false);
                            }
                        }
                        if ui.small_button(egui::RichText::new(if en { "Del" } else { "删除" }).color(p.danger)).clicked() {
                            if self.doc_3d.remove_feature(sel_id) {
                                self.selected_feature_id = self.doc_3d.features.first().map(|f| f.id);
                                self.rebuild_3d_scene(false);
                            }
                        }
                    });
                    ui.add_space(4.0);
                }

                egui::ScrollArea::vertical().id_salt("zencad_3d_tree").show(ui, |ui| {
                    let mut vis_change: Option<(u64, bool)> = None;
                    for feat in &self.doc_3d.features {
                        let is_sel = self.selected_feature_id == Some(feat.id);
                        egui::Frame::new()
                            .fill(if is_sel { p.accent_soft } else { Color32::TRANSPARENT })
                            .stroke(if is_sel { Stroke::new(1.0, p.accent_border) } else { Stroke::NONE })
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(5, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let mut vis = feat.visible;
                                    if tiny_check(ui, p, &mut vis).changed() {
                                        vis_change = Some((feat.id, vis));
                                    }
                                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        dot.center(),
                                        4.5,
                                        Color32::from_rgb(
                                            (feat.color[0] * 255.0) as u8,
                                            (feat.color[1] * 255.0) as u8,
                                            (feat.color[2] * 255.0) as u8,
                                        ),
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(&feat.name)
                                                    .size(11.8)
                                                    .color(if is_sel { p.accent_text } else { p.text_primary }),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        self.selected_feature_id = Some(feat.id);
                                    }
                                });
                            });
                    }
                    if let Some((fid, v)) = vis_change {
                        if let Some(mut f) = self.doc_3d.get_feature(fid).cloned() {
                            f.visible = v;
                            self.doc_3d.update_feature(f);
                            self.rebuild_3d_scene(false);
                        }
                    }
                });
            });

        // 2. 右侧参数检查器 + 包络与重量估算
        egui::Panel::right("zencad_3d_right")
            .default_size(268.0)
            .size_range(230.0..=330.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_panel)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::same(10)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("zencad_3d_inspector").show(ui, |ui| {
                    section_header(ui, p, if en { "Feature Inspector" } else { "参数检查器" }, None);
                    ui.add_space(4.0);

                    if let Some(sel_id) = self.selected_feature_id {
                        if let Some(mut feat) = self.doc_3d.get_feature(sel_id).cloned() {
                            let mut dirty = false;
                            card_frame(p).show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(if en { "Name:" } else { "名称:" });
                                        if ui.text_edit_singleline(&mut feat.name).changed() {
                                            dirty = true;
                                        }
                                    });
                                    kv_row(ui, p, if en { "Type" } else { "特征类型" }, feat.kind.type_label());
                                    ui.add_space(4.0);

                                    match &mut feat.kind {
                                        Feature3DKind::Box { width, depth, height, chamfer } => {
                                            ui.horizontal(|ui| { ui.label("长 W:"); dirty |= ui.add(egui::DragValue::new(width).speed(0.5).range(1.0..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("宽 D:"); dirty |= ui.add(egui::DragValue::new(depth).speed(0.5).range(1.0..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("高 H:"); dirty |= ui.add(egui::DragValue::new(height).speed(0.5).range(1.0..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("倒斜角 C:"); dirty |= ui.add(egui::DragValue::new(chamfer).speed(0.2).range(0.0..=100.0).suffix(" mm")).changed(); });
                                        }
                                        Feature3DKind::Cylinder { radius, height, segments } => {
                                            ui.horizontal(|ui| { ui.label("半径 R:"); dirty |= ui.add(egui::DragValue::new(radius).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("高度 H:"); dirty |= ui.add(egui::DragValue::new(height).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("细分段数:"); dirty |= ui.add(egui::DragValue::new(segments).range(12..=128)).changed(); });
                                        }
                                        Feature3DKind::Tube { outer_radius, inner_radius, height, segments } => {
                                            ui.horizontal(|ui| { ui.label("外半径 R:"); dirty |= ui.add(egui::DragValue::new(outer_radius).speed(0.5).range(1.0..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("内孔径 r:"); dirty |= ui.add(egui::DragValue::new(inner_radius).speed(0.5).range(0.2..=(*outer_radius - 0.5).max(0.5)).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("高度 H:"); dirty |= ui.add(egui::DragValue::new(height).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("细分段数:"); dirty |= ui.add(egui::DragValue::new(segments).range(12..=128)).changed(); });
                                        }
                                        Feature3DKind::Cone { bottom_radius, top_radius, height, segments } => {
                                            ui.horizontal(|ui| { ui.label("底半径:"); dirty |= ui.add(egui::DragValue::new(bottom_radius).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("顶半径:"); dirty |= ui.add(egui::DragValue::new(top_radius).speed(0.5).range(0.0..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("高度 H:"); dirty |= ui.add(egui::DragValue::new(height).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("细分段数:"); dirty |= ui.add(egui::DragValue::new(segments).range(12..=128)).changed(); });
                                        }
                                        Feature3DKind::Sphere { radius, segments } => {
                                            ui.horizontal(|ui| { ui.label("半径 R:"); dirty |= ui.add(egui::DragValue::new(radius).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                            ui.horizontal(|ui| { ui.label("细分段数:"); dirty |= ui.add(egui::DragValue::new(segments).range(16..=96)).changed(); });
                                        }
                                        Feature3DKind::Extrude2D { depth, holes, .. } => {
                                            kv_row(ui, p, "内孔数", &format!("{} 个", holes.len()));
                                            ui.horizontal(|ui| { ui.label("拉伸深度:"); dirty |= ui.add(egui::DragValue::new(depth).speed(0.5).range(0.5..=2000.0).suffix(" mm")).changed(); });
                                        }
                                        Feature3DKind::Revolve2D { angle_deg, segments, .. } => {
                                            ui.horizontal(|ui| { ui.label("旋转角°:"); dirty |= ui.add(egui::DragValue::new(angle_deg).speed(2.0).range(15.0..=360.0)).changed(); });
                                            ui.horizontal(|ui| { ui.label("细分段数:"); dirty |= ui.add(egui::DragValue::new(segments).range(12..=96)).changed(); });
                                        }
                                        Feature3DKind::BooleanOp { op, target_id, tool_id } => {
                                            kv_row(ui, p, "目标 / 刀具", &format!("#{target_id} / #{tool_id}"));
                                            ui.horizontal(|ui| {
                                                for k in [BoolKind::Union, BoolKind::Subtract, BoolKind::Intersect] {
                                                    if ui.selectable_value(op, k, match k {
                                                        BoolKind::Union => "合并",
                                                        BoolKind::Subtract => "切除",
                                                        BoolKind::Intersect => "求交",
                                                    }).changed() {
                                                        dirty = true;
                                                    }
                                                }
                                            });
                                        }
                                        Feature3DKind::ImportedMesh { source_name, indices, .. } => {
                                            kv_row(ui, p, "来源", source_name);
                                            kv_row(ui, p, "三角面数", &format!("{}", indices.len() / 3));
                                        }
                                    }

                                    ui.separator();
                                    ui.label(egui::RichText::new(if en { "Transform (mm / deg)" } else { "空间变换 (位置 / 旋转 / 缩放)" }).size(11.2).color(p.text_secondary));
                                    ui.horizontal(|ui| {
                                        ui.label("位:");
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.translate[0]).speed(0.5).prefix("X")).changed();
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.translate[1]).speed(0.5).prefix("Y")).changed();
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.translate[2]).speed(0.5).prefix("Z")).changed();
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label("旋:");
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.rotate_deg[0]).speed(1.0).prefix("X")).changed();
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.rotate_deg[1]).speed(1.0).prefix("Y")).changed();
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.rotate_deg[2]).speed(1.0).prefix("Z")).changed();
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label("缩:");
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.scale[0]).speed(0.05).range(0.05..=20.0).prefix("X")).changed();
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.scale[1]).speed(0.05).range(0.05..=20.0).prefix("Y")).changed();
                                        dirty |= ui.add(egui::DragValue::new(&mut feat.transform.scale[2]).speed(0.05).range(0.05..=20.0).prefix("Z")).changed();
                                    });

                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label("外观色:");
                                        for &col in zencad_3d::geometry::PART_PALETTE {
                                            let c32 = Color32::from_rgb((col[0] * 255.0) as u8, (col[1] * 255.0) as u8, (col[2] * 255.0) as u8);
                                            let (sw, r) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                            ui.painter().circle_filled(sw.center(), 7.0, c32);
                                            if r.clicked() {
                                                feat.color = col;
                                                dirty = true;
                                            }
                                        }
                                    });
                                });
                            });
                            if dirty {
                                self.doc_3d.update_feature(feat);
                                self.rebuild_3d_scene(false);
                            }
                        }
                    }

                    ui.add_space(10.0);
                    section_header(ui, p, if en { "Mass & Envelope" } else { "包络尺寸与重量估算" }, None);
                    ui.add_space(4.0);
                    let mass = self.scene_3d.visible_mass_summary(None);
                    let sz = mass.bounds.size();
                    let preset = &MATERIAL_PRESETS[self.material_idx.min(MATERIAL_PRESETS.len() - 1)];
                    let weight_g = estimate_weight_grams(mass.volume_mm3, preset.density_g_cm3);

                    card_frame(p).show(ui, |ui| {
                        ui.vertical(|ui| {
                            kv_row(ui, p, "外包 L×W×H", &format!("{:.1} × {:.1} × {:.1} mm", sz.x, sz.y, sz.z));
                            kv_row(ui, p, "净体积", &format!("{:.2} cm³", mass.volume_mm3 / 1000.0));
                            kv_row(ui, p, "总表面积", &format!("{:.2} cm²", mass.surface_area_mm2 / 100.0));
                            ui.add_space(3.0);
                            egui::ComboBox::from_label(if en { "Material" } else { "材质" })
                                .selected_text(preset.name)
                                .width(150.0)
                                .show_ui(ui, |ui| {
                                    for (i, mp) in MATERIAL_PRESETS.iter().enumerate() {
                                        ui.selectable_value(&mut self.material_idx, i, mp.name);
                                    }
                                });
                            let w_str = if weight_g >= 1000.0 {
                                format!("{:.3} kg", weight_g / 1000.0)
                            } else {
                                format!("{weight_g:.1} g")
                            };
                            kv_row(ui, p, "估算重量", &w_str);
                        });
                    });

                    // 点选解析面与两点测距信息卡片
                    if self.single_info_3d.is_some() || self.pair_measure_3d.is_some() {
                        ui.add_space(10.0);
                        section_header(ui, p, if en { "Inspection & Measure" } else { "精密拾取与测距" }, None);
                        ui.add_space(4.0);
                        card_frame(p).show(ui, |ui| {
                            ui.vertical(|ui| {
                                if let Some(ref info) = self.single_info_3d {
                                    kv_row(ui, p, "命中零件", &info.part_name);
                                    kv_row(ui, p, "曲面类型", &info.surface_label);
                                    if let Some(d) = info.diameter_mm {
                                        kv_row(ui, p, "精确直径", &format!("Ø{d:.2} mm"));
                                    }
                                    if let Some(a) = info.face_area_mm2 {
                                        kv_row(ui, p, "面积", &format!("{a:.2} mm²"));
                                    }
                                }
                                if let Some(ref pm) = self.pair_measure_3d {
                                    ui.separator();
                                    kv_row(ui, p, "两点直线距离", &format!("{:.3} mm", pm.point_distance_mm));
                                    kv_row(
                                        ui,
                                        p,
                                        "ΔX / ΔY / ΔZ",
                                        &format!("{:.2} / {:.2} / {:.2}", pm.delta_xyz_mm[0], pm.delta_xyz_mm[1], pm.delta_xyz_mm[2]),
                                    );
                                    if let (Some(lbl), Some(val)) = (&pm.relation_label, &pm.relation_value) {
                                        kv_row(ui, p, lbl, val);
                                    }
                                }
                            });
                        });
                    }
                });
            });

        // 3. 底部状态栏
        egui::Panel::bottom("zencad_3d_status")
            .exact_size(28.0)
            .frame(
                egui::Frame::new()
                    .fill(p.surface_bar)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let kernel_tag = if self.kernel_status.available {
                        format!("OCCT 内核已启用 ({})", self.kernel_status.version.as_deref().unwrap_or("OK"))
                    } else {
                        "纯 Rust 参数建模内核 (Lite 零依赖)".to_string()
                    };
                    ui.label(egui::RichText::new(kernel_tag).size(11.2).color(p.accent_text));
                    subtle_vsep(ui, p);
                    ui.label(
                        egui::RichText::new(format!(
                            "特征: {}  |  三角面: {}",
                            self.doc_3d.features.len(),
                            self.scene_3d.total_triangles()
                        ))
                        .size(11.2)
                        .color(p.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(if en {
                                "Left Drag: Orbit | Right Drag: Pan | Wheel: Zoom | Click: Pick"
                            } else {
                                "左键拖拽旋转 · 右键拖拽平移 · 滚轮缩放 · 点击选中特征/测距"
                            })
                            .size(11.0)
                            .color(p.text_muted),
                        );
                    });
                });
            });

        // 4. 中央 4×MSAA PBR 3D 视口
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let vp_rect = ui.available_rect_before_wrap();
                let resp = ui.interact(vp_rect, ui.id().with("zencad_3d_viewport"), Sense::click_and_drag());

                // 相机交互
                if resp.dragged_by(egui::PointerButton::Primary) {
                    let d = resp.drag_delta();
                    self.camera_3d.orbit(glam::Vec2::new(d.x, d.y));
                }
                if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
                    let d = resp.drag_delta();
                    self.camera_3d.pan(glam::Vec2::new(d.x, d.y), vp_rect.height());
                }
                if resp.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.1 {
                        self.camera_3d.zoom(scroll);
                    }
                }

                // 点击 BVH 拾取特征或两点测距
                if resp.clicked_by(egui::PointerButton::Primary) {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let local_xy = glam::Vec2::new(pos.x - vp_rect.min.x, pos.y - vp_rect.min.y);
                        let vp_sz = glam::Vec2::new(vp_rect.width(), vp_rect.height());
                        let ray = self.camera_3d.screen_to_ray(local_xy, vp_sz);
                        let clip_eq = self.clip_3d.plane_equation(&self.scene_3d.bounds);
                        if let Some(hit) = self.picker_3d.pick(&self.scene_3d, ray, clip_eq, true) {
                            if let Some(fid) = hit.feature_id {
                                self.selected_feature_id = Some(fid);
                            }
                            self.single_info_3d = inspect_single_hit(&self.scene_3d, &hit);
                            if self.measure_mode_3d {
                                if let Some(prev) = self.pick_a_3d.take() {
                                    self.pair_measure_3d = Some(measure_pair_hits(&self.scene_3d, &prev, &hit));
                                } else {
                                    self.pick_a_3d = Some(hit);
                                    self.pair_measure_3d = None;
                                }
                            }
                        }
                    }
                }

                // 构建 3D 测量叠加线
                let mut overlay_lines = Vec::new();
                if let Some(ref pm) = self.pair_measure_3d {
                    overlay_lines.push((
                        [pm.p1[0] as f32, pm.p1[1] as f32, pm.p1[2] as f32],
                        [pm.p2[0] as f32, pm.p2[1] as f32, pm.p2[2] as f32],
                        [0.98, 0.45, 0.08, 1.0],
                    ));
                }

                // 挂载 wgpu 3D 渲染回调
                let ppp = ui.ctx().pixels_per_point();
                let cb = Viewport3dPaintCallback {
                    renderer: Arc::clone(&self.renderer),
                    doc_version: self.scene_3d_version,
                    doc: Arc::clone(&self.scene_3d),
                    camera: self.camera_3d.clone(),
                    rect_px: [
                        vp_rect.min.x * ppp,
                        vp_rect.min.y * ppp,
                        (vp_rect.width() * ppp).max(16.0),
                        (vp_rect.height() * ppp).max(16.0),
                    ],
                    params: ViewportRenderParams {
                        style: self.render_style,
                        shading: self.shading_mode,
                        dark_theme: self.dark_theme,
                        show_grid: self.show_grid_3d,
                        clip: self.clip_3d,
                        selected_node: self.selected_node_for_feature(),
                        overlay_lines,
                    },
                };
                ui.painter().add(egui_wgpu::Callback::new_paint_callback(vp_rect, cb));

                // 右上角交互式 3D ViewCube
                if let Some(preset) = draw_viewcube(ui, vp_rect, &mut self.camera_3d, p, en) {
                    self.camera_3d.animate_to_preset(preset, Some(&self.scene_3d.bounds));
                }

                // 左上角悬浮控制栏（外观预设 / 显示风格 / 测距 / XYZ 剖切 / 复位）
                let bar_origin = Pos2::new(vp_rect.min.x + 12.0, vp_rect.min.y + 12.0);
                egui::Area::new(egui::Id::new("zencad_3d_overlay_bar"))
                    .fixed_pos(bar_origin)
                    .show(ui.ctx(), |ui| {
                        ui.vertical(|ui| {
                            floating_bar_frame(p).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for mode in [ShadingMode::MetallicPbr, ShadingMode::EngineeringMatte, ShadingMode::ClayModel] {
                                        if toolbar_toggle(ui, p, self.shading_mode == mode, mode.label()).clicked() {
                                            self.shading_mode = mode;
                                        }
                                    }
                                    subtle_vsep(ui, p);
                                    for st in [RenderStyle::ShadedWithEdges, RenderStyle::Wireframe, RenderStyle::XRay] {
                                        if toolbar_toggle(ui, p, self.render_style == st, st.label()).clicked() {
                                            self.render_style = st;
                                        }
                                    }
                                    subtle_vsep(ui, p);
                                    if toolbar_toggle(ui, p, self.measure_mode_3d, if en { "Measure" } else { "测距" }).clicked() {
                                        self.measure_mode_3d = !self.measure_mode_3d;
                                        self.pick_a_3d = None;
                                    }
                                    if toolbar_toggle(ui, p, self.clip_3d.enabled, if en { "Section" } else { "剖切" }).clicked() {
                                        self.clip_3d.enabled = !self.clip_3d.enabled;
                                    }
                                    if toolbar_btn(ui, p, if self.camera_3d.projection == ProjectionMode::Perspective { "透视" } else { "正交" }, true).clicked() {
                                        self.camera_3d.projection = match self.camera_3d.projection {
                                            ProjectionMode::Perspective => ProjectionMode::Orthographic,
                                            ProjectionMode::Orthographic => ProjectionMode::Perspective,
                                        };
                                    }
                                    if toolbar_btn(ui, p, if en { "Fit" } else { "复位" }, true).clicked() {
                                        self.camera_3d.animate_to_preset(ViewPreset::Iso, Some(&self.scene_3d.bounds));
                                    }
                                });
                            });

                            if self.clip_3d.enabled {
                                ui.add_space(5.0);
                                floating_bar_frame(p).show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        for ax in [ClipAxis::X, ClipAxis::Y, ClipAxis::Z] {
                                            if toolbar_toggle(ui, p, self.clip_3d.axis == ax, ax.label()).clicked() {
                                                self.clip_3d.axis = ax;
                                            }
                                        }
                                        ui.add(egui::Slider::new(&mut self.clip_3d.ratio, 0.05..=0.95).show_value(false));
                                        ui.checkbox(&mut self.clip_3d.invert, "反向");
                                    });
                                });
                            }
                        });
                    });
            });
    }

    fn draw_about_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        if let Some(ref rx) = self.update_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_result = Some(res);
                self.update_checking = false;
                self.update_rx = None;
            }
        }
        if !self.show_about {
            return;
        }
        let mut open = self.show_about;
        egui::Window::new("关于 ZenCAD")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(380.0, 260.0))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        paint_brand_mark(ui, p, 34.0);
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new("ZenCAD v1.0.0").size(16.0).strong().color(p.text_primary));
                            ui.label(egui::RichText::new("旗舰轻量级完整 2D + 3D 创建与编辑 CAD").size(12.0).color(p.text_secondary));
                        });
                    });
                    ui.add_space(8.0);
                    kv_row(ui, p, "许可协议", "Apache-2.0");
                    kv_row(ui, p, "隐私策略", "完全本地离线 · 零后台联网");
                    kv_row(
                        ui,
                        p,
                        "3D B-Rep 内核",
                        if self.kernel_status.available { "OCCT 工业动态内核" } else { "纯 Rust 参数建模内核 (Lite)" },
                    );
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        if ui.add_enabled(!self.update_checking, egui::Button::new("检查 GitHub Releases 更新")).clicked() {
                            self.update_checking = true;
                            self.update_result = None;
                            let (tx, rx) = mpsc::channel();
                            self.update_rx = Some(rx);
                            std::thread::spawn(move || {
                                let _ = tx.send(check_latest_release(env!("CARGO_PKG_VERSION")));
                            });
                        }
                        if self.update_checking {
                            ui.label(egui::RichText::new("正在查询...").size(11.5).color(p.text_secondary));
                        }
                    });

                    if let Some(ref res) = self.update_result {
                        ui.add_space(6.0);
                        match res {
                            UpdateCheckResult::UpToDate { latest_tag } => {
                                let tag = latest_tag.as_deref().unwrap_or("v1.0.0");
                                ui.label(egui::RichText::new(format!("当前已是最新版本 ({tag})")).color(p.success));
                            }
                            UpdateCheckResult::Available(info) => {
                                ui.label(egui::RichText::new(format!("发现新版本 {}!", info.tag_name)).strong().color(p.accent_text));
                                if let Some(ref s) = info.summary {
                                    ui.label(egui::RichText::new(s).size(11.0).color(p.text_secondary));
                                }
                                ui.hyperlink_to("前往 GitHub Releases 下载", &info.html_url);
                            }
                            UpdateCheckResult::Failed(err) => {
                                ui.label(egui::RichText::new(err).size(11.5).color(p.warning));
                            }
                        }
                    }
                });
            });
        self.show_about = open;
    }

    fn draw_toast(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let Some((ref msg, ts)) = self.toast_msg else {
            return;
        };
        if ts.elapsed().as_secs_f32() > 3.8 {
            self.toast_msg = None;
            return;
        }
        egui::Area::new(egui::Id::new("zencad_toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -44.0))
            .interactable(false)
            .show(ctx, |ui| {
                floating_bar_frame(p).show(ui, |ui| {
                    ui.label(egui::RichText::new(msg).size(12.0).color(p.text_primary));
                });
            });
    }
}

impl eframe::App for ZenCadApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let dt = (now - self.last_frame_time).as_secs_f32().clamp(0.001, 0.1);
        self.last_frame_time = now;

        // 接收拖放文件
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect()
        });
        for path in dropped {
            self.open_any_file(&path);
        }

        if self.camera_3d.tick_animation(dt) {
            ctx.request_repaint();
        }
        self.handle_shortcuts(&ctx);

        let p = ThemePalette::for_mode(self.dark_theme);
        self.draw_top_bar(ui, &ctx, &p);

        match self.mode {
            WorkMode::Mode2D => self.draw_2d_workbench(ui, &p),
            WorkMode::Mode3D => self.draw_3d_workbench(ui, &p),
        }

        self.draw_about_modal(&ctx, &p);
        self.draw_toast(&ctx, &p);
    }
}
