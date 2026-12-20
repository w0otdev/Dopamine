struct BarUniform {
    // scale, margin_px, used_px, cap_radius_px
    geometry_px: vec4<f32>,
    // local_x, local_y (top-left origin in viewport), pointer_present, frame_w
    pointer_px: vec4<f32>,
    // frame_w, frame_h, step_x, step_y
    grid_px: vec4<f32>,
    // viewport_w, viewport_h, is_srgb_target, dust_count
    viewport_flags: vec4<f32>,
    // head in columns, sweep strength, completion pulse, padding
    scan: vec4<f32>,
    // left and right in columns, upward brush phase, enabled
    clean: array<vec4<f32>, 9>,
    // empty_backing linear RGB + unused
    empty_backing: vec4<f32>,
    // empty_dot linear RGB + unused
    empty_dot: vec4<f32>,
    // emitter linear RGB + right_edge_px (relative to frame left)
    bands: array<vec4<f32>, 9>,
    // backing linear RGB + unused
    backings: array<vec4<f32>, 9>,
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

fn gamma_from_linear(rgb: vec3<f32>) -> vec3<f32> {
    let c = max(rgb, vec3<f32>(0.0));
    let cutoff = c < vec3<f32>(0.0031308);
    let lower = c * vec3<f32>(12.92);
    let higher = vec3<f32>(1.055) * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(higher, lower, cutoff);
}

fn fresnel(cosine: f32) -> f32 {
    let d = 1.0 - clamp(cosine, 0.0, 1.0);
    let d2 = d * d;
    return F0 + (1.0 - F0) * (d2 * d2 * d);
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

// Return the right edge with the color. Adjacent taps inside this band can
// share the lookup, even when a narrow category occupies part of a column.
fn band_backing_at(sample_x: f32) -> vec4<f32> {
    let used = bar_u.geometry_px.z;
    let empty = vec4<f32>(bar_u.empty_backing.rgb, used);
    if sample_x >= used {
        return empty;
    }
    let x = clamp(sample_x, 0.0, bar_u.grid_px.x - 0.01);
    for (var i = 0; i < 9; i++) {
        let right = bar_u.bands[i].w;
        if x < right {
            return vec4<f32>(bar_u.backings[i].rgb, right);
        }
    }
    return empty;
}

fn led_coverage(local_px: vec2<f32>) -> f32 {
    let pitch = bar_u.grid_px.zw;
    let side = max(1.0, floor(min(pitch.x, pitch.y) * 0.54 + 0.5));
    let offset = abs(fract(local_px / pitch) - vec2<f32>(0.5)) * pitch;
    return 1.0 - smoothstep(-0.6, 0.6, max(offset.x, offset.y) - 0.5 * side);
}

fn sample_empty_grid_light(local_px: vec2<f32>) -> vec3<f32> {
    let clamped = clamp(local_px, vec2<f32>(0.0), bar_u.grid_px.xy - vec2<f32>(0.01));
    let in_dot = led_coverage(clamped);
    return mix(bar_u.empty_backing.rgb, bar_u.empty_dot.rgb, in_dot);
}

fn sample_grid_light(local_px: vec2<f32>, backing: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(local_px, vec2<f32>(0.0), bar_u.grid_px.xy - vec2<f32>(0.01));
    let in_dot = led_coverage(clamped);
    if in_dot == 0.0 {
        return backing;
    }
    var dot_lin = bar_u.empty_dot.rgb;
    if local_px.x < bar_u.geometry_px.z {
        let cell = vec2<i32>(clamped / bar_u.grid_px.zw);
        dot_lin = textureLoad(dot_tex, cell, 0).rgb;
    }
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

fn diffuse_light(hit_local_px: vec2<f32>, scale: f32, interior: vec4<f32>) -> vec3<f32> {
    let d = vec2<f32>(0.76 * scale, 0.76 * scale);
    let dy = vec2<f32>(d.x, -d.y);
    var left = interior;
    if left.w == 0.0 {
        left = band_backing_at(hit_local_px.x - d.x);
    }
    var center = left;
    if hit_local_px.x >= left.w {
        center = band_backing_at(hit_local_px.x);
    }
    var right = center;
    if hit_local_px.x + d.x >= center.w {
        right = band_backing_at(hit_local_px.x + d.x);
    }
    var light = 0.28 * sample_grid_light(hit_local_px, center.rgb);
    light += 0.18 * (
        sample_grid_light(hit_local_px + d, right.rgb)
            + sample_grid_light(hit_local_px - d, left.rgb)
            + sample_grid_light(hit_local_px + dy, right.rgb)
            + sample_grid_light(hit_local_px - dy, left.rgb)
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
            light += bar_u.bands[i].rgb * (0.92 * weight * stroke);
            *core += weight * stroke;
        }
        if right >= x + 0.5 {
            break;
        }
        left = right;
    }
    return light;
}

fn activity_light(local_px: vec2<f32>, filled: f32) -> vec3<f32> {
    let scan = bar_u.scan;
    let cell = local_px / bar_u.grid_px.zw;
    let y = local_px.y / bar_u.grid_px.y;
    let led = led_coverage(local_px);
    if scan.y > 0.0 {
        // A continuous leading edge excites individual LEDs behind it.
        let arc = 1.9 * (y - 0.5) * (y - 0.5);
        let d = scan.x - cell.x - arc;
        let crest = exp2(-19.0 * d * d);
        let halo = exp2(-0.63 * d * d);
        let wake = smoothstep(-0.5, 0.65, d) * exp2(-0.32 * max(d, 0.0));
        let noise = fract(dot(floor(cell), vec2<f32>(0.75488, 0.56984)));
        let blue = vec3<f32>(0.10, 0.55, 1.0);
        let beam = vec3<f32>(0.59, 0.90, 1.0) * crest * 0.68;
        let trail = blue * (0.075 * halo + led * (0.64 * halo + wake * (0.18 + 0.65 * noise)));
        let boundary = (local_px.x - bar_u.geometry_px.z) / bar_u.grid_px.z;
        let finish = scan.z * filled * (0.09 * led + 0.54 * exp2(-0.32 * boundary * boundary));
        return (beam + trail) * scan.y * (1.0 - 0.28 * filled) + blue * finish;
    }
    var light = vec3<f32>(0.0);
    for (var i = 0; i < 9; i++) {
        let clean = bar_u.clean[i];
        if clean.w == 0.0 || cell.x < clean.x - 0.85 {
            break;
        }
        if cell.x > clean.y + 0.85 {
            continue;
        }
        let width = clean.y - clean.x;
        let x = clamp((cell.x - clean.x) / width, 0.0, 1.0);
        let outside = max(clean.x - cell.x, cell.x - clean.y);
        let mask = 1.0 - smoothstep(0.0, 0.85, outside);
        // Match Dissolve::release_time, travelling up from the bottom right.
        let d = clean.z - (0.88 - 0.76 * y + 0.08 * (0.5 - x));
        let brush = exp2(-720.0 * d * d);
        let heat = exp2(-95.0 * d * d);
        let gold = vec3<f32>(1.0, 0.40, 0.044);
        let edge = vec3<f32>(1.0, 0.86, 0.52) * brush * (0.44 + led);
        let fade = smoothstep(0.0, 0.09, min(clean.z, 1.0 - clean.z));
        light = max(light, mask * fade * (edge + gold * heat * (0.14 + 0.72 * led)));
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
    let bevel = 3.4 * scale;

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
    var interior = vec4<f32>(0.0);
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
        outside_filled = smoothstep(-0.5, 0.5, filled_distance);
        emissive = 1.0 - outside_filled;
        radiance *= smoothstep(0.0, 3.0 * scale, filled_distance);
        // A flat pixel farther than the stroke radius from both band edges
        // has zero rim light. The same band also covers all five diffusion
        // samples because their horizontal offset is only 0.76 * scale.
        let reach = half_width + 0.5;
        if filled_distance <= -bevel && filled_distance + half_width <= -reach && x >= reach {
            let band = band_backing_at(x - reach);
            if x + reach <= band.w {
                interior = band;
            }
        }
        if interior.w == 0.0 {
            radiance += band_light(x, half_width, filled_distance + half_width, margin, used, &core);
        }
        if filled_distance <= 0.0 {
            outward = filled_normal;
            distance_to_edge = filled_distance;
        }
    }

    let coverage = 1.0 - smoothstep(-0.6, 0.6, track_distance);
    if coverage > 0.001 {
        let slope = clamp(1.0 + distance_to_edge / bevel, 0.0, 1.0);
        let normal = vec3<f32>(outward.x * slope, -outward.y * slope, sqrt(max(0.0, 1.0 - slope * slope)));

        // At normal incidence all three rays hit the same LED coordinates.
        var hit_g = local_px;
        var path_g = 0.0;
        if slope > 0.0 {
            let ray_g = refract(-VIEW, normal, 1.0 / IOR);
            path_g = (1.25 + 0.65 * normal.z) * scale / max(-ray_g.z, 0.15);
            hit_g += vec2<f32>(ray_g.x, -ray_g.y) * path_g;
        }

        var transmitted = vec3<f32>(0.0);
        if free_width > 0.0 && outside_filled == 1.0 {
            transmitted = diffuse_empty_light(hit_g, scale);
        } else {
            transmitted = diffuse_light(hit_g, scale, interior);
            if slope > 0.0 {
                // Preserve chromatic dispersion on the curved bevel.
                let ray_r = refract(-VIEW, normal, 1.0 / (IOR - 0.020 * slope));
                let ray_b = refract(-VIEW, normal, 1.0 / (IOR + 0.020 * slope));
                let hit_r = local_px + vec2<f32>(ray_r.x, -ray_r.y) * path_g;
                let hit_b = local_px + vec2<f32>(ray_b.x, -ray_b.y) * path_g;
                transmitted.r = diffuse_light(hit_r, scale, vec4<f32>(0.0)).r;
                transmitted.b = diffuse_light(hit_b, scale, vec4<f32>(0.0)).b;
            }
            if free_width > 0.0 && outside_filled > 0.0 {
                transmitted = mix(transmitted, diffuse_empty_light(hit_g, scale), outside_filled);
            }
        }
        transmitted *= 1.0 - 0.82 * core;

        let light_pos = vec2<f32>(-1.0, 1.0) * (extent + vec2<f32>(12.0 * scale));
        let key = vec3<f32>((light_pos.x - p.x) / scale, (light_pos.y + p.y) / scale, 18.0);
        let fill = vec3<f32>((-light_pos.x - p.x) / scale, (-light_pos.y + p.y) / scale, 18.0);
        var cursor_light = 0.0;
        if bar_u.pointer_px.z > 0.0 {
            let to_ptr = vec3<f32>((bar_u.pointer_px.x - pixel.x) / scale, -(bar_u.pointer_px.y - pixel.y) / scale, 42.0);
            cursor_light = 4.0 * reflection(normal, to_ptr, 0.30);
        }
        let fres = fresnel(normal.z);
        let top_bevel_sheen = 0.06 * fres * smoothstep(0.0, 0.85, normal.y);
        let specular = 6.4 * reflection(normal, key, 0.30)
            + 2.2 * reflection(normal, fill, 0.42)
            + cursor_light
            + top_bevel_sheen;

        radiance += coverage * (transmitted * (1.0 - fres) + vec3<f32>(specular));
        if bar_u.scan.y > 0.0 || bar_u.clean[0].w > 0.0 {
            radiance += coverage * activity_light(local_px, emissive);
        }
    }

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
    let pixel = centre + local * (3.0 * radius);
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
    let r2 = dot(in.local, in.local);
    let power = 0.86 * exp(-14.0 * r2) + 0.14 * exp(-4.5 * r2);
    return vec4<f32>(in.emission * power, power);
}

fn bright_sample(at: vec2<f32>) -> vec3<f32> {
    let source = textureSampleLevel(scene_tex, bloom_sampler, at, 0.0);
    let peak = max(source.r, max(source.g, source.b));
    return source.rgb * min(source.a, 1.0) * smoothstep(0.085, 0.46, peak);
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
    // On an even axis the mip texel lands halfway between source texels.
    // Linear filtering already averages the pair. Keep the half-texel
    // offsets on each odd axis, where the destination is rounded down.
    let size = textureDimensions(bloom_tex, 0);
    let odd = size & vec2<u32>(1u);
    if all(odd == vec2<u32>(0u)) {
        return textureSampleLevel(bloom_tex, bloom_sampler, in.uv, 0.0);
    }
    let d = 0.5 * vec2<f32>(odd) / vec2<f32>(size);
    let pair = textureSampleLevel(bloom_tex, bloom_sampler, in.uv + d, 0.0).rgb
        + textureSampleLevel(bloom_tex, bloom_sampler, in.uv - d, 0.0).rgb;
    if any(odd == vec2<u32>(0u)) {
        return vec4<f32>(0.5 * pair, 1.0);
    }
    let other = vec2<f32>(d.x, -d.y);
    let sum = pair + textureSampleLevel(bloom_tex, bloom_sampler, in.uv + other, 0.0).rgb
        + textureSampleLevel(bloom_tex, bloom_sampler, in.uv - other, 0.0).rgb;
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
    let near_glow = scatter(in.uv, 2.0, scale);
    let haze = 0.32 * scatter(in.uv, 5.0, scale)
        + 0.24 * scatter(in.uv, 13.0, scale);
    // Keep the LED gaps dark while letting the outer halo spill past the glass.
    let glow = 0.42 * near_glow + haze * mix(1.65, 0.85, min(source.a, 1.0));
    let edge = min(in.uv, vec2<f32>(1.0) - in.uv) * size;
    let edge_fade = smoothstep(0.0, 6.0 * scale, min(edge.x, edge.y));
    let glow_masked = glow * edge_fade;

    var light = source.rgb + glow_masked;
    let excess = max(light - vec3<f32>(0.72), vec3<f32>(0.0));
    let mapped = min(light, vec3<f32>(0.72)) + 0.28 * excess / (excess + vec3<f32>(0.28));
    light = mix(light, mapped, min(1.0, source.a));

    let glow_energy = max(glow_masked.r, max(glow_masked.g, glow_masked.b));
    let alpha = clamp(max(source.a, 1.0 - exp(-15.0 * glow_energy)), 0.0, 1.0);
    if alpha <= 0.001 {
        return vec4<f32>(0.0);
    }

    let unpremul = light / max(alpha, 0.001);
    let display_rgb = select(unpremul, gamma_from_linear(unpremul), !is_srgb_target);
    return vec4<f32>(display_rgb * alpha, alpha);
}
