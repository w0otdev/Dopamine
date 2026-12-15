struct BarUniform {
    // scale, margin_px, used_px, cap_radius_px
    geometry_px: vec4<f32>,
    // local_x, local_y (top-left origin in viewport), pointer_present, frame_w
    pointer_px: vec4<f32>,
    // frame_h, step_x, step_y, side_px
    grid_px: vec4<f32>,
    // viewport_w, viewport_h, is_srgb_target, dust_count
    viewport_flags: vec4<f32>,
    // empty_backing linear RGB + unused
    empty_backing: vec4<f32>,
    // empty_dot linear RGB + unused
    empty_dot: vec4<f32>,
    // emitter linear RGB + right_edge_px (relative to frame left)
    bands: array<vec4<f32>, 9>,
    // backing linear RGB + unused
    backings: array<vec4<f32>, 9>,
    // dust particles: 2 vec4s per particle, max 64 per draw (in dedicated dust uniform)
};

struct DustUniform {
    // viewport_w, viewport_h, scale, margin_px
    viewport_px: vec4<f32>,
};

struct BloomUniform {
    // tex_w, tex_h, scale, is_srgb_target
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> bar_u: BarUniform;
@group(0) @binding(1) var dot_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

@group(0) @binding(0) var<uniform> dust_u: DustUniform;

@group(0) @binding(0) var<uniform> bloom_u: BloomUniform;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var bloom_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    out.uv = uv;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return out;
}

const IOR: f32 = 1.50;
const F0: f32 = ((IOR - 1.0) / (IOR + 1.0)) * ((IOR - 1.0) / (IOR + 1.0));
const VIEW: vec3<f32> = vec3<f32>(0.0, 0.0, 1.0);

