#ifdef GL_ES
precision highp float;
precision highp int;
#endif

in vec2 uv;
out vec4 fragColor;
uniform sampler2D scene;
uniform sampler2D bloom;
uniform bool extract;
uniform float scale;

// Threshold before downsampling so isolated, subpixel sparks retain their energy.
vec3 bright(vec2 at) {
    vec4 source = textureLod(scene, at, 0.0);
    float peak = max(source.r, max(source.g, source.b));
    return source.rgb * min(source.a, 1.0) * smoothstep(0.11, 0.55, peak);
}

// A separable tent reconstructed with four bilinear samples at each scale.
vec3 scatter(float radius) {
    vec2 size = vec2(textureSize(bloom, 0));
    float level = max(0.0, log2(radius * scale * 0.5));
    vec2 d = 0.5 * exp2(level) / size;
    return 0.25 * (textureLod(bloom, uv + d, level).rgb +
                   textureLod(bloom, uv - d, level).rgb +
                   textureLod(bloom, uv + vec2(d.x, -d.y), level).rgb +
                   textureLod(bloom, uv + vec2(-d.x, d.y), level).rgb);
}

void main() {
    vec2 size = vec2(textureSize(scene, 0));
    if (extract) {
        vec2 d = 0.5 / size;
        vec3 light = bright(uv + d) + bright(uv - d) +
                     bright(uv + vec2(d.x, -d.y)) + bright(uv + vec2(-d.x, d.y));
        fragColor = vec4(0.25 * light, 1.0);
        return;
    }

    vec4 source = textureLod(scene, uv, 0.0);
    vec3 light = source.rgb;
    vec3 glow = 0.34 * scatter(2.0) + 0.22 * scatter(4.5) + 0.14 * scatter(10.0);
    vec2 edge = min(uv, 1.0 - uv) * size;
    light += glow * smoothstep(0.0, 6.0 * scale, min(edge.x, edge.y));

    // Soft highlight roll-off, followed by the single display conversion.
    vec3 excess = max(light - 0.72, vec3(0.0));
    vec3 mapped = min(light, vec3(0.72)) + 0.28 * excess / (excess + 0.28);
    light = mix(light, mapped, min(1.0, source.a));
    fragColor = vec4(pow(light, vec3(1.0 / 2.2)), 1.0);
}
