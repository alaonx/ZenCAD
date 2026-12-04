use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cad_core::{CadSpace, DrawingAsset, SegmentChunk};
use wgpu::util::DeviceExt;

use crate::font::{GlyphAtlas, GpuTextQuad, ATLAS_SIZE};

/// 画板拉远且图元数超过阈值时自动启用 LOD 缩略图缓存
const LOD_MIN_SEGMENTS: u32 = 6000;
const LOD_MAX_SCREEN_PX: f32 = 340.0;
const LOD_TEX_MAX_DIM: u32 = 512;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ViewUniform {
    pub world_to_px_row0: [f32; 4],
    pub world_to_px_row1: [f32; 4],
    /// [viewport_w_px, viewport_h_px, world_to_px_scale, bg_is_dark(1.0/0.0)]
    pub viewport_and_scale: [f32; 4],
    /// [monochrome, highlight_entity_idx, pass_mode(0=normal,1=highlight), min_line_px_x2]
    pub render_flags: [u32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LodUniform {
    rect_px: [f32; 4],
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuSegment {
    p0: [f32; 2],
    p1: [f32; 2],
    color_rgba: u32,
    layer_and_flags: u32,
    entity_idx: u32,
    width_world: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuFillVertex {
    pos: [f32; 2],
    color_rgba: u32,
    layer_and_flags: u32,
    entity_idx: u32,
    _pad: u32,
}

/// 单空间在 GPU 中的只读几何资源（附带空间分块元数据用于视锥裁剪）
pub struct SpaceGpuBuffers {
    segment_bind_group: Option<wgpu::BindGroup>,
    segment_count: u32,
    chunks: Vec<SegmentChunk>,
    bounds_min: [f32; 2],
    bounds_max: [f32; 2],
    fill_buffer: Option<wgpu::Buffer>,
    fill_vertex_count: u32,
    text_bind_group: Option<wgpu::BindGroup>,
    text_quad_count: u32,
}

/// 一张完整图纸在 GPU 中的只读几何资源集合
pub struct DrawingGpuAsset {
    pub spaces: Vec<SpaceGpuBuffers>,
}

struct LodCacheEntry {
    key_hash: u64,
    texture: wgpu::Texture,
    bounds_min: [f32; 2],
    bounds_max: [f32; 2],
}

/// 单次画板绘制请求
#[derive(Debug, Clone)]
pub struct BoardDrawRequest {
    pub doc_id: u64,
    pub space_idx: usize,
    pub world_to_px_row0: [f32; 4],
    pub world_to_px_row1: [f32; 4],
    pub world_to_px_scale: f32,
    /// 裁剪区域（物理像素坐标 [x, y, w, h]）
    pub clip_rect_px: [u32; 4],
    pub layer_visible: Vec<u32>,
    pub highlight_entity: Option<u32>,
    pub highlight_layer: Option<u16>,
    pub dark_bg: bool,
    pub monochrome: bool,
    pub min_line_px: f32,
    /// 若该空间为 Layout，携带用于零复制裁剪重绘 ModelSpace 的视口列表
    pub viewports: Vec<ViewportDrawSubpass>,
}

#[derive(Debug, Clone)]
pub struct ViewportDrawSubpass {
    pub clip_rect_px: [u32; 4],
    pub model_to_px_row0: [f32; 4],
    pub model_to_px_row1: [f32; 4],
    pub model_to_px_scale: f32,
    pub layer_visible: Vec<u32>,
}

enum PreparedItem {
    Vector {
        doc_id: u64,
        space_idx: usize,
        clip_rect_px: [u32; 4],
        visible_local_rect: Option<[f32; 4]>,
        view_bind_group: wgpu::BindGroup,
        highlight_bind_group: Option<wgpu::BindGroup>,
    },
    LodQuad {
        clip_rect_px: [u32; 4],
        lod_bind_group: wgpu::BindGroup,
    },
}

/// 核心 2D CAD GPU 渲染器（支持空间分块裁剪、画板级 LOD 缓存、离屏高清截图与 PNG 导出）
pub struct CadRenderer {
    pub target_format: wgpu::TextureFormat,
    line_pipeline: wgpu::RenderPipeline,
    fill_pipeline: wgpu::RenderPipeline,
    text_pipeline: wgpu::RenderPipeline,
    lod_pipeline: wgpu::RenderPipeline,
    view_bgl: wgpu::BindGroupLayout,
    storage_bgl: wgpu::BindGroupLayout,
    lod_bgl: wgpu::BindGroupLayout,
    lod_sampler: wgpu::Sampler,
    atlas_texture: wgpu::Texture,
    atlas_bind_group: wgpu::BindGroup,
    atlas: GlyphAtlas,
    docs: HashMap<u64, DrawingGpuAsset>,
    lod_cache: HashMap<(u64, usize), LodCacheEntry>,
    prepared: Vec<PreparedItem>,
}

impl CadRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        font: Option<Arc<ab_glyph::FontVec>>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cad_2d_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });
        let text_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cad_text_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders_text.wgsl").into()),
        });
        let lod_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cad_lod_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders_lod.wgsl").into()),
        });

        let view_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cad_view_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let storage_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cad_storage_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let atlas_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cad_atlas_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let lod_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cad_lod_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let color_targets = [Some(wgpu::ColorTargetState {
            format: target_format,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let line_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cad_line_pl"),
            bind_group_layouts: &[Some(&view_bgl), Some(&storage_bgl)],
            immediate_size: 0,
        });
        let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cad_line_pipeline"),
            layout: Some(&line_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_line"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_line"),
                targets: &color_targets,
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let fill_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cad_fill_pl"),
            bind_group_layouts: &[Some(&view_bgl)],
            immediate_size: 0,
        });
        let fill_vbuf_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuFillVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 8,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 12,
                    shader_location: 2,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 16,
                    shader_location: 3,
                },
            ],
        };
        let fill_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cad_fill_pipeline"),
            layout: Some(&fill_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_fill"),
                buffers: &[fill_vbuf_layout],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_fill"),
                targets: &color_targets,
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let text_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cad_text_pl"),
            bind_group_layouts: &[Some(&view_bgl), Some(&storage_bgl), Some(&atlas_bgl)],
            immediate_size: 0,
        });
        let text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cad_text_pipeline"),
            layout: Some(&text_layout),
            vertex: wgpu::VertexState {
                module: &text_shader,
                entry_point: Some("vs_text"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &text_shader,
                entry_point: Some("fs_text"),
                targets: &color_targets,
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let lod_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cad_lod_pl"),
            bind_group_layouts: &[Some(&lod_bgl)],
            immediate_size: 0,
        });
        let lod_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cad_lod_pipeline"),
            layout: Some(&lod_layout),
            vertex: wgpu::VertexState {
                module: &lod_shader,
                entry_point: Some("vs_lod"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &lod_shader,
                entry_point: Some("fs_lod"),
                targets: &color_targets,
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let atlas = GlyphAtlas::new(font);
        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cad_glyph_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cad_atlas_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let lod_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cad_lod_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cad_atlas_bg"),
            layout: &atlas_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        let mut renderer = Self {
            target_format,
            line_pipeline,
            fill_pipeline,
            text_pipeline,
            lod_pipeline,
            view_bgl,
            storage_bgl,
            lod_bgl,
            lod_sampler,
            atlas_texture,
            atlas_bind_group,
            atlas,
            docs: HashMap::new(),
            lod_cache: HashMap::new(),
            prepared: Vec::new(),
        };
        renderer.sync_atlas_if_dirty(queue);
        renderer
    }

    pub fn has_doc(&self, doc_id: u64) -> bool {
        self.docs.contains_key(&doc_id)
    }

    pub fn upload_doc(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        doc_id: u64,
        asset: &Arc<DrawingAsset>,
    ) {
        let mut spaces = Vec::with_capacity(asset.spaces.len());
        for sp in &asset.spaces {
            spaces.push(self.upload_space(device, sp));
        }
        self.sync_atlas_if_dirty(queue);
        self.lod_cache.retain(|&(d, _), _| d != doc_id);
        self.docs.insert(doc_id, DrawingGpuAsset { spaces });
    }

    pub fn remove_doc(&mut self, doc_id: u64) {
        self.docs.remove(&doc_id);
        self.lod_cache.retain(|&(d, _), _| d != doc_id);
    }

    fn upload_space(&mut self, device: &wgpu::Device, space: &CadSpace) -> SpaceGpuBuffers {
        let (segment_bind_group, segment_count) = if space.segments.is_empty() {
            (None, 0)
        } else {
            let gpu_segs: Vec<GpuSegment> = space
                .segments
                .iter()
                .map(|s| {
                    let flags = (s.layer_idx as u32)
                        | ((s.pattern as u32) << 16)
                        | if s.is_aci7 { 1 << 20 } else { 0 };
                    GpuSegment {
                        p0: s.p0,
                        p1: s.p1,
                        color_rgba: u32::from_le_bytes(s.color),
                        layer_and_flags: flags,
                        entity_idx: s.entity_idx,
                        width_world: s.width_world,
                    }
                })
                .collect();
            let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cad_segments_buf"),
                contents: bytemuck::cast_slice(&gpu_segs),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cad_segments_bg"),
                layout: &self.storage_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                }],
            });
            (Some(bg), gpu_segs.len() as u32)
        };

        let (fill_buffer, fill_vertex_count) = if space.fill_vertices.is_empty() {
            (None, 0)
        } else {
            let verts: Vec<GpuFillVertex> = space
                .fill_vertices
                .iter()
                .map(|v| GpuFillVertex {
                    pos: v.pos,
                    color_rgba: u32::from_le_bytes(v.color),
                    layer_and_flags: (v.layer_idx as u32) | if v.is_aci7 { 1 << 16 } else { 0 },
                    entity_idx: v.entity_idx,
                    _pad: 0,
                })
                .collect();
            let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cad_fills_buf"),
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::VERTEX,
            });
            (Some(buf), verts.len() as u32)
        };

        let text_quads: Vec<GpuTextQuad> = self.atlas.build_text_quads(&space.texts);
        let (text_bind_group, text_quad_count) = if text_quads.is_empty() {
            (None, 0)
        } else {
            let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cad_text_quads_buf"),
                contents: bytemuck::cast_slice(&text_quads),
                usage: wgpu::BufferUsages::STORAGE,
            });
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cad_text_quads_bg"),
                layout: &self.storage_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                }],
            });
            (Some(bg), text_quads.len() as u32)
        };

        SpaceGpuBuffers {
            segment_bind_group,
            segment_count,
            chunks: space.segment_chunks.clone(),
            bounds_min: space.bounds_min,
            bounds_max: space.bounds_max,
            fill_buffer,
            fill_vertex_count,
            text_bind_group,
            text_quad_count,
        }
    }

    fn sync_atlas_if_dirty(&mut self, queue: &wgpu::Queue) {
        if !self.atlas.take_dirty() {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            self.atlas.pixels(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_SIZE),
                rows_per_image: Some(ATLAS_SIZE),
            },
            wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
        );
    }

    fn create_view_bind_group(
        &self,
        device: &wgpu::Device,
        uniform: &ViewUniform,
        layer_vis: &[u32],
    ) -> wgpu::BindGroup {
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cad_view_uniform"),
            contents: bytemuck::bytes_of(uniform),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let safe_vis: &[u32] = if layer_vis.is_empty() { &[1u32] } else { layer_vis };
        let lbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cad_layer_vis"),
            contents: bytemuck::cast_slice(safe_vis),
            usage: wgpu::BufferUsages::STORAGE,
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cad_view_bg"),
            layout: &self.view_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lbuf.as_entire_binding(),
                },
            ],
        })
    }

    /// 当大画板远距缩小时按需生成/复用 512px LOD 离屏缓存纹理
    fn ensure_lod_cache(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        req: &BoardDrawRequest,
    ) -> bool {
        let key = (req.doc_id, req.space_idx);
        let key_hash = compute_lod_hash(&req.layer_visible, req.dark_bg, req.monochrome);

        if let Some(entry) = self.lod_cache.get(&key) {
            if entry.key_hash == key_hash {
                return true;
            }
        }

        let Some(doc) = self.docs.get(&req.doc_id) else {
            return false;
        };
        let Some(sp) = doc.spaces.get(req.space_idx) else {
            return false;
        };

        let bmin = sp.bounds_min;
        let bmax = sp.bounds_max;
        let ww = (bmax[0] - bmin[0]).max(1e-3);
        let wh = (bmax[1] - bmin[1]).max(1e-3);
        let cx = 0.5 * (bmin[0] + bmax[0]);
        let cy = 0.5 * (bmin[1] + bmax[1]);

        let (tw, th) = if ww >= wh {
            (LOD_TEX_MAX_DIM, ((LOD_TEX_MAX_DIM as f32) * (wh / ww)).round().clamp(32.0, LOD_TEX_MAX_DIM as f32) as u32)
        } else {
            (((LOD_TEX_MAX_DIM as f32) * (ww / wh)).round().clamp(32.0, LOD_TEX_MAX_DIM as f32) as u32, LOD_TEX_MAX_DIM)
        };

        let scale = (tw as f32 / ww).min(th as f32 / wh);
        let row0 = [scale, 0.0, tw as f32 * 0.5 - scale * cx, 0.0];
        let row1 = [0.0, -scale, th as f32 * 0.5 + scale * cy, 0.0];
        let u = ViewUniform {
            world_to_px_row0: row0,
            world_to_px_row1: row1,
            viewport_and_scale: [tw as f32, th as f32, scale, if req.dark_bg { 1.0 } else { 0.0 }],
            render_flags: [if req.monochrome { 1 } else { 0 }, 0xFFFF_FFFF, 0, 2],
        };
        let view_bg = self.create_view_bind_group(device, &u, &req.layer_visible);

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cad_board_lod_tex"),
            size: wgpu::Extent3d {
                width: tw,
                height: th,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cad_lod_bake_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &tex_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            self.draw_space_raw(&mut rpass, sp, &view_bg, None, None);
        }

        self.lod_cache.insert(
            key,
            LodCacheEntry {
                key_hash,
                texture: tex,
                bounds_min: bmin,
                bounds_max: bmax,
            },
        );
        true
    }

    /// 在 RenderPass 开始前准备所有画板（含分块裁剪区间与按需 LOD 缩略图烘焙）
    pub fn prepare_frame(
        &mut self,
        device: &wgpu::Device,
        mut encoder: Option<&mut wgpu::CommandEncoder>,
        viewport_px: [u32; 2],
        requests: &[BoardDrawRequest],
    ) {
        self.prepared.clear();
        let vw = viewport_px[0].max(1) as f32;
        let vh = viewport_px[1].max(1) as f32;

        for req in requests {
            let Some(doc) = self.docs.get(&req.doc_id) else {
                continue;
            };
            let Some(sp) = doc.spaces.get(req.space_idx) else {
                continue;
            };

            // 检查是否命中大画板远距 LOD 缓存（无 Layout 视口、无选中高亮、线段数 > 阈值、屏幕宽度 < 340px）
            let board_w_px = (sp.bounds_max[0] - sp.bounds_min[0]).abs() * req.world_to_px_scale;
            let can_use_lod = encoder.is_some()
                && req.viewports.is_empty()
                && req.highlight_entity.is_none()
                && req.highlight_layer.is_none()
                && sp.segment_count >= LOD_MIN_SEGMENTS
                && board_w_px > 2.0
                && board_w_px < LOD_MAX_SCREEN_PX;

            if can_use_lod {
                if let Some(ref mut enc) = encoder {
                    if self.ensure_lod_cache(device, enc, req) {
                        if let Some(entry) = self.lod_cache.get(&(req.doc_id, req.space_idx)) {
                            let sx0 = req.world_to_px_row0[0] * entry.bounds_min[0] + req.world_to_px_row0[2];
                            let sx1 = req.world_to_px_row0[0] * entry.bounds_max[0] + req.world_to_px_row0[2];
                            let sy_top = req.world_to_px_row1[1] * entry.bounds_max[1] + req.world_to_px_row1[2];
                            let sy_bot = req.world_to_px_row1[1] * entry.bounds_min[1] + req.world_to_px_row1[2];

                            let lod_u = LodUniform {
                                rect_px: [sx0, sy_top, sx1, sy_bot],
                                viewport: [vw, vh, 0.0, 0.0],
                            };
                            let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("cad_lod_uniform"),
                                contents: bytemuck::bytes_of(&lod_u),
                                usage: wgpu::BufferUsages::UNIFORM,
                            });
                            let tex_view = entry.texture.create_view(&wgpu::TextureViewDescriptor::default());
                            let lod_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                                label: Some("cad_lod_bg"),
                                layout: &self.lod_bgl,
                                entries: &[
                                    wgpu::BindGroupEntry {
                                        binding: 0,
                                        resource: ubuf.as_entire_binding(),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 1,
                                        resource: wgpu::BindingResource::TextureView(&tex_view),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 2,
                                        resource: wgpu::BindingResource::Sampler(&self.lod_sampler),
                                    },
                                ],
                            });
                            self.prepared.push(PreparedItem::LodQuad {
                                clip_rect_px: req.clip_rect_px,
                                lod_bind_group: lod_bg,
                            });
                            continue;
                        }
                    }
                }
            }

            let min_line_x2 = (req.min_line_px.clamp(0.5, 6.0) * 2.0).round() as u32;

            // 若当前空间是 Layout，先按顺序准备每个 PaperViewport 的 ModelSpace 零复制子通道
            for vp in &req.viewports {
                if vp.clip_rect_px[2] == 0 || vp.clip_rect_px[3] == 0 {
                    continue;
                }
                let vis_local = invert_clip_to_local(vp.clip_rect_px, vp.model_to_px_row0, vp.model_to_px_row1);
                let u = ViewUniform {
                    world_to_px_row0: vp.model_to_px_row0,
                    world_to_px_row1: vp.model_to_px_row1,
                    viewport_and_scale: [vw, vh, vp.model_to_px_scale, if req.dark_bg { 1.0 } else { 0.0 }],
                    render_flags: [if req.monochrome { 1 } else { 0 }, 0xFFFF_FFFF, 0, min_line_x2],
                };
                self.prepared.push(PreparedItem::Vector {
                    doc_id: req.doc_id,
                    space_idx: 0,
                    clip_rect_px: vp.clip_rect_px,
                    visible_local_rect: vis_local,
                    view_bind_group: self.create_view_bind_group(device, &u, &vp.layer_visible),
                    highlight_bind_group: None,
                });
            }

            if req.clip_rect_px[2] == 0 || req.clip_rect_px[3] == 0 {
                continue;
            }
            let vis_local = invert_clip_to_local(req.clip_rect_px, req.world_to_px_row0, req.world_to_px_row1);
            let u = ViewUniform {
                world_to_px_row0: req.world_to_px_row0,
                world_to_px_row1: req.world_to_px_row1,
                viewport_and_scale: [vw, vh, req.world_to_px_scale, if req.dark_bg { 1.0 } else { 0.0 }],
                render_flags: [if req.monochrome { 1 } else { 0 }, 0xFFFF_FFFF, 0, min_line_x2],
            };
            let hl_bg = if let Some(eid) = req.highlight_entity {
                let mut u_hl = u;
                u_hl.render_flags[1] = eid;
                u_hl.render_flags[2] = 1;
                Some(self.create_view_bind_group(device, &u_hl, &req.layer_visible))
            } else if let Some(lid) = req.highlight_layer {
                let mut u_hl = u;
                u_hl.render_flags[1] = lid as u32;
                u_hl.render_flags[2] = 2;
                Some(self.create_view_bind_group(device, &u_hl, &req.layer_visible))
            } else {
                None
            };
            self.prepared.push(PreparedItem::Vector {
                doc_id: req.doc_id,
                space_idx: req.space_idx,
                clip_rect_px: req.clip_rect_px,
                visible_local_rect: vis_local,
                view_bind_group: self.create_view_bind_group(device, &u, &req.layer_visible),
                highlight_bind_group: hl_bg,
            });
        }
    }

    fn draw_space_raw(
        &self,
        render_pass: &mut wgpu::RenderPass<'_>,
        sp: &SpaceGpuBuffers,
        view_bg: &wgpu::BindGroup,
        highlight_bg: Option<&wgpu::BindGroup>,
        visible_local_rect: Option<[f32; 4]>,
    ) {
        // 1. 填充三角形
        if let Some(ref fill_buf) = sp.fill_buffer {
            if sp.fill_vertex_count > 0 {
                render_pass.set_pipeline(&self.fill_pipeline);
                render_pass.set_bind_group(0, view_bg, &[]);
                render_pass.set_vertex_buffer(0, fill_buf.slice(..));
                render_pass.draw(0..sp.fill_vertex_count, 0..1);
            }
        }

        // 2. 抗锯齿矢量线段（大图自动按空间网格分块视锥裁剪）
        if let Some(ref seg_bg) = sp.segment_bind_group {
            if sp.segment_count > 0 {
                render_pass.set_pipeline(&self.line_pipeline);
                render_pass.set_bind_group(0, view_bg, &[]);
                render_pass.set_bind_group(1, seg_bg, &[]);
                if sp.chunks.len() > 1 {
                    if let Some([vx0, vy0, vx1, vy1]) = visible_local_rect {
                        for c in &sp.chunks {
                            if c.bounds_max[0] < vx0
                                || c.bounds_min[0] > vx1
                                || c.bounds_max[1] < vy0
                                || c.bounds_min[1] > vy1
                            {
                                continue;
                            }
                            render_pass.draw(0..6, c.start..(c.start + c.count));
                        }
                    } else {
                        render_pass.draw(0..6, 0..sp.segment_count);
                    }
                } else {
                    render_pass.draw(0..6, 0..sp.segment_count);
                }
            }
        }

        // 3. 旋转中英文文字图集
        if let Some(ref text_bg) = sp.text_bind_group {
            if sp.text_quad_count > 0 {
                render_pass.set_pipeline(&self.text_pipeline);
                render_pass.set_bind_group(0, view_bg, &[]);
                render_pass.set_bind_group(1, text_bg, &[]);
                render_pass.set_bind_group(2, &self.atlas_bind_group, &[]);
                render_pass.draw(0..6, 0..sp.text_quad_count);
            }
        }

        // 4. 点选高亮叠层
        if let (Some(hl_bg), Some(seg_bg)) = (highlight_bg, &sp.segment_bind_group) {
            if sp.segment_count > 0 {
                render_pass.set_pipeline(&self.line_pipeline);
                render_pass.set_bind_group(0, hl_bg, &[]);
                render_pass.set_bind_group(1, seg_bg, &[]);
                render_pass.draw(0..6, 0..sp.segment_count);
            }
        }
    }

    /// 在外部提供的 RenderPass 中执行所有已准备好的画板绘制
    pub fn paint(&self, render_pass: &mut wgpu::RenderPass<'_>, target_size_px: [u32; 2]) {
        if target_size_px[0] == 0 || target_size_px[1] == 0 {
            return;
        }
        // egui_wgpu 在进入 paint callback 前会将 viewport 设为子面板 rect；
        // 我们的 world_to_px 矩阵与 scissor_rect 均基于整窗物理像素，故此处重置为整窗视口以保证亚像素对齐。
        render_pass.set_viewport(
            0.0,
            0.0,
            target_size_px[0] as f32,
            target_size_px[1] as f32,
            0.0,
            1.0,
        );
        for item in &self.prepared {
            match item {
                PreparedItem::LodQuad {
                    clip_rect_px,
                    lod_bind_group,
                } => {
                    let x = clip_rect_px[0].min(target_size_px[0]);
                    let y = clip_rect_px[1].min(target_size_px[1]);
                    let w = clip_rect_px[2].min(target_size_px[0].saturating_sub(x));
                    let h = clip_rect_px[3].min(target_size_px[1].saturating_sub(y));
                    if w == 0 || h == 0 {
                        continue;
                    }
                    render_pass.set_scissor_rect(x, y, w, h);
                    render_pass.set_pipeline(&self.lod_pipeline);
                    render_pass.set_bind_group(0, lod_bind_group, &[]);
                    render_pass.draw(0..6, 0..1);
                }
                PreparedItem::Vector {
                    doc_id,
                    space_idx,
                    clip_rect_px,
                    visible_local_rect,
                    view_bind_group,
                    highlight_bind_group,
                } => {
                    let Some(doc) = self.docs.get(doc_id) else {
                        continue;
                    };
                    let Some(sp) = doc.spaces.get(*space_idx) else {
                        continue;
                    };
                    let x = clip_rect_px[0].min(target_size_px[0]);
                    let y = clip_rect_px[1].min(target_size_px[1]);
                    let w = clip_rect_px[2].min(target_size_px[0].saturating_sub(x));
                    let h = clip_rect_px[3].min(target_size_px[1].saturating_sub(y));
                    if w == 0 || h == 0 {
                        continue;
                    }
                    render_pass.set_scissor_rect(x, y, w, h);
                    self.draw_space_raw(
                        render_pass,
                        sp,
                        view_bind_group,
                        highlight_bind_group.as_ref(),
                        *visible_local_rect,
                    );
                }
            }
        }
    }
}

