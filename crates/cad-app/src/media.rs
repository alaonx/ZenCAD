//! 零外部 DLL 的图片与系统原生 PDF 解码模块。
//!
//! - 图片（PNG / JPG / JPEG / WebP / BMP）：复用工作区已有的 `image` crate 解码，支持内容嗅探与超大分辨率保护；
//! - PDF：
//!   - Windows 10/11 原生调用系统内置 `Windows.Data.Pdf.PdfDocument`（0 外部 DLL）；
//!   - macOS 原生调用系统内置 `CoreGraphics (CGPDFDocument)`（0 外部 crate / DLL）；
//!   - 多页 PDF 默认先渲染第 1 页并读取全部页码与尺寸，翻页时按需异步渲染缓存。

use std::path::{Path, PathBuf};
use std::time::Instant;

/// 常规图片上传纹理前的最大单边像素限制（防止超巨幅照片爆显存）
const MAX_IMAGE_DIM_PX: u32 = 4096;
/// PDF 单页高清渲染的目标长边像素（A3 工程图约 200+ DPI，标注文字清晰锐利）
const PDF_TARGET_LONG_EDGE_PX: u32 = 2400;
const PDF_MAX_DIM_PX: u32 = 3200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterKind {
    Image,
    Pdf,
}

#[derive(Debug, Clone)]
pub struct RasterPageData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 单个图片或 PDF 文档的元数据（附带首页已渲染像素，其余 PDF 页按需懒渲染）
#[derive(Debug, Clone)]
pub struct RasterAsset {
    pub kind: RasterKind,
    /// 简短格式徽章（如 "PNG" / "JPG" / "WEBP" / "BMP" / "PDF"）
    pub format_badge: String,
    pub name: String,
    pub path: Option<PathBuf>,
    /// 每一页的逻辑宽高（图片为原始像素宽高，PDF 为页面点尺寸）
    pub page_sizes: Vec<[f32; 2]>,
    pub load_ms: f64,
}

impl RasterAsset {
    pub fn page_count(&self) -> usize {
        self.page_sizes.len().max(1)
    }

    pub fn page_size(&self, page_idx: usize) -> [f32; 2] {
        self.page_sizes
            .get(page_idx)
            .copied()
            .or_else(|| self.page_sizes.first().copied())
            .unwrap_or([800.0, 600.0])
    }
}

pub fn is_cad_extension(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("dwg") || ext.eq_ignore_ascii_case("dxf")
}

pub fn is_pdf_extension(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("pdf")
}

pub fn is_image_extension(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("png")
        || ext.eq_ignore_ascii_case("jpg")
        || ext.eq_ignore_ascii_case("jpeg")
        || ext.eq_ignore_ascii_case("webp")
        || ext.eq_ignore_ascii_case("bmp")
}

pub fn is_supported_board_file(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| is_cad_extension(ext) || is_pdf_extension(ext) || is_image_extension(ext))
}

/// 加载并解码常见图片文件（支持内容格式自动嗅探与超大图等比限幅）
pub fn load_image_file(path: &Path) -> Result<(RasterAsset, RasterPageData), String> {
    let start = Instant::now();
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("打开图片失败: {}", e))?
        .with_guessed_format()
        .map_err(|e| format!("识别图片格式失败: {}", e))?;

    let badge = reader
        .format()
        .map(|fmt| match fmt {
            image::ImageFormat::Png => "PNG",
            image::ImageFormat::Jpeg => "JPG",
            image::ImageFormat::WebP => "WEBP",
            image::ImageFormat::Bmp => "BMP",
            _ => "IMG",
        })
        .unwrap_or_else(|| {
            path.extension()
                .and_then(|s| s.to_str())
                .map(|e| {
                    if e.eq_ignore_ascii_case("png") {
                        "PNG"
                    } else if e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg") {
                        "JPG"
                    } else if e.eq_ignore_ascii_case("webp") {
                        "WEBP"
                    } else if e.eq_ignore_ascii_case("bmp") {
                        "BMP"
                    } else {
                        "IMG"
                    }
                })
                .unwrap_or("IMG")
        })
        .to_string();

    let mut img = reader
        .decode()
        .map_err(|e| format!("解码图片失败: {}", e))?;

    let orig_w = img.width().max(1);
    let orig_h = img.height().max(1);
    if orig_w > MAX_IMAGE_DIM_PX || orig_h > MAX_IMAGE_DIM_PX {
        img = img.resize(
            MAX_IMAGE_DIM_PX,
            MAX_IMAGE_DIM_PX,
            image::imageops::FilterType::Triangle,
        );
    }

    let rgba_img = img.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .to_string();

    let asset = RasterAsset {
        kind: RasterKind::Image,
        format_badge: badge,
        name,
        path: Some(path.to_path_buf()),
        page_sizes: vec![[orig_w as f32, orig_h as f32]],
        load_ms: start.elapsed().as_secs_f64() * 1000.0,
    };
    let page = RasterPageData {
        width: w,
        height: h,
        rgba: rgba_img.into_raw(),
    };
    Ok((asset, page))
}

