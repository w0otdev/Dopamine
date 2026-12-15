#ifdef GL_ES
precision highp float;
precision highp int;
#endif

uniform vec4 particles[128]; // two vec4s per spark, 64 sparks per draw
uniform vec4 viewportPx;     // size, pixels per point, margin
out vec2 local;
out vec3 emission;

void main() {
    int base = (gl_VertexID / 6) * 2;
    vec4 grain = particles[base];
    vec4 pigment = particles[base + 1];
    int vertex = gl_VertexID % 6;
    local = vec2(vertex == 1 || vertex == 4 || vertex == 5 ? 1.0 : -1.0,
                 vertex == 2 || vertex == 3 || vertex == 5 ? 1.0 : -1.0);

    float scale = viewportPx.z;
    vec2 centre = viewportPx.ww + grain.xy * scale;
    float radius = max(0.65, grain.z * scale * 0.5);
    vec2 pixel = centre + local * (2.0 * radius);
    gl_Position = vec4((pixel / viewportPx.xy * 2.0 - 1.0) * vec2(1.0, -1.0), 0.0, 1.0);
    emission = mix(pigment.rgb, vec3(1.0), 0.24 * pigment.a) * grain.w;
}
