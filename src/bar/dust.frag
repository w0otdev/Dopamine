#ifdef GL_ES
precision highp float;
#endif

in vec2 local;
in vec3 emission;
out vec4 fragColor;

void main() {
    float power = exp(-6.0 * dot(local, local));
    fragColor = vec4(emission * power, 1.0);
}
