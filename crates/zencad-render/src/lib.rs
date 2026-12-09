//! ZenCAD 渲染核心（4×MSAA PBR 3D 视口 + 轨道相机 + 跨平台系统 CJK 字体加载）。

pub mod camera;
pub mod font;
pub mod gpu;

pub use camera::{OrbitCamera, ProjectionMode, ViewPreset};
pub use font::{load_system_cjk_font, load_system_cjk_font_bytes};
pub use gpu::{
    ClipAxis, ClipConfig, MSAA_SAMPLES, RenderStyle, ShadingMode, ViewportRenderParams,
    ZenCad3dRenderer,
};