/// 加载 PDF 文档元数据并立即高清渲染指定初始页（默认第 0 页）
pub fn load_pdf_file(path: &Path, initial_page: usize) -> Result<(RasterAsset, usize, RasterPageData), String> {
    let start = Instant::now();
    let (page_sizes, actual_page, page_data) = load_pdf_native(path, initial_page)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("document.pdf")
        .to_string();
    let asset = RasterAsset {
        kind: RasterKind::Pdf,
        format_badge: "PDF".to_string(),
        name,
        path: Some(path.to_path_buf()),
        page_sizes,
        load_ms: start.elapsed().as_secs_f64() * 1000.0,
    };
    Ok((asset, actual_page, page_data))
}

/// 按需渲染多页 PDF 的指定页面（0-based）
pub fn render_pdf_page(path: &Path, page_idx: usize) -> Result<RasterPageData, String> {
    render_pdf_page_native(path, page_idx)
}

fn compute_pdf_render_dims(page_w: f64, page_h: f64) -> (u32, u32) {
    let pw = page_w.abs().max(1.0);
    let ph = page_h.abs().max(1.0);
    let long_edge = pw.max(ph);
    let scale = (PDF_TARGET_LONG_EDGE_PX as f64 / long_edge).clamp(0.25, 6.0);
    let mut w = (pw * scale).round() as u32;
    let mut h = (ph * scale).round() as u32;
    if w > PDF_MAX_DIM_PX || h > PDF_MAX_DIM_PX {
        let down = PDF_MAX_DIM_PX as f64 / (w.max(h) as f64);
        w = ((w as f64) * down).round() as u32;
        h = ((h as f64) * down).round() as u32;
    }
    (w.max(16), h.max(16))
}

// ───────────────────── Windows 原生 PDF 引擎 (Windows.Data.Pdf) ─────────────────────

#[cfg(target_os = "windows")]
fn winrt_canonical_path(path: &Path) -> Result<String, String> {
    let abs = std::fs::canonicalize(path).map_err(|e| format!("无法定位 PDF 文件: {}", e))?;
    let s = abs.to_string_lossy();
    // StorageFile::GetFileFromPathAsync 不接受 \\?\ 扩展前缀，去掉标准盘符前缀；UNC 路径转为 \\server\share
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        Ok(format!(r"\\{}", unc))
    } else if let Some(plain) = s.strip_prefix(r"\\?\") {
        Ok(plain.to_string())
    } else {
        Ok(s.into_owned())
    }
}

#[cfg(target_os = "windows")]
fn ensure_com_initialized() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

#[cfg(target_os = "windows")]
fn render_winrt_pdf_page(
    doc: &windows::Data::Pdf::PdfDocument,
    page_idx: u32,
) -> Result<RasterPageData, String> {
    use windows::Data::Pdf::PdfPageRenderOptions;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};

    let page = doc
        .GetPage(page_idx)
        .map_err(|e| format!("读取 PDF 第 {} 页失败: {}", page_idx + 1, e))?;
    let sz = page
        .Size()
        .map_err(|e| format!("读取 PDF 页面尺寸失败: {}", e))?;
    let (target_w, target_h) = compute_pdf_render_dims(sz.Width as f64, sz.Height as f64);

    let opts = PdfPageRenderOptions::new()
        .map_err(|e| format!("初始化 PDF 渲染选项失败: {}", e))?;
    opts.SetDestinationWidth(target_w)
        .map_err(|e| format!("设置 PDF 渲染宽度失败: {}", e))?;
    opts.SetDestinationHeight(target_h)
        .map_err(|e| format!("设置 PDF 渲染高度失败: {}", e))?;

    let stream = InMemoryRandomAccessStream::new()
        .map_err(|e| format!("创建内存渲染流失败: {}", e))?;
    page.RenderWithOptionsToStreamAsync(&stream, &opts)
        .map_err(|e| format!("启动 PDF 渲染失败: {}", e))?
        .join()
        .map_err(|e| format!("渲染 PDF 页面失败: {}", e))?;

    let size = stream
        .Size()
        .map_err(|e| format!("获取渲染流大小失败: {}", e))? as usize;
    if size == 0 {
        return Err("PDF 页面渲染输出为空".to_string());
    }
    let input = stream
        .GetInputStreamAt(0)
        .map_err(|e| format!("读取渲染流失败: {}", e))?;
    let reader = DataReader::CreateDataReader(&input)
        .map_err(|e| format!("创建流读取器失败: {}", e))?;
    reader
        .LoadAsync(size as u32)
        .map_err(|e| format!("加载渲染数据失败: {}", e))?
        .join()
        .map_err(|e| format!("等待渲染数据失败: {}", e))?;

    let mut png_bytes = vec![0u8; size];
    reader
        .ReadBytes(&mut png_bytes)
        .map_err(|e| format!("复制渲染数据失败: {}", e))?;

    let (w, h, rgba) = cad_render::decode_png_rgba(&png_bytes)
        .ok_or_else(|| "解码系统 PDF 渲染图像失败".to_string())?;
    Ok(RasterPageData {
        width: w,
        height: h,
        rgba,
    })
}

