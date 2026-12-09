#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas2d;
mod project;
mod theme;
mod updater;
mod viewcube;

use std::path::PathBuf;
use std::sync::Arc;

use app::{LaunchConfig, WorkMode, ZenCadApp};
use eframe::egui;
use zencad_render::load_system_cjk_font_bytes;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app_icon_64.png");

fn load_app_icon() -> Option<egui::IconData> {
    let decoder = png::Decoder::new(std::io::Cursor::new(APP_ICON_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Some(egui::IconData {
        rgba: buf,
        width: info.width,
        height: info.height,
    })
}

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

fn main() -> eframe::Result<()> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = LaunchConfig::default();
    let mut initial_file: Option<PathBuf> = None;

    let mut i = 0;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--light" => cfg.dark_theme = false,
            "--dark" => cfg.dark_theme = true,
            "--en" => cfg.english = true,
            "--mode" if i + 1 < raw_args.len() => {
                i += 1;
                if raw_args[i].eq_ignore_ascii_case("3d") {
                    cfg.initial_mode = WorkMode::Mode3D;
                } else {
                    cfg.initial_mode = WorkMode::Mode2D;
                }
            }
            arg if !arg.starts_with("--") && initial_file.is_none() => {
                initial_file = Some(PathBuf::from(arg));
            }
            _ => {}
        }
        i += 1;
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ZenCAD — 旗舰轻量级 2D + 3D 创建与编辑 CAD")
        .with_inner_size([1380.0, 860.0])
        .with_min_inner_size([960.0, 620.0])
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
            theme::apply_zencad_theme(&cc.egui_ctx, cfg.dark_theme);
            Ok(Box::new(ZenCadApp::new(cc, initial_file, cfg)))
        }),
    )
}
