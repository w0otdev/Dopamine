struct GlassUniform {
    // min_x, min_y, width, height in physical pixels relative to callback viewport
    rect_px: vec4<f32>,
    // corner_radius_px, bevel_px, dispersion_strength, press_deformation
    params: vec4<f32>,
    // local_x, local_y (top-left origin inside viewport), pointer_present, hover_lift
    pointer_px: vec4<f32>,
    // tint linear RGB + optical density/opacity
    tint_rgba: vec4<f32>,
    // rim linear RGB + specular intensity
    rim_rgba: vec4<f32>,
    // underlying surface/track linear RGB A + split fraction w
    backdrop_a: vec4<f32>,
    // underlying surface/track linear RGB B + mode (0=pill, 1=switch, 2=seg_thumb)
    backdrop_b: vec4<f32>,
    // focus halo linear RGB + focus alpha
    focus_rgba: vec4<f32>,
    // viewport_w, viewport_h, pixels_per_point, is_srgb_target
    viewport_and_flags: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: GlassUniform;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    out.uv = uv;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return out;
}

const F0: f32 = 0.04;
const VIEW: vec3<f32> = vec3<f32>(0.0, 0.0, 1.0);

fn gamma_from_linear_rgb(rgb: vec3<f32>) -> vec3<f32> {
    let clamped = max(rgb, vec3<f32>(0.0));
    let cutoff = clamped < vec3<f32>(0.0031308);
    let lower = clamped * vec3<f32>(12.92);
    let higher = vec3<f32>(1.055) * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(higher, lower, cutoff);
}

fn fresnel_schlick(cos_theta: f32) -> f32 {
    return F0 + (1.0 - F0) * pow(1.0 - clamp(cos_theta, 0.0, 1.0), 5.0);
}

// GGX microfacet specular reflection matching the storage lens physics.
fn ggx_reflection(normal: vec3<f32>, to_light: vec3<f32>, alpha: f32) -> f32 {
    let dist_sq = max(dot(to_light, to_light), 0.0001);
    let falloff = (to_light.z * to_light.z) / dist_sq;
    let light = normalize(to_light);
    let half_vec = normalize(light + VIEW);
    let nl = max(dot(normal, light), 0.0);
    let nv = max(normal.z, 0.001);
    let nh = max(dot(normal, half_vec), 0.0);
    let a2 = alpha * alpha;
    let denom = nh * nh * (a2 - 1.0) + 1.0;
    let ndf = a2 / (3.14159265 * denom * denom);
    let lambda_v = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let lambda_l = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return falloff * nl * ndf * fresnel_schlick(half_vec.z) * 0.5 / max(lambda_v + lambda_l, 0.0001);
}

// Rounded capsule/squircle SDF with analytical outward normal.
fn sd_rounded_box(p: vec2<f32>, half_ext: vec2<f32>, radius: f32, outward: ptr<function, vec2<f32>>) -> f32 {
    let r = min(radius, min(half_ext.x, half_ext.y));
    let q = abs(p) - half_ext + vec2<f32>(r, r);
    let corner = max(q, vec2<f32>(0.0));
    let corner_len = length(corner);
    let signs = vec2<f32>(select(-1.0, 1.0, p.x >= 0.0), select(-1.0, 1.0, p.y >= 0.0));
    if corner_len > 0.0001 {
        *outward = (corner / corner_len) * signs;
    } else if q.x > q.y {
        *outward = vec2<f32>(signs.x, 0.0);
    } else {
        *outward = vec2<f32>(0.0, signs.y);
    }
    return corner_len + min(max(q.x, q.y), 0.0) - r;
}