#[cfg(target_os = "windows")]
fn open_winrt_pdf_doc(path: &Path) -> Result<windows::Data::Pdf::PdfDocument, String> {
    use windows::core::HSTRING;
    use windows::Data::Pdf::PdfDocument;
    use windows::Storage::StorageFile;

    ensure_com_initialized();
    let clean_path = winrt_canonical_path(path)?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(&clean_path))
        .map_err(|e| format!("打开 PDF 文件句柄失败: {}", e))?
        .join()
        .map_err(|e| format!("读取 PDF 文件失败: {}", e))?;
    PdfDocument::LoadFromFileAsync(&file)
        .map_err(|e| format!("解析 PDF 文档失败: {}", e))?
        .join()
        .map_err(|e| format!("无法打开此 PDF（可能已加密或损坏）: {}", e))
}

#[cfg(target_os = "windows")]
fn load_pdf_native(
    path: &Path,
    initial_page: usize,
) -> Result<(Vec<[f32; 2]>, usize, RasterPageData), String> {
    let doc = open_winrt_pdf_doc(path)?;
    let page_count = doc
        .PageCount()
        .map_err(|e| format!("获取 PDF 页数失败: {}", e))? as usize;
    if page_count == 0 {
        return Err("PDF 文档不包含任何页面".to_string());
    }

    let mut page_sizes = Vec::with_capacity(page_count);
    for i in 0..page_count {
        if let Ok(p) = doc.GetPage(i as u32) {
            if let Ok(sz) = p.Size() {
                page_sizes.push([sz.Width.max(1.0), sz.Height.max(1.0)]);
                continue;
            }
        }
        page_sizes.push([842.0, 595.0]);
    }

    let target_page = initial_page.min(page_count - 1);
    let data = render_winrt_pdf_page(&doc, target_page as u32)?;
    Ok((page_sizes, target_page, data))
}

#[cfg(target_os = "windows")]
fn render_pdf_page_native(path: &Path, page_idx: usize) -> Result<RasterPageData, String> {
    let doc = open_winrt_pdf_doc(path)?;
    let page_count = doc
        .PageCount()
        .map_err(|e| format!("获取 PDF 页数失败: {}", e))? as usize;
    if page_idx >= page_count {
        return Err(format!("页码超出范围 ({}/{})", page_idx + 1, page_count));
    }
    render_winrt_pdf_page(&doc, page_idx as u32)
}

// ───────────────────── macOS 原生 PDF 引擎 (CoreGraphics CGPDFDocument) ─────────────────────

#[cfg(target_os = "macos")]
mod mac_pdf {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::{compute_pdf_render_dims, RasterPageData};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGAffineTransform {
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        tx: f64,
        ty: f64,
    }

