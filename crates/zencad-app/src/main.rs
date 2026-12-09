#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas2d;
mod project;
mod shell_ext;
mod single_instance;
mod theme;
mod updater;
mod viewcube;

use std::path::PathBuf;
use std::sync::Arc;

use app::{LaunchConfig, WorkMode, ZenCadApp};
use eframe::egui;
use single_instance::InstanceOutcome;
use zencad_render::load_system_cjk_font_bytes;

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app_icon_64.png");

/// 将内嵌 PNG 解码为标准 RGBA8 像素数据，同时供窗口图标与「关于」弹窗品牌头使用。
pub fn decode_png_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());

    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for px in buf.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for px in buf.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in &buf {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };

    Some((info.width, info.height, rgba))
}

fn load_app_icon() -> Option<egui::IconData> {
    let (width, height, rgba) = decode_png_rgba(APP_ICON_PNG)?;
    Some(egui::IconData {
        rgba,
        width,
        height,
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
    let silent = raw_args.iter().any(|a| a == "--silent");

    if raw_args.iter().any(|a| a == "--register-context-menu") {
        match shell_ext::register_context_menu() {
            Ok(exe) => {
                if !silent {
                    shell_ext::show_native_message_box(
                        "ZenCAD",
                        &format!(
                            "已成功注册 Windows 资源管理器右键菜单与「打开方式」（覆盖 13 种 2D/3D 格式）。\n\n程序路径：{exe}"
                        ),
                        false,
                    );
                }
                return Ok(());
            }
            Err(err) => {
                if !silent {
                    shell_ext::show_native_message_box(
                        "ZenCAD",
                        &format!("注册 Windows 右键菜单失败：{err}"),
                        true,
                    );
                }
                std::process::exit(1);
            }
        }
    }

    if raw_args.iter().any(|a| a == "--unregister-context-menu") {
        match shell_ext::unregister_context_menu() {
            Ok(()) => {
                if !silent {
                    shell_ext::show_native_message_box(
                        "ZenCAD",
                        "已成功卸载 ZenCAD 的 Windows 资源管理器右键菜单与「打开方式」集成。",
                        false,
                    );
                }
                return Ok(());
            }
            Err(err) => {
                if !silent {
                    shell_ext::show_native_message_box(
                        "ZenCAD",
                        &format!("卸载 Windows 右键菜单失败：{err}"),
                        true,
                    );
                }
                std::process::exit(1);
            }
        }
    }

    let mut cfg = LaunchConfig::default();
    let mut initial_paths: Vec<PathBuf> = Vec::new();

    let mut i = 0;
    while i < raw_args.len() {
        match raw_args[i].as_str() {
            "--light" => cfg.dark_theme = false,
            "--dark" => cfg.dark_theme = true,
            "--en" => cfg.english = true,
            "--about" => cfg.open_about = true,
            "--silent" => {}
            "--mode" if i + 1 < raw_args.len() => {
                i += 1;
                if raw_args[i].eq_ignore_ascii_case("3d") {
                    cfg.initial_mode = WorkMode::Mode3D;
                } else {
                    cfg.initial_mode = WorkMode::Mode2D;
                }
            }
            arg if !arg.starts_with("--") => {
                initial_paths.push(PathBuf::from(arg));
            }
            _ => {}
        }
        i += 1;
    }

    // 单实例合并：若已有运行中的 ZenCAD 窗口，直接转发新打开的文件路径并唤醒前置聚焦
    let instance_guard = match single_instance::acquire_or_forward(&initial_paths) {
        InstanceOutcome::ForwardedToExisting => return Ok(()),
        InstanceOutcome::Primary(guard) => guard,
    };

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
            let _ = shell_ext::sync_native_titlebar_theme(cfg.dark_theme);
            instance_guard.attach_egui_context(cc.egui_ctx.clone());
            Ok(Box::new(ZenCadApp::new(
                cc,
                initial_paths,
                cfg,
                instance_guard,
            )))
        }),
    )
}
