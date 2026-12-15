#ifdef GL_ES
precision highp float;
precision highp int;
#endif

in vec2 uv;
out vec4 fragColor;
uniform sampler2D backdrop;
uniform vec4 bands[9];    // emitter RGB and right edge in physical pixels
uniform vec4 geometryPx;  // pixels per point, capture margin, used width, cap radius
uniform vec3 pointerPx;   // bottom-left origin, z indicates pointer presence

const float IOR = 1.50;
const float F0 = ((IOR - 1.0) / (IOR + 1.0)) * ((IOR - 1.0) / (IOR + 1.0));
const vec3 VIEW = vec3(0.0, 0.0, 1.0);

// Decode the egui framebuffer once. The scene stays linear through bloom.
vec3 readLight(vec2 at) {
    return pow(textureLod(backdrop, at, 0.0).rgb, vec3(2.2));
}

float fresnel(float cosine) {
    return F0 + (1.0 - F0) * pow(1.0 - clamp(cosine, 0.0, 1.0), 5.0);
}

// GGX reflection from a point source with inverse-square attenuation.
float reflection(vec3 normal, vec3 toLight, float alpha) {
    float falloff = toLight.z * toLight.z / dot(toLight, toLight);
    vec3 light = normalize(toLight);
    vec3 halfVector = normalize(light + VIEW);
    float nl = max(dot(normal, light), 0.0);
    float nv = max(normal.z, 0.001);
    float nh = max(dot(normal, halfVector), 0.0);
    float a2 = alpha * alpha;
    float denom = nh * nh * (a2 - 1.0) + 1.0;
    float distribution = a2 / (3.14159265 * denom * denom);
    float lambdaV = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    float lambdaL = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    return falloff * nl * distribution * fresnel(halfVector.z) * 0.5 / (lambdaV + lambdaL);
}

float rimCoverage(float distancePx, float halfWidth) {
    return clamp(halfWidth + 0.5 - abs(distancePx), 0.0, 1.0);
}

// Each join has one stroke centred on the byte boundary. Integrate both
// colours across this pixel, including bands narrower than a single pixel.
vec3 bandLight(float x, float halfWidth, float rimDistance, out float core) {
    float rim = rimCoverage(rimDistance, halfWidth);
    vec3 light = vec3(0.0);
    float left = 0.0;
    core = 0.0;
    for (int i = 0; i < 9; ++i) {
        float right = bands[i].w;
        if (right <= left) {
            continue;
        }
        // The curved contour owns the outside edges.
        float a = left > 0.0 ? left : -geometryPx.y;
        float b = right < geometryPx.z ? right : right + geometryPx.y;
        float lo = max(x - 0.5, a);
        float hi = min(x + 0.5, b);
        if (hi > lo) {
            float weight = hi - lo;
            float stroke = rim;
            // End the dividers on the centreline of the curved rim.
            if (rimDistance < 0.0) {
                float interior = max(0.0, min(hi, b - halfWidth) - max(lo, a + halfWidth));
                stroke = max(rim, 1.0 - interior / weight);
            }
            light += pow(bands[i].rgb, vec3(2.2)) * (0.64 * weight * stroke);
            core += weight * stroke;
        }
        if (right >= x + 0.5) {
            break;
        }
        left = right;
    }
    return light;
}

float roundedDistance(vec2 p, vec2 extent, float radius, out vec2 outward) {
    vec2 q = abs(p) - extent + radius;
    vec2 corner = max(q, 0.0);
    float len = length(corner);
    outward = corner * sign(p) / max(len, 0.001);
    return len + min(max(q.x, q.y), 0.0) - radius;
}

// Refracted footprint of each LED. Bloom is computed from the lit scene.
vec3 diffuseLight(vec2 hit, vec2 size, float scale) {
    vec2 dx = vec2(0.76, 0.76) * scale / size;
    vec2 dy = vec2(dx.x, -dx.y);
    vec3 light = 0.28 * readLight(hit);
    light += 0.18 * (readLight(hit + dx) + readLight(hit - dx) +
                     readLight(hit + dy) + readLight(hit - dy));
    float peak = max(light.r, max(light.g, light.b));
    return light * (1.0 + 0.65 * smoothstep(0.18, 0.85, peak));
}

