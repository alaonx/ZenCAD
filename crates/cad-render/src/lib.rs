pub mod export_png;
pub mod font;
pub mod gpu;

pub use ab_glyph::FontVec;
pub use export_png::{
    export_space_to_png, export_space_to_png_headless, render_space_to_rgba, ExportStyle,
    PngExportError, PngExportOptions, RenderedImage,
};
pub use font::{load_system_cjk_font, load_system_cjk_font_bytes};
pub use gpu::{BoardDrawRequest, CadRenderer, ViewportDrawSubpass};

/// 解码内置 RGBA8 PNG 图标（复用已有 png 依赖，供窗口标题栏/任务栏图标零增量加载）
pub fn decode_png_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    if info.color_type == png::ColorType::Rgba {
        Some((info.width, info.height, buf))
    } else {
        None
    }
}