// Evaluate the physical optical field underneath the glass element.
fn sample_backdrop_field(
    sample_uv: vec2<f32>,
    p: vec2<f32>,
    half_ext: vec2<f32>,
    mode: i32,
) -> vec3<f32> {
    let ny = clamp(sample_uv.y, 0.0, 1.0);
    let nx = clamp(sample_uv.x, 0.0, 1.0);
    if mode == 1 {
        // Switch droplet lens: refracts the actual track underneath (inactive gray <-> active green/blue).
        let track_base = u.backdrop_a.rgb;
        let track_active = u.backdrop_b.rgb;
        let active_t = clamp(u.backdrop_a.w, 0.0, 1.0);
        let track_col = mix(track_base, track_active, active_t);
        let groove = 1.0 - 0.14 * abs(ny * 2.0 - 1.0);
        let sheen = 0.04 * (1.0 - ny);
        return track_col * groove + vec3<f32>(sheen);
    } else if mode == 2 {
        // Segmented glass thumb: refracts the recessed track groove + subtle divider sheen.
        let track_col = u.backdrop_a.rgb;
        let groove = 0.88 + 0.16 * (1.0 - ny);
        let edge_bleed = u.backdrop_b.rgb * (0.12 * smoothstep(0.55, 1.0, abs(nx * 2.0 - 1.0)));
        return track_col * groove + edge_bleed;
    }
    // Mode 0: Floating capsule pill over dark card/footer with subtle ambient vertical gradient.
    let grad = mix(u.backdrop_a.rgb * 1.12, u.backdrop_a.rgb * 0.90, ny);
    let bleed = u.backdrop_b.rgb * (0.18 * (1.0 - abs(nx * 2.0 - 1.0)));
    return grad + bleed;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let vp_size = u.viewport_and_flags.xy;
    let scale = max(u.viewport_and_flags.z, 1.0);
    let is_srgb_target = u.viewport_and_flags.w > 0.5;
    let pixel = in.uv * vp_size;

    let half_ext = 0.5 * u.rect_px.zw;
    let center = u.rect_px.xy + half_ext;
    let p = pixel - center;

    let radius = u.params.x;
    let bevel = max(u.params.y, 1.5 * scale);
    let dispersion = u.params.z;
    let press = clamp(u.params.w, 0.0, 1.0);
    let hover = clamp(u.pointer_px.w, 0.0, 1.0);
    let mode = i32(round(u.backdrop_b.w));
    let master_alpha = clamp(u.tint_rgba.w, 0.0, 1.0);
    if master_alpha <= 0.002 {
        return vec4<f32>(0.0);
    }

    var outward: vec2<f32> = vec2<f32>(0.0, 1.0);
    let d = sd_rounded_box(p, half_ext, radius, &outward);

    if mode == 3 {
        // Frame: only the pill's hairline rim (same anisotropic arc), nothing inside.
        let rim_cov = clamp(0.55 * scale + 0.35 - abs(d + 0.45 * scale), 0.0, 1.0);
        if rim_cov == 0.0 {
            return vec4<f32>(0.0);
        }
        let rim_dir = normalize(vec2<f32>(outward.x, -outward.y));
        let top_arc = pow(max(dot(rim_dir, normalize(vec2<f32>(-0.35, 0.94))), 0.0), 1.8);
        let bot_arc = pow(max(dot(rim_dir, normalize(vec2<f32>(0.35, -0.94))), 0.0), 2.4);
        let luma = 0.006 + 0.040 * top_arc + 0.013 * bot_arc;
        let a = select(gamma_from_linear_rgb(vec3<f32>(luma)).x, luma, is_srgb_target) * rim_cov * master_alpha;
        let c = select(u.rim_rgba.rgb, gamma_from_linear_rgb(u.rim_rgba.rgb), !is_srgb_target);
        return vec4<f32>(c * a, a);
    }
    var out_rgb = vec3<f32>(0.0);
    var out_a = 0.0;

    // Soft optical contact shadow directly below elevated glass (subtle on dark recessed tracks).
    if d > -0.5 {
        let shadow_p = p - vec2<f32>(0.0, (1.1 - 0.45 * press) * scale);
        var shadow_outward = vec2<f32>(0.0, 1.0);
        let sd_shadow = sd_rounded_box(shadow_p, half_ext, radius, &shadow_outward);
        let shadow_spread = (2.6 - 1.0 * press) * scale;
        let rim_strength = max(u.rim_rgba.r, max(u.rim_rgba.g, u.rim_rgba.b));
        let elev = select(0.14 + 0.10 * rim_strength, 0.24, mode != 0);
        let shadow = (1.0 - smoothstep(-0.5, shadow_spread, sd_shadow)) * (elev - 0.10 * press);
        out_a = shadow;
    }

    // Focus ring halo when focused.
    if u.focus_rgba.w > 0.01 {
        let ring_d = abs(d + 0.75 * scale);
        let ring_cov = clamp(0.85 * scale + 0.5 - ring_d, 0.0, 1.0) * u.focus_rgba.w;
        out_rgb = mix(out_rgb, u.focus_rgba.rgb, ring_cov);
        out_a = max(out_a, ring_cov);
    }

    let coverage = 1.0 - smoothstep(-0.55, 0.55, d);
    if coverage > 0.001 {
        // Curved Liquid Glass lens normal across the perimeter bevel.
        let slope = clamp(1.0 + d / bevel, 0.0, 1.0);
        // Smooth dome curvature at the edge so specular arcs wrap organically.
        let curved_slope = sin(slope * 1.5707963) * (0.86 + 0.14 * press);
        let nz = sqrt(max(0.01, 1.0 - curved_slope * curved_slope));
        let normal = normalize(vec3<f32>(outward.x * curved_slope, -outward.y * curved_slope, nz));

        let local_uv = (pixel - u.rect_px.xy) / max(u.rect_px.zw, vec2<f32>(1.0));

        // Snell's Law refraction with RGB chromatic dispersion across the curved glass bevel.
        let ior_g = 1.50;
        let disp_delta = 0.028 * dispersion * (0.5 + 0.5 * curved_slope);
        let ray_r = refract(-VIEW, normal, 1.0 / (ior_g - disp_delta));
        let ray_g = refract(-VIEW, normal, 1.0 / ior_g);
        let ray_b = refract(-VIEW, normal, 1.0 / (ior_g + disp_delta));

        let thickness = (1.5 + 0.9 * normal.z + 0.6 * press) * scale;
        let shift_r = vec2<f32>(ray_r.x, -ray_r.y) * (thickness / max(-ray_r.z, 0.15)) / max(u.rect_px.zw, vec2<f32>(1.0));
        let shift_g = vec2<f32>(ray_g.x, -ray_g.y) * (thickness / max(-ray_g.z, 0.15)) / max(u.rect_px.zw, vec2<f32>(1.0));
        let shift_b = vec2<f32>(ray_b.x, -ray_b.y) * (thickness / max(-ray_b.z, 0.15)) / max(u.rect_px.zw, vec2<f32>(1.0));

        // Multi-tap frosted diffusion + chromatic dispersion.
        let blur_r = vec2<f32>(1.25 * scale) / max(u.rect_px.zw, vec2<f32>(1.0));
        var refracted_r = sample_backdrop_field(local_uv + shift_r, p, half_ext, mode).r * 0.52;
        refracted_r += (sample_backdrop_field(local_uv + shift_r + blur_r, p, half_ext, mode).r
            + sample_backdrop_field(local_uv + shift_r - blur_r, p, half_ext, mode).r) * 0.24;

        var refracted_g = sample_backdrop_field(local_uv + shift_g, p, half_ext, mode).g * 0.52;
        refracted_g += (sample_backdrop_field(local_uv + shift_g + vec2<f32>(blur_r.x, -blur_r.y), p, half_ext, mode).g
            + sample_backdrop_field(local_uv + shift_g - vec2<f32>(blur_r.x, -blur_r.y), p, half_ext, mode).g) * 0.24;

        var refracted_b = sample_backdrop_field(local_uv + shift_b, p, half_ext, mode).b * 0.52;
        refracted_b += (sample_backdrop_field(local_uv + shift_b + blur_r, p, half_ext, mode).b
            + sample_backdrop_field(local_uv + shift_b - blur_r, p, half_ext, mode).b) * 0.24;

        var transmitted = vec3<f32>(refracted_r, refracted_g, refracted_b);

        // Beer-Lambert absorption & optical tinting.
        if mode == 1 {
            // Switch thumb transitions from smooth porcelain glass at rest to clear refractive droplet on press.
            let porcelain = u.tint_rgba.rgb;
            let clear_droplet = mix(transmitted * 1.15, porcelain, 0.24);
            let rest_thumb = mix(transmitted * 0.22, porcelain, 0.94);
            transmitted = mix(rest_thumb, clear_droplet, press);
        } else {
            let tint_strength = u.rim_rgba.w; // 0..1 optical tint opacity
            let absorption = exp(-thickness * 0.08 * (vec3<f32>(1.0) - u.tint_rgba.rgb));
            let body_luma_lift = 1.0 + 0.04 * (1.0 - local_uv.y);
            transmitted = mix(transmitted * absorption, u.tint_rgba.rgb * body_luma_lift, tint_strength);
        }

        // Physical overhead key light + soft lower bounce + live cursor light (true Dark Mode linear scale).
        let key_pos = vec2<f32>(-0.35 * half_ext.x, -half_ext.y - 16.0 * scale);
        let fill_pos = vec2<f32>(0.45 * half_ext.x, half_ext.y + 18.0 * scale);
        let to_key = vec3<f32>((key_pos.x - p.x) / scale, -(key_pos.y - p.y) / scale, 24.0);
        let to_fill = vec3<f32>((fill_pos.x - p.x) / scale, -(fill_pos.y - p.y) / scale, 26.0);

        let fres = fresnel_schlick(normal.z);
        let spec_key = ggx_reflection(normal, to_key, 0.38) * (0.22 + 0.12 * hover) * (1.0 - 0.35 * press);
        let spec_fill = ggx_reflection(normal, to_fill, 0.46) * 0.05;
        var spec_ptr = 0.0;
        if u.pointer_px.z > 0.0 {
            let to_ptr = vec3<f32>((u.pointer_px.x - pixel.x) / scale, -(u.pointer_px.y - pixel.y) / scale, 36.0);
            spec_ptr = ggx_reflection(normal, to_ptr, 0.32) * (0.26 + 0.16 * hover);
        }

        // Anisotropic Apple iOS 26/27 Dark Mode Liquid Glass hairline rim (~8% side, ~26% sRGB top-left arc).
        let rim_cov = clamp(0.55 * scale + 0.35 - abs(d + 0.45 * scale), 0.0, 1.0);
        let rim_dir = normalize(vec2<f32>(outward.x, -outward.y));
        let top_arc = pow(max(dot(rim_dir, normalize(vec2<f32>(-0.35, 0.94))), 0.0), 1.8);
        let bot_arc = pow(max(dot(rim_dir, normalize(vec2<f32>(0.35, -0.94))), 0.0), 2.4);
        let rim_scale = select(1.0, 0.72 + 1.15 * press, mode == 1);
        let rim_intensity = (0.006 + 0.040 * top_arc + 0.013 * bot_arc)
            * (1.0 + 0.45 * hover)
            * (1.0 - 0.30 * press)
            * rim_scale;
        let top_sheen = fres * (0.014 + 0.028 * smoothstep(0.15, 0.9, normal.y));
        let rim_light = u.rim_rgba.rgb * rim_cov * rim_intensity;

        let glass_linear = transmitted * (1.0 - fres * 0.30)
            + vec3<f32>(spec_key + spec_fill + spec_ptr + top_sheen) * u.rim_rgba.rgb
            + rim_light;

        out_rgb = mix(out_rgb, glass_linear, coverage);
        out_a = max(out_a, coverage);
    }

    let final_rgb = select(out_rgb, gamma_from_linear_rgb(out_rgb), !is_srgb_target);
    // Fade the complete control once, including its rim and shadow.
    return vec4<f32>(final_rgb * out_a, out_a) * master_alpha;
}