void main() {
    vec2 size = vec2(textureSize(backdrop, 0));
    vec2 pixel = uv * size;
    vec2 p = pixel - 0.5 * size;
    float scale = geometryPx.x;
    float margin = geometryPx.y;
    vec2 extent = 0.5 * size - margin;
    float x = pixel.x - margin;
    float used = clamp(geometryPx.z, 0.0, 2.0 * extent.x);
    float freeWidth = 2.0 * extent.x - used;
    float radius = geometryPx.w;
    float halfWidth = max(0.5, 0.8 * scale);

    // The track clips the whole grid. The coloured lens ends at the last
    // occupied byte, even when the rest of the drive is empty.
    float trackRadius = used > 0.0 ? radius : 5.0 * scale;
    if (p.x > 0.0 && freeWidth > 0.0) {
        trackRadius = min(5.0 * scale, freeWidth);
    }
    vec2 outward;
    float trackDistance = roundedDistance(p, extent, trackRadius, outward);
    if (trackDistance >= margin) {
        fragColor = vec4(readLight(uv), 0.0);
        return;
    }

    float distanceToEdge = trackDistance;
    float core = 0.0;
    float emissive = 0.0;
    float cornerCut = 0.0;
    float trackRim = trackDistance + halfWidth;
    float overheadRim = 1.0 + 0.45 * smoothstep(-0.2, 0.9, p.y / max(extent.y, 1.0));
    vec3 radiance = vec3(0.036 * overheadRim * rimCoverage(trackRim, halfWidth));
    if (used > 0.0 && x < used + margin) {
        vec2 filledExtent = vec2(0.5 * used, extent.y);
        vec2 filledPos = vec2(x - filledExtent.x, p.y);
        vec2 filledNormal;
        float filledDistance = roundedDistance(filledPos, filledExtent, radius, filledNormal);
        emissive = 1.0 - smoothstep(-0.5, 0.5, filledDistance);
        radiance *= smoothstep(0.0, 3.0 * scale, filledDistance);
        radiance += bandLight(x, halfWidth, filledDistance + halfWidth, core);
        if (filledDistance <= 0.0) {
            outward = filledNormal;
            distanceToEdge = filledDistance;
        }
        if (freeWidth > 0.0 && x > used - radius && x <= used) {
            cornerCut = smoothstep(-0.6, 0.6, filledDistance);
        }
    }

    // Sample the exposed card just past the rectangular mesh at the rounded corners.
    float coverage = 1.0 - smoothstep(-0.6, 0.6, trackDistance);
    if (coverage < 1.0) {
        float cardY = 0.5 + sign(p.y) * (extent.y + 1.0) / size.y;
        bool insideMesh = all(lessThan(abs(p), extent));
        radiance += (1.0 - coverage) * readLight(insideMesh ? vec2(uv.x, cardY) : uv);
    }
    if (coverage > 0.0) {
        float bevel = 3.4 * scale;
        float slope = clamp(1.0 + distanceToEdge / bevel, 0.0, 1.0);
        vec3 normal = vec3(outward * slope, sqrt(max(0.0, 1.0 - slope * slope)));

        // Refract the actual dot matrix through the curved air/glass interface.
        vec3 ray = refract(-VIEW, normal, 1.0 / IOR);
        float path = (1.25 + 0.65 * normal.z) * scale / -ray.z;
        vec2 hit = uv + ray.xy * path / size;
        vec3 transmitted = diffuseLight(hit, size, scale);
        if (cornerCut > 0.0) {
            // Sample the free substrate on the outermost row, between LEDs.
            vec2 gutter = vec2(size.x - margin - 0.5, margin + 0.5);
            transmitted = mix(transmitted, readLight(gutter / size), cornerCut);
        }
        transmitted *= 1.0 - 0.82 * core;
        vec2 lightPos = vec2(-1.0, 1.0) * (extent + 12.0 * scale);
        vec3 key = vec3((lightPos - p) / scale, 18.0);
        vec3 fill = vec3((-lightPos - p) / scale, 18.0);
        vec3 toPointer = vec3((pointerPx.xy - pixel) / scale, 42.0);
        float topBevelSheen = 0.06 * fresnel(normal.z) * smoothstep(0.0, 0.85, normal.y);
        float specular = 6.4 * reflection(normal, key, 0.30) +
                         2.2 * reflection(normal, fill, 0.42) +
                         4.0 * pointerPx.z * reflection(normal, toPointer, 0.30) +
                         topBevelSheen;
        radiance += coverage * (transmitted * (1.0 - fresnel(normal.z)) + vec3(specular));
    }
    fragColor = vec4(radiance, emissive);
}
