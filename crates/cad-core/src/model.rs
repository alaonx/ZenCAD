use std::path::PathBuf;

use rstar::{AABB, RTree, RTreeObject};

/// 线型样式（对应 GPU Shader 中的虚线/点划线模式）
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinePattern {
    #[default]
    Solid = 0,
    Dashed = 1,
    Center = 2,
    DashDotDot = 3,
    Dotted = 4,
}

impl LinePattern {
    pub fn from_linetype_name(name: &str) -> Self {
        let up = name.to_ascii_uppercase();
        if up.contains("CENTER") || up.contains("AXIS") || up.contains("DASHDOT") {
            LinePattern::Center
        } else if up.contains("PHANTOM") || up.contains("DIVIDE") {
            LinePattern::DashDotDot
        } else if up.contains("DOT") && !up.contains("DASH") {
            LinePattern::Dotted
        } else if up.contains("DASH") || up.contains("HIDDEN") || up.contains("ISO02") {
            LinePattern::Dashed
        } else {
            LinePattern::Solid
        }
    }
}

/// 紧凑线段图元（用于 GPU Instancing、精确点选与矢量 PDF 导出）
#[derive(Debug, Clone, Copy)]
pub struct RenderSegment {
    pub p0: [f32; 2],
    pub p1: [f32; 2],
    pub color: [u8; 4],
    pub layer_idx: u16,
    pub pattern: LinePattern,
    pub is_aci7: bool,
    pub entity_idx: u32,
    /// 世界线宽（0.0 表示标准 1px 细线）
    pub width_world: f32,
}

