//! GLSL programs for the visual effects: rounded window corners, borders and drop shadows.

use smithay::backend::renderer::gles::{
    GlesError, GlesPixelProgram, GlesRenderer, GlesTexProgram, UniformName, UniformType,
};

/// Texture shader used in place of smithay's default one for window surfaces.
/// It clips the texture to the window geometry with rounded corners.
const ROUNDED_TEXTURE: &str = r#"
//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform vec2 geo_size;
uniform float radius;
// Maps texture coordinates to coordinates normalized to the window geometry.
uniform mat3 input_to_geo;

float rounding_alpha(vec2 p, vec2 size, float r) {
    vec2 center;
    if (p.x < r && p.y < r) {
        center = vec2(r, r);
    } else if (p.x > size.x - r && p.y < r) {
        center = vec2(size.x - r, r);
    } else if (p.x > size.x - r && p.y > size.y - r) {
        center = vec2(size.x - r, size.y - r);
    } else if (p.x < r && p.y > size.y - r) {
        center = vec2(r, size.y - r);
    } else {
        return 1.0;
    }
    float dist = distance(p, center);
    return 1.0 - smoothstep(r - 0.5, r + 0.5, dist);
}

void main() {
    vec3 geo = input_to_geo * vec3(v_coords, 1.0);
    vec4 color = texture2D(tex, v_coords);

#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif

    if (geo.x < 0.0 || geo.x > 1.0 || geo.y < 0.0 || geo.y > 1.0) {
        // Outside the window geometry, e.g. client-drawn shadows.
        color = vec4(0.0);
    } else {
        color = color * rounding_alpha(geo.xy * geo_size, geo_size, radius);
    }

    color = color * alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
"#;

/// Filled rounded rectangle, or a rounded ring when `border > 0`.
const ROUNDED_RECT: &str = r#"
precision highp float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform vec4 color;
uniform float radius;
uniform float border;

float rounded_box(vec2 p, vec2 half_size, float r) {
    vec2 q = abs(p) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    vec2 half_size = size * 0.5;
    vec2 p = v_coords * size - half_size;
    float a = clamp(0.5 - rounded_box(p, half_size, radius), 0.0, 1.0);
    if (border > 0.0) {
        float inner = rounded_box(p, half_size - border, max(radius - border, 0.0));
        a = a * clamp(inner + 0.5, 0.0, 1.0);
    }
    vec4 c = vec4(color.rgb * color.a, color.a) * a * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        c = vec4(0.0, 0.2, 0.0, 0.2) + c * 0.8;
#endif
    gl_FragColor = c;
}
"#;

/// Gaussian-blurred rounded box shadow (Evan Wallace's analytic approximation).
/// The shadowed rectangle itself is cut out so translucent windows stay clean.
const SHADOW: &str = r#"
precision highp float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform vec4 color;
// x, y, width, height of the casting rectangle inside this element.
uniform vec4 rect;
uniform float radius;
uniform float sigma;

vec2 erf2(vec2 x) {
    vec2 s = sign(x);
    vec2 a = abs(x);
    x = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    x *= x;
    return s - s / (x * x);
}

float gaussian(float x, float s) {
    return exp(-(x * x) / (2.0 * s * s)) / (2.5066282746 * s);
}

float shadow_x(float x, float y, float s, float corner, vec2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.0);
    float curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    vec2 integral = 0.5 + 0.5 * erf2((x + vec2(-curved, curved)) * (0.7071067812 / s));
    return integral.y - integral.x;
}

float rounded_box_shadow(vec2 lower, vec2 upper, vec2 point, float s, float corner) {
    vec2 center = (lower + upper) * 0.5;
    vec2 half_size = (upper - lower) * 0.5;
    point -= center;

    float low = point.y - half_size.y;
    float high = point.y + half_size.y;
    float start = clamp(-3.0 * s, low, high);
    float end = clamp(3.0 * s, low, high);

    float step = (end - start) / 4.0;
    float y = start + step * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
        value += shadow_x(point.x, point.y - y, s, corner, half_size) * gaussian(y, s) * step;
        y += step;
    }
    return value;
}

float rounded_box(vec2 p, vec2 half_size, float r) {
    vec2 q = abs(p) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    vec2 p = v_coords * size;
    float a = rounded_box_shadow(rect.xy, rect.xy + rect.zw, p, sigma, radius);

    vec2 half_size = rect.zw * 0.5;
    float inside = clamp(0.5 - rounded_box(p - rect.xy - half_size, half_size, radius), 0.0, 1.0);
    a = a * (1.0 - inside);

    vec4 c = vec4(color.rgb * color.a, color.a) * a * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        c = vec4(0.0, 0.2, 0.0, 0.2) + c * 0.8;
#endif
    gl_FragColor = c;
}
"#;

#[derive(Debug, Clone)]
pub struct Shaders {
    pub rounded_texture: GlesTexProgram,
    pub rounded_rect: GlesPixelProgram,
    pub shadow: GlesPixelProgram,
}

impl Shaders {
    pub fn compile(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        let rounded_texture = renderer.compile_custom_texture_shader(
            ROUNDED_TEXTURE,
            &[
                UniformName::new("geo_size", UniformType::_2f),
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("input_to_geo", UniformType::Matrix3x3),
            ],
        )?;
        let rounded_rect = renderer.compile_custom_pixel_shader(
            ROUNDED_RECT,
            &[
                UniformName::new("color", UniformType::_4f),
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("border", UniformType::_1f),
            ],
        )?;
        let shadow = renderer.compile_custom_pixel_shader(
            SHADOW,
            &[
                UniformName::new("color", UniformType::_4f),
                UniformName::new("rect", UniformType::_4f),
                UniformName::new("radius", UniformType::_1f),
                UniformName::new("sigma", UniformType::_1f),
            ],
        )?;
        Ok(Self {
            rounded_texture,
            rounded_rect,
            shadow,
        })
    }
}
