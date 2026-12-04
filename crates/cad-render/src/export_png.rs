use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

use cad_core::DrawingAsset;
use thiserror::Error;

use crate::gpu::{BoardDrawRequest, CadRenderer, ViewportDrawSubpass};

#[derive(Debug, Error)]
pub enum PngExportError {
    #[error("无效的导出空间索引")]
    InvalidSpace,
    #[error("无可用的 GPU 适配器用于离屏渲染")]
    NoGpuAdapter,
    #[error("GPU 设备请求失败: {0}")]
    DeviceError(String),
    #[error("写入 PNG 文件失败: {0}")]
    IoError(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportStyle {
    DarkColor,
    WhiteColor,
    WhiteMonochrome,
    TransparentColor,
}

#[derive(Debug, Clone, Copy)]
pub struct PngExportOptions {
    /// 导出图片长边像素（例如 2400 或 3840）
    pub max_dimension_px: u32,
    pub style: ExportStyle,
    /// 可选裁剪区域（局部坐标 [min_x, min_y, max_x, max_y]）；None 表示整图范围
    pub region_local: Option<[f32; 4]>,
    pub margin_ratio: f32,
}

impl Default for PngExportOptions {
    fn default() -> Self {
        Self {
            max_dimension_px: 2400,
            style: ExportStyle::WhiteColor,
            region_local: None,
            margin_ratio: 0.04,
        }
    }
}

/// 离屏 GPU 渲染返回的纯内存 RGBA8 图像（零磁盘 IO，直接供系统剪贴板或 PNG 编码复用）
#[derive(Debug, Clone)]
pub struct RenderedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 复用同一套 wgpu 管线将单张图纸指定区域离屏渲染为 RGBA8 内存像素缓冲
pub fn render_space_to_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    asset: &Arc<DrawingAsset>,
    space_idx: usize,
    layer_visible: &[bool],
    options: &PngExportOptions,
    font: Option<Arc<ab_glyph::FontVec>>,
) -> Result<RenderedImage, PngExportError> {
    let space = asset.spaces.get(space_idx).ok_or(PngExportError::InvalidSpace)?;
    let [min_x, min_y, max_x, max_y] = options.region_local.unwrap_or([
        space.bounds_min[0],
        space.bounds_min[1],
        space.bounds_max[0],
        space.bounds_max[1],
    ]);
    let raw_w = (max_x - min_x).max(1e-3);
    let raw_h = (max_y - min_y).max(1e-3);
    let pad = raw_w.max(raw_h) * options.margin_ratio.clamp(0.0, 0.25);
    let world_w = raw_w + 2.0 * pad;
    let world_h = raw_h + 2.0 * pad;
    let cx = 0.5 * (min_x + max_x);
    let cy = 0.5 * (min_y + max_y);

    let max_dim = options.max_dimension_px.clamp(128, 8192);
    let (img_w, img_h) = if world_w >= world_h {
        let h = ((max_dim as f32) * (world_h / world_w)).round().max(32.0) as u32;
        (max_dim, h)
    } else {
        let w = ((max_dim as f32) * (world_w / world_h)).round().max(32.0) as u32;
        (w, max_dim)
    };

    let scale = (img_w as f32 / world_w).min(img_h as f32 / world_h);
    let half_w = img_w as f32 * 0.5;
    let half_h = img_h as f32 * 0.5;

    let row0 = [scale, 0.0, half_w - scale * cx, 0.0];
    let row1 = [0.0, -scale, half_h + scale * cy, 0.0];

    let vis_u32: Vec<u32> = layer_visible.iter().map(|&v| u32::from(v)).collect();

    let mut vp_subs = Vec::new();
    if !space.is_model && !space.viewports.is_empty() {
        let model_origin = asset.spaces[0].origin;
        for vp in &space.viewports {
            let x0 = (row0[0] * (vp.center[0] - vp.width * 0.5) + row0[2]).clamp(0.0, img_w as f32);
            let x1 = (row0[0] * (vp.center[0] + vp.width * 0.5) + row0[2]).clamp(0.0, img_w as f32);
            let y_top = (row1[1] * (vp.center[1] + vp.height * 0.5) + row1[2]).clamp(0.0, img_h as f32);
            let y_bot = (row1[1] * (vp.center[1] - vp.height * 0.5) + row1[2]).clamp(0.0, img_h as f32);
            let cw = (x1 - x0).max(0.0).round() as u32;
            let ch = (y_bot - y_top).max(0.0).round() as u32;
            if cw == 0 || ch == 0 {
                continue;
            }

            let vp_scale = (vp.height * scale) / (vp.view_height.max(1e-6) as f32);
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

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut offscreen_renderer = CadRenderer::new(device, queue, format, font);
    offscreen_renderer.upload_doc(device, queue, 1, asset);

    let (clear_color, dark_bg, monochrome) = match options.style {
        ExportStyle::DarkColor => (
            wgpu::Color { r: 0.08, g: 0.09, b: 0.11, a: 1.0 },
            true,
            false,
        ),
        ExportStyle::WhiteColor => (wgpu::Color::WHITE, false, false),
        ExportStyle::WhiteMonochrome => (wgpu::Color::WHITE, false, true),
        ExportStyle::TransparentColor => (wgpu::Color::TRANSPARENT, false, false),
    };

    let req = BoardDrawRequest {
        doc_id: 1,
        space_idx,
        world_to_px_row0: row0,
        world_to_px_row1: row1,
        world_to_px_scale: scale,
        clip_rect_px: [0, 0, img_w, img_h],
        layer_visible: vis_u32,
        highlight_entity: None,
        highlight_layer: None,
        dark_bg,
        monochrome,
        min_line_px: (max_dim as f32 / 1400.0).clamp(1.2, 3.0),
        viewports: vp_subs,
    };
    offscreen_renderer.prepare_frame(device, None, [img_w, img_h], &[req]);

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("cad_png_export_tex"),
        size: wgpu::Extent3d {
            width: img_w,
            height: img_h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    let unpadded_bpr = img_w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = ((unpadded_bpr + align - 1) / align) * align;
    let staging_size = (padded_bpr as u64) * (img_h as u64);

    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cad_png_readback_buf"),
        size: staging_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("cad_png_export_enc"),
    });
    {
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cad_png_export_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        offscreen_renderer.paint(&mut rpass, [img_w, img_h]);
    }

    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(img_h),
            },
        },
        wgpu::Extent3d {
            width: img_w,
            height: img_h,
            depth_or_array_layers: 1,
        },
    );

    queue.submit(Some(encoder.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .map_err(|e| PngExportError::DeviceError(e.to_string()))?
        .map_err(|e| PngExportError::DeviceError(e.to_string()))?;

    let mapped = slice.get_mapped_range();
    let mut pixels = Vec::with_capacity((unpadded_bpr * img_h) as usize);
    for row in 0..img_h {
        let start = (row * padded_bpr) as usize;
        pixels.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
    }
    drop(mapped);
    staging.unmap();

    Ok(RenderedImage {
        width: img_w,
        height: img_h,
        rgba: pixels,
    })
}

/// 复用同一套 wgpu 管线将单张图纸指定空间离屏渲染并保存为高清 PNG
pub fn export_space_to_png(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    asset: &Arc<DrawingAsset>,
    space_idx: usize,
    layer_visible: &[bool],
    options: &PngExportOptions,
    font: Option<Arc<ab_glyph::FontVec>>,
    output_path: &Path,
) -> Result<[u32; 2], PngExportError> {
    let img = render_space_to_rgba(device, queue, asset, space_idx, layer_visible, options, font)?;
    let file = File::create(output_path).map_err(|e| PngExportError::IoError(e.to_string()))?;
    let mut png_enc = png::Encoder::new(BufWriter::new(file), img.width, img.height);
    png_enc.set_color(png::ColorType::Rgba);
    png_enc.set_depth(png::BitDepth::Eight);
    let mut writer = png_enc
        .write_header()
        .map_err(|e| PngExportError::IoError(e.to_string()))?;
    writer
        .write_image_data(&img.rgba)
        .map_err(|e| PngExportError::IoError(e.to_string()))?;

    Ok([img.width, img.height])
}

/// 无需窗口上下文的无头离屏 PNG 导出（用于 CLI 批量导出与自动化渲染视觉验证）
pub fn export_space_to_png_headless(
    asset: &Arc<DrawingAsset>,
    space_idx: usize,
    layer_visible: &[bool],
    options: &PngExportOptions,
    font: Option<Arc<ab_glyph::FontVec>>,
    output_path: &Path,
) -> Result<[u32; 2], PngExportError> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .map_err(|_| PngExportError::NoGpuAdapter)?;

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("cad_headless_export_device"),
        ..Default::default()
    }))
    .map_err(|e| PngExportError::DeviceError(e.to_string()))?;

    export_space_to_png(
        &device,
        &queue,
        asset,
        space_idx,
        layer_visible,
        options,
        font,
        output_path,
    )
}
