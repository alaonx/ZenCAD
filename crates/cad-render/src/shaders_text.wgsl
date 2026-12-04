// 2D CAD 旋转中文文本图集着色器

struct ViewUniform {
    world_to_px_row0: vec4<f32>,
    world_to_px_row1: vec4<f32>,
    viewport_and_scale: vec4<f32>,
    render_flags: vec4<u32>,
};

struct GpuTextQuad {
    p0: vec2<f32>,
    right: vec2<f32>,
    up: vec2<f32>,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    color_rgba: u32,
    layer_and_flags: u32,
    entity_idx: u32,
    world_height: f32,
};

@group(0) @binding(0) var<uniform> view: ViewUniform;
@group(0) @binding(1) var<storage, read> layer_visible: array<u32>;
@group(1) @binding(0) var<storage, read> text_quads: array<GpuTextQuad>;
@group(2) @binding(0) var atlas_tex: texture_2d<f32>;
@group(2) @binding(1) var atlas_sampler: sampler;

fn unpack_color(packed: u32, is_aci7: bool) -> vec4<f32> {
    let mono = view.render_flags.x != 0u;
    let dark_bg = view.viewport_and_scale.w > 0.5;
    let a = f32((packed >> 24u) & 0xFFu) / 255.0;
    if mono {
        if dark_bg {
            return vec4<f32>(0.96, 0.96, 0.96, a);
        } else {
            return vec4<f32>(0.05, 0.05, 0.05, a);
        }
    }
    if is_aci7 {
        if dark_bg {
            return vec4<f32>(0.95, 0.96, 0.98, a);
        } else {
            return vec4<f32>(0.08, 0.09, 0.12, a);
        }
    }
    let r = f32(packed & 0xFFu) / 255.0;
    let g = f32((packed >> 8u) & 0xFFu) / 255.0;
    let b = f32((packed >> 16u) & 0xFFu) / 255.0;
    if dark_bg {
        if r < 0.15 && g < 0.18 && b > 0.72 {
            return vec4<f32>(0.34, 0.58, 1.0, a);
        }
    } else {
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        if luma > 0.78 {
            return vec4<f32>(r * 0.62, g * 0.62, b * 0.62, a);
        }
    }
    return vec4<f32>(r, g, b, a);
}

fn world_to_px(p: vec2<f32>) -> vec2<f32> {
    let sx = view.world_to_px_row0.x * p.x + view.world_to_px_row0.y * p.y + view.world_to_px_row0.z;
    let sy = view.world_to_px_row1.x * p.x + view.world_to_px_row1.y * p.y + view.world_to_px_row1.z;
    return vec2<f32>(sx, sy);
}

fn px_to_ndc(px: vec2<f32>) -> vec4<f32> {
    let w = max(view.viewport_and_scale.x, 1.0);
    let h = max(view.viewport_and_scale.y, 1.0);
    let nx = (px.x / w) * 2.0 - 1.0;
    let ny = 1.0 - (px.y / h) * 2.0;
    return vec4<f32>(nx, ny, 0.0, 1.0);
}

fn is_layer_visible(layer_idx: u32) -> bool {
    let len = arrayLength(&layer_visible);
    if layer_idx >= len {
        return true;
    }
    return layer_visible[layer_idx] != 0u;
}

struct TextVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_text(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> TextVsOut {
    var out: TextVsOut;
    let q = text_quads[iid];
    let layer_idx = q.layer_and_flags & 0xFFFFu;
    let is_aci7 = ((q.layer_and_flags >> 16u) & 1u) != 0u;
    if !is_layer_visible(layer_idx) || (q.world_height * view.viewport_and_scale.z < 1.5) {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }

    var rx = 0.0;
    var uy = 0.0;
    var u = q.uv_min.x;
    var v = q.uv_max.y;
    switch vid {
        case 0u: { rx = 0.0; uy = 0.0; u = q.uv_min.x; v = q.uv_max.y; }
        case 1u: { rx = 1.0; uy = 0.0; u = q.uv_max.x; v = q.uv_max.y; }
        case 2u: { rx = 1.0; uy = 1.0; u = q.uv_max.x; v = q.uv_min.y; }
        case 3u: { rx = 0.0; uy = 0.0; u = q.uv_min.x; v = q.uv_max.y; }
        case 4u: { rx = 1.0; uy = 1.0; u = q.uv_max.x; v = q.uv_min.y; }
        default: { rx = 0.0; uy = 1.0; u = q.uv_min.x; v = q.uv_min.y; }
    }

    let wp = q.p0 + q.right * rx + q.up * uy;
    let px = world_to_px(wp);
    out.pos = px_to_ndc(px);
    out.uv = vec2<f32>(u, v);

    let highlight_id = view.render_flags.y;
    if (highlight_id != 0xFFFFFFFFu) && (q.entity_idx == highlight_id) {
        out.color = vec4<f32>(0.22, 0.72, 1.0, 1.0);
    } else {
        out.color = unpack_color(q.color_rgba, is_aci7);
    }
    return out;
}

@fragment
fn fs_text(in: TextVsOut) -> @location(0) vec4<f32> {
    let cov = textureSample(atlas_tex, atlas_sampler, in.uv).r;
    if cov <= 0.04 {
        discard;
    }
    return vec4<f32>(in.color.rgb, in.color.a * cov);
}