/// 紧凑填充三角形顶点（每 3 个构成一个三角形）
#[derive(Debug, Clone, Copy)]
pub struct FillVertex {
    pub pos: [f32; 2],
    pub color: [u8; 4],
    pub layer_idx: u16,
    pub is_aci7: bool,
    pub entity_idx: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlignH {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlignV {
    Top,
    Middle,
    Bottom,
    #[default]
    Baseline,
}

/// 图纸中的可读文本图元（同时用于渲染、文字搜索和矢量 PDF 导出）
#[derive(Debug, Clone)]
pub struct CadTextItem {
    pub text: String,
    pub position: [f32; 2],
    pub height: f32,
    pub rotation: f32,
    pub width_factor: f32,
    pub align_h: TextAlignH,
    pub align_v: TextAlignV,
    pub color: [u8; 4],
    pub is_aci7: bool,
    pub layer_idx: u16,
    pub entity_idx: u32,
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
    /// 若已由 SHX 引擎展开为矢量笔画线段，设为 true（TTF 图集与 PDF 贝塞尔层跳过避免重影，但保留搜索与点选）
    pub rendered_as_strokes: bool,
}

/// 空间网格分块元数据（用于大施工图 GPU 视锥按块裁剪，放大查看局部不遍历屏外线段）
#[derive(Debug, Clone, Copy)]
pub struct SegmentChunk {
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
    pub start: u32,
    pub count: u32,
}

/// 当线段数超过阈值时，按 8×8 空间网格线性桶排序并生成紧凑分块列表（O(N)，零额外拷贝驻留）
pub fn build_segment_chunks(
    segments: &mut Vec<RenderSegment>,
    bounds_min: [f32; 2],
    bounds_max: [f32; 2],
) -> Vec<SegmentChunk> {
    if segments.is_empty() {
        return Vec::new();
    }
    if segments.len() <= 4096 {
        return vec![SegmentChunk {
            bounds_min,
            bounds_max,
            start: 0,
            count: segments.len() as u32,
        }];
    }

    const GRID: usize = 8;
    const BUCKETS: usize = GRID * GRID;
    let w = (bounds_max[0] - bounds_min[0]).max(1e-3);
    let h = (bounds_max[1] - bounds_min[1]).max(1e-3);
    let inv_w = (GRID as f32) / w;
    let inv_h = (GRID as f32) / h;

    let mut bucket_lists: Vec<Vec<RenderSegment>> = (0..BUCKETS).map(|_| Vec::new()).collect();
    for seg in segments.drain(..) {
        let mx = 0.5 * (seg.p0[0] + seg.p1[0]);
        let my = 0.5 * (seg.p0[1] + seg.p1[1]);
        let gx = (((mx - bounds_min[0]) * inv_w).floor() as isize).clamp(0, (GRID - 1) as isize) as usize;
        let gy = (((my - bounds_min[1]) * inv_h).floor() as isize).clamp(0, (GRID - 1) as isize) as usize;
        bucket_lists[gy * GRID + gx].push(seg);
    }

    let mut chunks = Vec::new();
    for bucket in bucket_lists {
        if bucket.is_empty() {
            continue;
        }
        let start = segments.len() as u32;
        let mut cmin = [f32::INFINITY, f32::INFINITY];
        let mut cmax = [f32::NEG_INFINITY, f32::NEG_INFINITY];
        for s in &bucket {
            cmin[0] = cmin[0].min(s.p0[0]).min(s.p1[0]);
            cmin[1] = cmin[1].min(s.p0[1]).min(s.p1[1]);
            cmax[0] = cmax[0].max(s.p0[0]).max(s.p1[0]);
            cmax[1] = cmax[1].max(s.p0[1]).max(s.p1[1]);
        }
        let count = bucket.len() as u32;
        segments.extend(bucket);
        chunks.push(SegmentChunk {
            bounds_min: cmin,
            bounds_max: cmax,
            start,
            count,
        });
    }
    chunks
}

/// 图纸图层定义
#[derive(Debug, Clone)]
pub struct LayerInfo {
    pub name: String,
    pub default_color: [u8; 4],
    pub is_aci7: bool,
    pub default_visible: bool,
    pub frozen: bool,
    pub linetype: String,
    pub entity_count: usize,
}

/// 实体类别（用于属性面板展示）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Line,
    Arc,
    Circle,
    Ellipse,
    Polyline,
    Spline,
    Hatch,
    Solid,
    Text,
    MText,
    Attribute,
    Dimension,
    Leader,
    Point,
    Other,
}

impl EntityKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            EntityKind::Line => "直线 (LINE)",
            EntityKind::Arc => "圆弧 (ARC)",
            EntityKind::Circle => "圆 (CIRCLE)",
            EntityKind::Ellipse => "椭圆 (ELLIPSE)",
            EntityKind::Polyline => "多段线 (POLYLINE)",
            EntityKind::Spline => "样条曲线 (SPLINE)",
            EntityKind::Hatch => "图案填充 (HATCH)",
            EntityKind::Solid => "实体填充 (SOLID)",
            EntityKind::Text => "单行文字 (TEXT)",
            EntityKind::MText => "多行文字 (MTEXT)",
            EntityKind::Attribute => "块属性 (ATTRIB)",
            EntityKind::Dimension => "尺寸标注 (DIMENSION)",
            EntityKind::Leader => "引线 (LEADER)",
            EntityKind::Point => "点 (POINT)",
            EntityKind::Other => "其他图元",
        }
    }
}

/// 精简实体元数据（点选查看图层与属性）
#[derive(Debug, Clone)]
pub struct EntityMeta {
    pub kind: EntityKind,
    pub layer_idx: u16,
    pub color: [u8; 4],
    pub is_aci7: bool,
    pub linetype: String,
    pub block_name: Option<String>,
    pub length: Option<f64>,
    pub area: Option<f64>,
    pub radius: Option<f64>,
    pub text_preview: Option<String>,
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
    pub seg_start: u32,
    pub seg_count: u32,
}

/// R-tree 点选索引条目
#[derive(Debug, Clone, Copy)]
pub struct SpatialItem {
    pub kind: SpatialItemKind,
    pub index: u32,
    pub entity_idx: u32,
    pub layer_idx: u16,
    pub min: [f32; 2],
    pub max: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialItemKind {
    Segment,
    Text,
    FillEntity,
}

impl RTreeObject for SpatialItem {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(self.min, self.max)
    }
}

/// 对象捕捉点类型（OSNAP）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapKind {
    Endpoint,
    Midpoint,
    Center,
    Quadrant,
}

impl SnapKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            SnapKind::Endpoint => "端点",
            SnapKind::Midpoint => "中点",
            SnapKind::Center => "圆心",
            SnapKind::Quadrant => "象限点",
        }
    }
}