fn linear_from_gamma(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

fn gamma_from_linear(rgb: vec3<f32>) -> vec3<f32> {
    let c = max(rgb, vec3<f32>(0.0));
    let cutoff = c < vec3<f32>(0.0031308);
    let lower = c * vec3<f32>(12.92);
    let higher = vec3<f32>(1.055) * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(higher, lower, cutoff);
}

fn fresnel(cosine: f32) -> f32 {
    return F0 + (1.0 - F0) * pow(1.0 - clamp(cosine, 0.0, 1.0), 5.0);
}

fn reflection(normal: vec3<f32>, to_light: vec3<f32>, alpha: f32) -> f32 {
    let dist_sq = max(dot(to_light, to_light), 0.0001);
    let falloff = to_light.z * to_light.z / dist_sq;
    let light = normalize(to_light);
    let half_vec = normalize(light + VIEW);
    let nl = max(dot(normal, light), 0.0);
    let nv = max(normal.z, 0.001);
    let nh = max(dot(normal, half_vec), 0.0);
    let a2 = alpha * alpha;
    let denom = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / (3.14159265 * denom * denom);
    let lambda_v = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let lambda_l = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return falloff * nl * distribution * fresnel(half_vec.z) * 0.5 / max(lambda_v + lambda_l, 0.0001);
}

fn rim_coverage(distance_px: f32, half_width: f32) -> f32 {
    return clamp(half_width + 0.5 - abs(distance_px), 0.0, 1.0);
}

fn rounded_distance(p: vec2<f32>, extent: vec2<f32>, radius: f32, outward: ptr<function, vec2<f32>>) -> f32 {
    let r = min(radius, min(extent.x, extent.y));
    let q = abs(p) - extent + vec2<f32>(r, r);
    let corner = max(q, vec2<f32>(0.0));
    let len = length(corner);
    let signs = vec2<f32>(select(-1.0, 1.0, p.x >= 0.0), select(-1.0, 1.0, p.y >= 0.0));
    if len > 0.001 {
        *outward = (corner / len) * signs;
    } else if q.x > q.y {
        *outward = vec2<f32>(signs.x, 0.0);
    } else {
        *outward = vec2<f32>(0.0, signs.y);
    }
    return len + min(max(q.x, q.y), 0.0) - r;
}

fn band_backing_at(x: f32) -> vec3<f32> {
    var left = 0.0;
    for (var i = 0; i < 9; i++) {
        let right = bar_u.bands[i].w;
        if right <= left {
            continue;
        }
        if x >= left && x < right {
            return bar_u.backings[i].rgb;
        }
        left = right;
    }
    return bar_u.empty_backing.rgb;
}

fn sample_empty_grid_light(local_px: vec2<f32>) -> vec3<f32> {
    let frame_w = bar_u.grid_px.x;
    let frame_h = bar_u.grid_px.y;
    let step_x = bar_u.grid_px.z;
    let step_y = bar_u.grid_px.w;
    let side = max(1.0, floor(min(step_x, step_y) * 0.54 + 0.5));
    let clamped = clamp(local_px, vec2<f32>(0.0), vec2<f32>(frame_w - 0.01, frame_h - 0.01));

    let col = clamp(i32(floor(clamped.x / step_x)), 0, 102);
    let row = clamp(i32(floor(clamped.y / step_y)), 0, 21);

    let cell_center = vec2<f32>((f32(col) + 0.5) * step_x, (f32(row) + 0.5) * step_y);
    let half_side = 0.5 * side;
    let d_dot = max(abs(clamped.x - cell_center.x), abs(clamped.y - cell_center.y)) - half_side;
    let in_dot = 1.0 - smoothstep(-0.6, 0.6, d_dot);
    return mix(bar_u.empty_backing.rgb, bar_u.empty_dot.rgb, in_dot);
}

fn sample_grid_light(local_px: vec2<f32>) -> vec3<f32> {
    if local_px.x >= bar_u.geometry_px.z {
        return sample_empty_grid_light(local_px);
    }
    let frame_w = bar_u.grid_px.x;
    let frame_h = bar_u.grid_px.y;
    let step_x = bar_u.grid_px.z;
    let step_y = bar_u.grid_px.w;
    let side = max(1.0, floor(min(step_x, step_y) * 0.54 + 0.5));
    let clamped = clamp(local_px, vec2<f32>(0.0), vec2<f32>(frame_w - 0.01, frame_h - 0.01));

    let col = clamp(i32(floor(clamped.x / step_x)), 0, 102);
    let row = clamp(i32(floor(clamped.y / step_y)), 0, 21);

    let cell_center = vec2<f32>((f32(col) + 0.5) * step_x, (f32(row) + 0.5) * step_y);
    let half_side = 0.5 * side;
    let d_dot = max(abs(clamped.x - cell_center.x), abs(clamped.y - cell_center.y)) - half_side;
    let in_dot = 1.0 - smoothstep(-0.6, 0.6, d_dot);

    let backing = band_backing_at(clamped.x);
    let dot_srgb = textureLoad(dot_tex, vec2<i32>(col, row), 0).rgb;
    let dot_lin = linear_from_gamma(dot_srgb);
    return mix(backing, dot_lin, in_dot);
}

fn diffuse_empty_light(hit_local_px: vec2<f32>, scale: f32) -> vec3<f32> {
    let d = vec2<f32>(0.76 * scale, 0.76 * scale);
    let dy = vec2<f32>(d.x, -d.y);
    var light = 0.28 * sample_empty_grid_light(hit_local_px);
    light += 0.18 * (
        sample_empty_grid_light(hit_local_px + d)
            + sample_empty_grid_light(hit_local_px - d)
            + sample_empty_grid_light(hit_local_px + dy)
            + sample_empty_grid_light(hit_local_px - dy)
    );
    return light;
}

fn diffuse_light(hit_local_px: vec2<f32>, scale: f32) -> vec3<f32> {
    let d = vec2<f32>(0.76 * scale, 0.76 * scale);
    let dy = vec2<f32>(d.x, -d.y);
    var light = 0.28 * sample_grid_light(hit_local_px);
    light += 0.18 * (
        sample_grid_light(hit_local_px + d)
            + sample_grid_light(hit_local_px - d)
            + sample_grid_light(hit_local_px + dy)
            + sample_grid_light(hit_local_px - dy)
    );
    let peak = max(light.r, max(light.g, light.b));
    return light * (1.0 + 0.65 * smoothstep(0.18, 0.85, peak));
}

fn band_light(x: f32, half_width: f32, rim_distance: f32, margin: f32, used: f32, core: ptr<function, f32>) -> vec3<f32> {
    let rim = rim_coverage(rim_distance, half_width);
    var light = vec3<f32>(0.0);
    var left = 0.0;
    *core = 0.0;
    for (var i = 0; i < 9; i++) {
        let right = bar_u.bands[i].w;
        if right <= left {
            continue;
        }
        let a = select(-margin, left, left > 0.0);
        let b = select(right + margin, right, right < used);
        let lo = max(x - 0.5, a);
        let hi = min(x + 0.5, b);
        if hi > lo {
            let weight = hi - lo;
            var stroke = rim;
            if rim_distance < 0.0 {
                let interior = max(0.0, min(hi, b - half_width) - max(lo, a + half_width));
                stroke = max(rim, 1.0 - interior / weight);
            }
            light += bar_u.bands[i].rgb * (0.64 * weight * stroke);
            *core += weight * stroke;
        }
        if right >= x + 0.5 {
            break;
        }
        left = right;
    }
    return light;
}

@fragment
fn fs_glass(in: VsOut) -> @location(0) vec4<f32> {
    let size = bar_u.viewport_flags.xy;
    let pixel = in.uv * size;
    let p = pixel - 0.5 * size;
    let scale = bar_u.geometry_px.x;
    let margin = bar_u.geometry_px.y;
    let extent = 0.5 * size - vec2<f32>(margin);
    let local_px = pixel - vec2<f32>(margin);
    let x = local_px.x;
    let used = clamp(bar_u.geometry_px.z, 0.0, 2.0 * extent.x);
    let free_width = 2.0 * extent.x - used;
    let radius = bar_u.geometry_px.w;
    let half_width = max(0.5, 0.8 * scale);

    var track_radius = select(5.0 * scale, radius, used > 0.0);
    if p.x > 0.0 && free_width > 0.0 {
        track_radius = min(5.0 * scale, free_width);
    }

    var outward = vec2<f32>(0.0, 1.0);
    let track_distance = rounded_distance(p, extent, track_radius, &outward);
    if track_distance >= margin {
        return vec4<f32>(0.0);
    }

    var distance_to_edge = track_distance;
    var core = 0.0;
    var emissive = 0.0;
    var outside_filled = 1.0;
    let track_rim = track_distance + half_width;
    // Top-left origin: p.y < 0 is top edge!
    let overhead_rim = 1.0 + 0.45 * smoothstep(-0.2, 0.9, -p.y / max(extent.y, 1.0));
    var radiance = vec3<f32>(0.036 * overhead_rim * rim_coverage(track_rim, half_width));

    if used > 0.0 && x < used + margin {
        let filled_extent = vec2<f32>(0.5 * used, extent.y);
        let filled_pos = vec2<f32>(x - filled_extent.x, p.y);
        var filled_normal = vec2<f32>(0.0, 1.0);
        let filled_distance = rounded_distance(filled_pos, filled_extent, radius, &filled_normal);
        emissive = 1.0 - smoothstep(-0.5, 0.5, filled_distance);
        outside_filled = smoothstep(-0.5, 0.5, filled_distance);
        radiance *= smoothstep(0.0, 3.0 * scale, filled_distance);
        radiance += band_light(x, half_width, filled_distance + half_width, margin, used, &core);
        if filled_distance <= 0.0 {
            outward = filled_normal;
            distance_to_edge = filled_distance;
        }
    }

    let coverage = 1.0 - smoothstep(-0.6, 0.6, track_distance);
    if coverage > 0.001 {
        let bevel = 3.4 * scale;
        let slope = clamp(1.0 + distance_to_edge / bevel, 0.0, 1.0);
        let normal = vec3<f32>(outward.x * slope, -outward.y * slope, sqrt(max(0.0, 1.0 - slope * slope)));

        // Snell's Law refraction with RGB chromatic dispersion across the curved lens edge.
        let ray_r = refract(-VIEW, normal, 1.0 / (IOR - 0.020 * slope));
        let ray_g = refract(-VIEW, normal, 1.0 / IOR);
        let ray_b = refract(-VIEW, normal, 1.0 / (IOR + 0.020 * slope));
        let path_g = (1.25 + 0.65 * normal.z) * scale / max(-ray_g.z, 0.15);
        let hit_r = local_px + vec2<f32>(ray_r.x, -ray_r.y) * path_g;
        let hit_g = local_px + vec2<f32>(ray_g.x, -ray_g.y) * path_g;
        let hit_b = local_px + vec2<f32>(ray_b.x, -ray_b.y) * path_g;

        var transmitted = vec3<f32>(
            diffuse_light(hit_r, scale).r,
            diffuse_light(hit_g, scale).g,
            diffuse_light(hit_b, scale).b,
        );
        if free_width > 0.0 && outside_filled > 0.0 {
            transmitted = mix(transmitted, diffuse_empty_light(hit_g, scale), outside_filled);
        }
        transmitted *= 1.0 - 0.82 * core;

        let light_pos = vec2<f32>(-1.0, 1.0) * (extent + vec2<f32>(12.0 * scale));
        let key = vec3<f32>((light_pos.x - p.x) / scale, (light_pos.y + p.y) / scale, 18.0);
        let fill = vec3<f32>((-light_pos.x - p.x) / scale, (-light_pos.y + p.y) / scale, 18.0);
        let to_ptr = vec3<f32>((bar_u.pointer_px.x - pixel.x) / scale, -(bar_u.pointer_px.y - pixel.y) / scale, 42.0);
        let top_bevel_sheen = 0.06 * fresnel(normal.z) * smoothstep(0.0, 0.85, normal.y);
        let specular = 6.4 * reflection(normal, key, 0.30)
            + 2.2 * reflection(normal, fill, 0.42)
            + 4.0 * bar_u.pointer_px.z * reflection(normal, to_ptr, 0.30)
            + top_bevel_sheen;

        radiance += coverage * (transmitted * (1.0 - fresnel(normal.z)) + vec3<f32>(specular));
    }

    // Store alpha = max(emissive, coverage) in .a? Wait: bloom bright() needs emissive, composite needs coverage!
    // Encode: rgb = linear HDR radiance; a = coverage + 2.0 * emissive (since coverage in [0..1], emissive in [0..1]).
    // Even cleaner: pack emissive cleanly as negative? No, Rgba16Float stores coverage in .a and bloom extracts bright > 0.11!
    // Since track coverage is 1.0 inside the bar and 0.0 outside, bloom_extract uses smoothstep(0.11, 0.55, peak) directly!
    // Wait: let's keep .a = max(coverage, min(1.0, emissive)) and track emissive boost for tone mapping via smoothstep.
    return vec4<f32>(radiance, max(coverage, emissive));
}

struct DustVsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) emission: vec3<f32>,
};

