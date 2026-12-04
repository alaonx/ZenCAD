// 2D CAD 线段与填充着色器

struct ViewUniform {
    world_to_px_row0: vec4<f32>,
    world_to_px_row1: vec4<f32>,
    viewport_and_scale: vec4<f32>,
    render_flags: vec4<u32>,
};

struct GpuSegment {
    p0: vec2<f32>,
    p1: vec2<f32>,
    color_rgba: u32,
    layer_and_flags: u32,
    entity_idx: u32,
    width_world: f32,
};

@group(0) @binding(0) var<uniform> view: ViewUniform;
@group(0) @binding(1) var<storage, read> layer_visible: array<u32>;
@group(1) @binding(0) var<storage, read> segments: array<GpuSegment>;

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
        // 深色背景中纯蓝 (ACI 5) 亮度过低，适度提亮以保证标注线清晰护眼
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

struct LineVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) edge_px: f32,
    @location(2) half_width_px: f32,
    @location(3) along_px: f32,
    @location(4) @interpolate(flat) pattern: u32,
};

@vertex
fn vs_line(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> LineVsOut {
    var out: LineVsOut;
    let seg = segments[iid];
    let layer_idx = seg.layer_and_flags & 0xFFFFu;
    let pattern = (seg.layer_and_flags >> 16u) & 0xFu;
    let is_aci7 = ((seg.layer_and_flags >> 20u) & 1u) != 0u;

    let highlight_id = view.render_flags.y;
    let pass_mode = view.render_flags.z;
    let is_hl_pass = pass_mode == 1u || pass_mode == 2u;
    let is_selected = (highlight_id != 0xFFFFFFFFu)
        && ((pass_mode == 1u && seg.entity_idx == highlight_id)
            || (pass_mode == 2u && layer_idx == highlight_id));

    if !is_layer_visible(layer_idx) {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    if is_hl_pass && !is_selected {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }

    let s0 = world_to_px(seg.p0);
    let s1 = world_to_px(seg.p1);
    let diff = s1 - s0;
    let len_px = length(diff);
    let dir = select(vec2<f32>(1.0, 0.0), diff / max(len_px, 1e-5), len_px > 1e-4);
    let normal = vec2<f32>(-dir.y, dir.x);

    let min_px = max(f32(view.render_flags.w) * 0.5, 1.0);
    let world_w_px = seg.width_world * view.viewport_and_scale.z;
    var base_w = max(world_w_px, min_px);
    if is_selected && is_hl_pass {
        base_w = select(max(base_w + 1.8, 2.8), max(base_w + 2.4, 3.2), pass_mode == 1u);
    }
    let half_w = base_w * 0.5;
    let aa_pad = 0.85;
    let expand = half_w + aa_pad;

    var corner_t = 0.0;
    var corner_s = -1.0;
    switch vid {
        case 0u: { corner_t = 0.0; corner_s = -1.0; }
        case 1u: { corner_t = 1.0; corner_s = -1.0; }
        case 2u: { corner_t = 1.0; corner_s =  1.0; }
        case 3u: { corner_t = 0.0; corner_s = -1.0; }
        case 4u: { corner_t = 1.0; corner_s =  1.0; }
        default: { corner_t = 0.0; corner_s =  1.0; }
    }

    let end_ext = select(-min(half_w, 1.0), min(half_w, 1.0), corner_t > 0.5);
    let base_pt = mix(s0, s1, corner_t) + dir * end_ext;
    let final_px = base_pt + normal * (corner_s * expand);

    out.pos = px_to_ndc(final_px);
    if is_selected && is_hl_pass {
        if pass_mode == 2u {
            let dark_bg = view.viewport_and_scale.w > 0.5;
            out.color = select(
                vec4<f32>(0.95, 0.44, 0.05, 1.0),
                vec4<f32>(1.0, 0.72, 0.16, 1.0),
                dark_bg,
            );
        } else {
            out.color = vec4<f32>(0.22, 0.72, 1.0, 1.0);
        }
    } else {
        out.color = unpack_color(seg.color_rgba, is_aci7);
    }
    out.edge_px = corner_s * expand;
    out.half_width_px = half_w;
    out.along_px = corner_t * len_px;
    out.pattern = select(pattern, 0u, is_selected && is_hl_pass);
    return out;
}

@fragment
fn fs_line(in: LineVsOut) -> @location(0) vec4<f32> {
    if in.pattern == 1u {
        let m = in.along_px % 15.0;
        if m > 10.0 {
            discard;
        }
    } else if in.pattern == 2u {
        let m = in.along_px % 29.0;
        if (m > 18.0 && m < 22.0) || m > 25.0 {
            discard;
        }
    } else if in.pattern == 3u {
        let m = in.along_px % 33.0;
        if (m > 18.0 && m < 21.0) || (m > 24.0 && m < 27.0) || m > 30.0 {
            discard;
        }
    } else if in.pattern == 4u {
        let m = in.along_px % 6.0;
        if m > 2.2 {
            discard;
        }
    }

    let dist = abs(in.edge_px);
    let alpha = 1.0 - smoothstep(max(in.half_width_px - 0.35, 0.0), in.half_width_px + 0.75, dist);
    if alpha <= 0.01 {
        discard;
    }
    return vec4<f32>(in.color.rgb, in.color.a * alpha);
}

struct FillVsIn {
    @location(0) pos: vec2<f32>,
    @location(1) color_rgba: u32,
    @location(2) layer_and_flags: u32,
    @location(3) entity_idx: u32,
};

struct FillVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_fill(in: FillVsIn) -> FillVsOut {
    var out: FillVsOut;
    let layer_idx = in.layer_and_flags & 0xFFFFu;
    let is_aci7 = ((in.layer_and_flags >> 16u) & 1u) != 0u;
    if !is_layer_visible(layer_idx) {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.color = vec4<f32>(0.0);
        return out;
    }
    let px = world_to_px(in.pos);
    out.pos = px_to_ndc(px);
    let highlight_id = view.render_flags.y;
    if (highlight_id != 0xFFFFFFFFu) && (in.entity_idx == highlight_id) {
        out.color = vec4<f32>(0.22, 0.72, 1.0, 0.55);
    } else {
        out.color = unpack_color(in.color_rgba, is_aci7);
    }
    return out;
}

@fragment
fn fs_fill(in: FillVsOut) -> @location(0) vec4<f32> {
    return in.color;
}