fn compute_lod_hash(layer_vis: &[u32], dark_bg: bool, monochrome: bool) -> u64 {
    let mut h = DefaultHasher::new();
    layer_vis.hash(&mut h);
    dark_bg.hash(&mut h);
    monochrome.hash(&mut h);
    h.finish()
}

/// 将屏幕像素裁剪框逆变换回空间局部坐标系 AABB，供空间分块视锥裁剪使用
fn invert_clip_to_local(clip_px: [u32; 4], r0: [f32; 4], r1: [f32; 4]) -> Option<[f32; 4]> {
    let det = r0[0] * r1[1] - r0[1] * r1[0];
    if det.abs() < 1e-10 {
        return None;
    }
    let inv_det = 1.0 / det;
    let x0 = clip_px[0] as f32;
    let y0 = clip_px[1] as f32;
    let x1 = (clip_px[0] + clip_px[2]) as f32;
    let y1 = (clip_px[1] + clip_px[3]) as f32;

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for (sx, sy) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        let bx = sx - r0[2];
        let by = sy - r1[2];
        let lx = (r1[1] * bx - r0[1] * by) * inv_det;
        let ly = (-r1[0] * bx + r0[0] * by) * inv_det;
        min_x = min_x.min(lx);
        min_y = min_y.min(ly);
        max_x = max_x.max(lx);
        max_y = max_y.max(ly);
    }

    // 外扩微小容差避免边线宽被裁
    let pad = ((max_x - min_x).max(max_y - min_y) * 0.02).max(1e-2);
    Some([min_x - pad, min_y - pad, max_x + pad, max_y + pad])
}