@vertex
fn vs_dust(
    @builtin(vertex_index) vi: u32,
    @location(0) grain: vec4<f32>,
    @location(1) pigment: vec4<f32>,
) -> DustVsOut {
    let vertex = vi % 6u;
    let local = vec2<f32>(
        select(-1.0, 1.0, vertex == 1u || vertex == 4u || vertex == 5u),
        select(-1.0, 1.0, vertex == 2u || vertex == 3u || vertex == 5u),
    );
    let scale = dust_u.viewport_px.z;
    let centre = dust_u.viewport_px.ww + grain.xy * scale;
    let radius = max(0.65, grain.z * scale * 0.5);
    let pixel = centre + local * (2.0 * radius);
    var out: DustVsOut;
    out.pos = vec4<f32>(
        (pixel.x / dust_u.viewport_px.x) * 2.0 - 1.0,
        1.0 - (pixel.y / dust_u.viewport_px.y) * 2.0,
        0.0,
        1.0,
    );
    out.local = local;
    out.emission = mix(pigment.rgb, vec3<f32>(1.0), 0.24 * pigment.a) * grain.w;
    return out;
}

@fragment
fn fs_dust(in: DustVsOut) -> @location(0) vec4<f32> {
    let power = exp(-6.0 * dot(in.local, in.local));
    return vec4<f32>(in.emission * power, power);
}