    const K_CGPDF_CROP_BOX: i32 = 1;
    // kCGImageAlphaPremultipliedLast (1) | kCGBitmapByteOrder32Big (4 << 12) => RGBA8
    const BITMAP_INFO_RGBA: u32 = 1 | (4 << 12);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            buf_len: isize,
            is_directory: bool,
        ) -> *mut c_void;
        fn CFRelease(cf: *mut c_void);
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPDFDocumentCreateWithURL(url: *mut c_void) -> *mut c_void;
        fn CGPDFDocumentRelease(doc: *mut c_void);
        fn CGPDFDocumentGetNumberOfPages(doc: *mut c_void) -> usize;
        fn CGPDFDocumentGetPage(doc: *mut c_void, page_number: usize) -> *mut c_void;
        fn CGPDFPageGetBoxRect(page: *mut c_void, box_type: i32) -> CGRect;
        fn CGPDFPageGetRotationAngle(page: *mut c_void) -> i32;
        fn CGPDFPageGetDrawingTransform(
            page: *mut c_void,
            box_type: i32,
            rect: CGRect,
            rotate: i32,
            preserve_aspect_ratio: bool,
        ) -> CGAffineTransform;
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextSetRGBFillColor(ctx: *mut c_void, r: f64, g: f64, b: f64, a: f64);
        fn CGContextFillRect(ctx: *mut c_void, rect: CGRect);
        fn CGContextConcatCTM(ctx: *mut c_void, transform: CGAffineTransform);
        fn CGContextSetInterpolationQuality(ctx: *mut c_void, quality: i32);
        fn CGContextDrawPDFPage(ctx: *mut c_void, page: *mut c_void);
        fn CGContextRelease(ctx: *mut c_void);
    }

    struct PdfDocGuard(*mut c_void);
    impl Drop for PdfDocGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CGPDFDocumentRelease(self.0) };
            }
        }
    }

    fn open_doc(path: &Path) -> Result<PdfDocGuard, String> {
        let bytes = path.as_os_str().as_bytes();
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                false,
            );
            if url.is_null() {
                return Err("创建 PDF 文件 URL 失败".to_string());
            }
            let doc = CGPDFDocumentCreateWithURL(url);
            CFRelease(url);
            if doc.is_null() {
                return Err("无法打开此 PDF 文档".to_string());
            }
            Ok(PdfDocGuard(doc))
        }
    }

    fn effective_page_size(page: *mut c_void) -> [f32; 2] {
        unsafe {
            let r = CGPDFPageGetBoxRect(page, K_CGPDF_CROP_BOX);
            let rot = CGPDFPageGetRotationAngle(page).rem_euclid(360);
            if rot == 90 || rot == 270 {
                [r.size.height.abs().max(1.0) as f32, r.size.width.abs().max(1.0) as f32]
            } else {
                [r.size.width.abs().max(1.0) as f32, r.size.height.abs().max(1.0) as f32]
            }
        }
    }

    fn render_page(doc: *mut c_void, page_idx: usize) -> Result<RasterPageData, String> {
        unsafe {
            // CoreGraphics 页码从 1 开始
            let page = CGPDFDocumentGetPage(doc, page_idx + 1);
            if page.is_null() {
                return Err(format!("读取 PDF 第 {} 页失败", page_idx + 1));
            }
            let sz = effective_page_size(page);
            let (w, h) = compute_pdf_render_dims(sz[0] as f64, sz[1] as f64);
            let bytes_per_row = (w as usize) * 4;
            let mut rgba = vec![255u8; bytes_per_row * (h as usize)];

            let cs = CGColorSpaceCreateDeviceRGB();
            if cs.is_null() {
                return Err("创建色彩空间失败".to_string());
            }
            let ctx = CGBitmapContextCreate(
                rgba.as_mut_ptr().cast::<c_void>(),
                w as usize,
                h as usize,
                8,
                bytes_per_row,
                cs,
                BITMAP_INFO_RGBA,
            );
            CGColorSpaceRelease(cs);
            if ctx.is_null() {
                return Err("创建 PDF 位图上下文失败".to_string());
            }

            let dst_rect = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: w as f64,
                    height: h as f64,
                },
            };
            CGContextSetRGBFillColor(ctx, 1.0, 1.0, 1.0, 1.0);
            CGContextFillRect(ctx, dst_rect);
            CGContextSetInterpolationQuality(ctx, 3); // kCGInterpolationHigh
            let xform = CGPDFPageGetDrawingTransform(page, K_CGPDF_CROP_BOX, dst_rect, 0, true);
            CGContextConcatCTM(ctx, xform);
            CGContextDrawPDFPage(ctx, page);
            CGContextRelease(ctx);

            Ok(RasterPageData {
                width: w,
                height: h,
                rgba,
            })
        }
    }

    pub fn load(
        path: &Path,
        initial_page: usize,
    ) -> Result<(Vec<[f32; 2]>, usize, RasterPageData), String> {
        let doc = open_doc(path)?;
        let count = unsafe { CGPDFDocumentGetNumberOfPages(doc.0) };
        if count == 0 {
            return Err("PDF 文档不包含任何页面".to_string());
        }
        let mut sizes = Vec::with_capacity(count);
        for i in 0..count {
            let p = unsafe { CGPDFDocumentGetPage(doc.0, i + 1) };
            if p.is_null() {
                sizes.push([842.0, 595.0]);
            } else {
                sizes.push(effective_page_size(p));
            }
        }
        let target = initial_page.min(count - 1);
        let data = render_page(doc.0, target)?;
        Ok((sizes, target, data))
    }

    pub fn render(path: &Path, page_idx: usize) -> Result<RasterPageData, String> {
        let doc = open_doc(path)?;
        let count = unsafe { CGPDFDocumentGetNumberOfPages(doc.0) };
        if page_idx >= count {
            return Err(format!("页码超出范围 ({}/{})", page_idx + 1, count));
        }
        render_page(doc.0, page_idx)
    }
}

