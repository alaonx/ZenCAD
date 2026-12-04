// 画板级远距 LOD 缓存纹理四边形着色器

struct LodUniform {
    // 屏幕像素矩形: [x0, y0, x1, y1]
    rect_px: vec4<f32>,
    // 视口尺寸: [vw, vh, 0, 0]
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> lod_u: LodUniform;
@group(0) @binding(1) var lod_tex: texture_2d<f32>;
@group(0) @binding(2) var lod_sampler: sampler;

struct LodVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_lod(@builtin(vertex_index) vid: u32) -> LodVsOut {
    var out: LodVsOut;
    var u = 0.0;
    var v = 0.0;
    switch vid {
        case 0u: { u = 0.0; v = 0.0; }
        case 1u: { u = 1.0; v = 0.0; }
        case 2u: { u = 1.0; v = 1.0; }
        case 3u: { u = 0.0; v = 0.0; }
        case 4u: { u = 1.0; v = 1.0; }
        default: { u = 0.0; v = 1.0; }
    }
    let px = mix(lod_u.rect_px.x, lod_u.rect_px.z, u);
    let py = mix(lod_u.rect_px.y, lod_u.rect_px.w, v);
    let nx = (px / max(lod_u.viewport.x, 1.0)) * 2.0 - 1.0;
    let ny = 1.0 - (py / max(lod_u.viewport.y, 1.0)) * 2.0;
    out.pos = vec4<f32>(nx, ny, 0.0, 1.0);
    out.uv = vec2<f32>(u, v);
    return out;
}

@fragment
fn fs_lod(in: LodVsOut) -> @location(0) vec4<f32> {
    let c = textureSample(lod_tex, lod_sampler, in.uv);
    if c.a <= 0.01 {
        discard;
    }
    return c;
}