fn bright_sample(at: vec2<f32>) -> vec3<f32> {
    let source = textureSampleLevel(scene_tex, bloom_sampler, at, 0.0);
    let peak = max(source.r, max(source.g, source.b));
    return source.rgb * min(source.a, 1.0) * smoothstep(0.11, 0.55, peak);
}

@fragment
fn fs_bloom_extract(in: VsOut) -> @location(0) vec4<f32> {
    let size = max(bloom_u.params.xy, vec2<f32>(1.0));
    let d = vec2<f32>(0.5) / size;
    let light = bright_sample(in.uv + d)
        + bright_sample(in.uv - d)
        + bright_sample(in.uv + vec2<f32>(d.x, -d.y))
        + bright_sample(in.uv + vec2<f32>(-d.x, d.y));
    return vec4<f32>(0.25 * light, 1.0);
}

@fragment
fn fs_bloom_downsample(in: VsOut) -> @location(0) vec4<f32> {
    let size = max(bloom_u.params.xy, vec2<f32>(1.0));
    let d = vec2<f32>(0.5) / size;
    let sum = textureSampleLevel(bloom_tex, bloom_sampler, in.uv + d, 0.0).rgb
        + textureSampleLevel(bloom_tex, bloom_sampler, in.uv - d, 0.0).rgb
        + textureSampleLevel(bloom_tex, bloom_sampler, in.uv + vec2<f32>(d.x, -d.y), 0.0).rgb
        + textureSampleLevel(bloom_tex, bloom_sampler, in.uv + vec2<f32>(-d.x, d.y), 0.0).rgb;
    return vec4<f32>(0.25 * sum, 1.0);
}