#[cfg(target_os = "macos")]
fn load_pdf_native(
    path: &Path,
    initial_page: usize,
) -> Result<(Vec<[f32; 2]>, usize, RasterPageData), String> {
    mac_pdf::load(path, initial_page)
}

#[cfg(target_os = "macos")]
fn render_pdf_page_native(path: &Path, page_idx: usize) -> Result<RasterPageData, String> {
    mac_pdf::render(path, page_idx)
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn load_pdf_native(
    _path: &Path,
    _initial_page: usize,
) -> Result<(Vec<[f32; 2]>, usize, RasterPageData), String> {
    Err("当前操作系统暂不支持系统原生 PDF 预览".to_string())
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn render_pdf_page_native(_path: &Path, _page_idx: usize) -> Result<RasterPageData, String> {
    Err("当前操作系统暂不支持系统原生 PDF 预览".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_supported_extensions() {
        assert!(is_supported_board_file(Path::new("a.dwg")));
        assert!(is_supported_board_file(Path::new("a.DXF")));
        assert!(is_supported_board_file(Path::new("a.pdf")));
        assert!(is_supported_board_file(Path::new("a.PNG")));
        assert!(is_supported_board_file(Path::new("a.jpg")));
        assert!(is_supported_board_file(Path::new("a.jpeg")));
        assert!(is_supported_board_file(Path::new("a.webp")));
        assert!(is_supported_board_file(Path::new("a.bmp")));
        assert!(!is_supported_board_file(Path::new("a.step")));
        assert!(!is_supported_board_file(Path::new("a.txt")));
    }

    #[test]
    fn test_load_png_asset() {
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/app_icon_64.png");
        let (asset, page) = load_image_file(&icon).expect("load png icon");
        assert_eq!(asset.kind, RasterKind::Image);
        assert_eq!(asset.format_badge, "PNG");
        assert_eq!(page.width, 64);
        assert_eq!(page.height, 64);
        assert_eq!(page.rgba.len(), 64 * 64 * 4);
    }

    #[test]
    fn test_native_pdf_render_roundtrip() {
        // 用内置 cad-export 生成一份极简真实 PDF 文件，再通过系统原生 PDF 引擎端到端渲染验证！
        let tmp_pdf = std::env::temp_dir().join("zencad_test_native_pdf_roundtrip.pdf");
        let raw_pdf = b"%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >> endobj\n\
4 0 obj << /Length 44 >> stream\n\
0 0 1 rg 20 20 160 60 re f\n\
endstream endobj\n\
xref\n0 5\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
0000000115 00000 n \n\
0000000198 00000 n \n\
trailer << /Size 5 /Root 1 0 R >>\n\
startxref\n291\n%%EOF\n";
        std::fs::write(&tmp_pdf, raw_pdf).expect("write test pdf");

        let res = load_pdf_file(&tmp_pdf, 0);
        let _ = std::fs::remove_file(&tmp_pdf);

        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let (asset, page_idx, page) = res.expect("native pdf load should succeed");
            assert_eq!(asset.kind, RasterKind::Pdf);
            assert_eq!(asset.page_count(), 1);
            assert_eq!(page_idx, 0);
            assert!(page.width > page.height, "200x100 landscape page");
            assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);
            // 验证中间位置渲染出了蓝色填充矩形（B > 200, R < 50），而非全白空白！
            let cx = (page.width / 2) as usize;
            let cy = (page.height / 2) as usize;
            let off = (cy * page.width as usize + cx) * 4;
            assert!(
                page.rgba[off + 2] > 180 && page.rgba[off] < 80,
                "center pixel should be blue, got {:?}",
                &page.rgba[off..off + 4]
            );
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            let _ = res;
        }
    }
}
