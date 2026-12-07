#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas;
mod media;
mod shell_ext;
mod single_instance;
mod theme;
mod updater;
mod workspace_io;

use std::path::PathBuf;
use std::sync::Arc;

use cad_render::{decode_png_rgba, load_system_cjk_font_bytes};
use eframe::egui;
use single_instance::InstanceOutcome;
use workspace_io::AppSettings;

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app_icon_64.png");

fn setup_cjk_fonts(ctx: &egui::Context) {
    if let Some(bytes) = load_system_cjk_font_bytes() {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "system_cjk".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            prop.insert(0, "system_cjk".to_owned());
        }
        if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            mono.push("system_cjk".to_owned());
        }
        ctx.set_fonts(fonts);
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    let (width, height, rgba) = decode_png_rgba(APP_ICON_PNG)?;
    Some(egui::IconData {
        rgba,
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.iter().any(|a| a == "--register-context-menu") {
        let _ = shell_ext::register_context_menu();
        return Ok(());
    }
    if raw_args.iter().any(|a| a == "--unregister-context-menu") {
        let _ = shell_ext::unregister_context_menu();
        return Ok(());
    }

    let mut settings = AppSettings::load();
    let mut theme_override: Option<bool> = None;
    let mut initial_paths: Vec<PathBuf> = Vec::new();
    for arg in raw_args {
        if arg == "--light" {
            theme_override = Some(false);
        } else if arg == "--dark" {
            theme_override = Some(true);
        } else {
            initial_paths.push(PathBuf::from(arg));
        }
    }
    if let Some(dark) = theme_override {
        settings.dark_theme = dark;
    }

    // 单实例检查：若已有运行中的画布窗口，直接把路径转发过去并秒退，避免多选右键弹出多个窗口
    let instance_guard = match single_instance::acquire_or_forward(&initial_paths) {
        InstanceOutcome::ForwardedToExisting => return Ok(()),
        InstanceOutcome::Primary(guard) => guard,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ZenCAD — 极简 2D CAD 画布查看器")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([840.0, 560.0])
        .with_drag_and_drop(true);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    eframe::run_native(
        "ZenCAD",
        native_options,
        Box::new(move |cc| {
            setup_cjk_fonts(&cc.egui_ctx);
            app::apply_theme(&cc.egui_ctx, settings.dark_theme);
            instance_guard.attach_egui_context(cc.egui_ctx.clone());
            Ok(Box::new(app::CadViewerApp::new(
                cc,
                initial_paths,
                settings,
                instance_guard,
            )))
        }),
    )
}