/// R-tree 对象捕捉条目
#[derive(Debug, Clone, Copy)]
pub struct SpatialSnap {
    pub pos: [f32; 2],
    pub kind: SnapKind,
    pub layer_idx: u16,
}

impl RTreeObject for SpatialSnap {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_point(self.pos)
    }
}

/// 图纸空间（Layout）中的模型空间视口
#[derive(Debug, Clone)]
pub struct PaperViewport {
    pub id: i16,
    /// PaperSpace 中视口中心（相对 PaperSpace origin）
    pub center: [f32; 2],
    pub width: f32,
    pub height: f32,
    /// ModelSpace 中视口所看的世界目标中心（绝对 f64）
    pub model_center: [f64; 2],
    /// ModelSpace 中视口可见高度（世界单位）
    pub view_height: f64,
    /// 视口旋转角（弧度）
    pub twist_angle: f64,
    /// 该视口独立冻结的图层索引
    pub frozen_layers: Vec<u16>,
}

/// 图纸单位（对应 DXF/DWG INSUNITS）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawingUnits {
    Unitless,
    Inches,
    Feet,
    #[default]
    Millimeters,
    Centimeters,
    Meters,
}

impl DrawingUnits {
    pub fn from_insunits(code: i16) -> Self {
        match code {
            1 => DrawingUnits::Inches,
            2 => DrawingUnits::Feet,
            4 => DrawingUnits::Millimeters,
            5 => DrawingUnits::Centimeters,
            6 => DrawingUnits::Meters,
            _ => DrawingUnits::Millimeters, // 工程图默认按 mm 展示，用户可在界面一键切换
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            DrawingUnits::Unitless => "u",
            DrawingUnits::Inches => "in",
            DrawingUnits::Feet => "ft",
            DrawingUnits::Millimeters => "mm",
            DrawingUnits::Centimeters => "cm",
            DrawingUnits::Meters => "m",
        }
    }

    /// 1 当前单位等于多少毫米
    pub fn to_mm_factor(self) -> f64 {
        match self {
            DrawingUnits::Unitless | DrawingUnits::Millimeters => 1.0,
            DrawingUnits::Centimeters => 10.0,
            DrawingUnits::Meters => 1000.0,
            DrawingUnits::Inches => 25.4,
            DrawingUnits::Feet => 304.8,
        }
    }
}

/// 单个 CAD 空间（Model 或任意 Layout）
#[derive(Debug)]
pub struct CadSpace {
    pub name: String,
    pub is_model: bool,
    /// 大坐标归零基准点：真实 CAD 坐标 = local_pos + origin
    pub origin: [f64; 2],
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
    pub paper_size: Option<[f32; 2]>,
    pub segments: Vec<RenderSegment>,
    pub segment_chunks: Vec<SegmentChunk>,
    pub fill_vertices: Vec<FillVertex>,
    pub texts: Vec<CadTextItem>,
    pub entities: Vec<EntityMeta>,
    pub viewports: Vec<PaperViewport>,
    pub rtree: RTree<SpatialItem>,
    pub snap_tree: RTree<SpatialSnap>,
}

impl CadSpace {
    pub fn size(&self) -> [f32; 2] {
        [
            (self.bounds_max[0] - self.bounds_min[0]).max(1.0),
            (self.bounds_max[1] - self.bounds_min[1]).max(1.0),
        ]
    }

    pub fn local_to_world(&self, p: [f32; 2]) -> [f64; 2] {
        [p[0] as f64 + self.origin[0], p[1] as f64 + self.origin[1]]
    }
}

/// 一张解析完成的只读图纸资产（原始 AST 已释放）
#[derive(Debug)]
pub struct DrawingAsset {
    pub name: String,
    pub path: Option<PathBuf>,
    pub version: String,
    pub units: DrawingUnits,
    pub layers: Vec<LayerInfo>,
    /// spaces[0] 为 Model，后续为各个 Layout
    pub spaces: Vec<CadSpace>,
    pub load_ms: f64,
    pub diagnostics_count: usize,
    pub is_diff: bool,
}