fn scatter(uv: vec2<f32>, radius: f32, scale: f32) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(bloom_tex, 0));
    let level = clamp(log2(max(radius * scale * 0.5, 1.0)), 0.0, 3.0);
    let d = 0.5 * exp2(level) / max(size, vec2<f32>(1.0));
    return 0.25 * (
        textureSampleLevel(bloom_tex, bloom_sampler, uv + d, level).rgb
            + textureSampleLevel(bloom_tex, bloom_sampler, uv - d, level).rgb
            + textureSampleLevel(bloom_tex, bloom_sampler, uv + vec2<f32>(d.x, -d.y), level).rgb
            + textureSampleLevel(bloom_tex, bloom_sampler, uv + vec2<f32>(-d.x, d.y), level).rgb
    );
}

@fragment
fn fs_composite(in: VsOut) -> @location(0) vec4<f32> {
    let size = max(bloom_u.params.xy, vec2<f32>(1.0));
    let scale = bloom_u.params.z;
    let is_srgb_target = bloom_u.params.w > 0.5;

    let source = textureSampleLevel(scene_tex, bloom_sampler, in.uv, 0.0);
    let glow = 0.34 * scatter(in.uv, 2.0, scale)
        + 0.22 * scatter(in.uv, 4.5, scale)
        + 0.14 * scatter(in.uv, 10.0, scale);
    let edge = min(in.uv, vec2<f32>(1.0) - in.uv) * size;
    let edge_fade = smoothstep(0.0, 6.0 * scale, min(edge.x, edge.y));
    let glow_masked = glow * edge_fade;

    var light = source.rgb + glow_masked;
    let excess = max(light - vec3<f32>(0.72), vec3<f32>(0.0));
    let mapped = min(light, vec3<f32>(0.72)) + 0.28 * excess / (excess + vec3<f32>(0.28));
    light = mix(light, mapped, min(1.0, source.a));

    let glow_energy = max(glow_masked.r, max(glow_masked.g, glow_masked.b));
    let alpha = clamp(max(source.a, smoothstep(0.0, 0.08, glow_energy) * 0.92), 0.0, 1.0);
    if alpha <= 0.001 {
        return vec4<f32>(0.0);
    }

    let unpremul = light / max(alpha, 0.001);
    let display_rgb = select(unpremul, gamma_from_linear(unpremul), !is_srgb_target);
    return vec4<f32>(display_rgb * alpha, alpha);
}
