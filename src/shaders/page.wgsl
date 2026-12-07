// High-quality page scaling.
//
// The CPU picks the mip level so that, at that level, we downscale by < 2x (or upscale).
// This pass then does a footprint-aware Lanczos-2 filter in *linear light* (the texture is
// sRGB, so loads return linear values), plus an optional unsharp mask computed from the
// same taps, plus brightness / contrast / gamma in display space.

struct Params {
    // x,y: destination size in physical pixels; z: mip level; w: mode (0 = bilinear, 1 = HQ)
    p0: vec4<f32>,
    // x: sharpen amount, y: brightness (-1..1), z: contrast (0..2, 1 = none), w: gamma (1 = none)
    p1: vec4<f32>,
    // x: 1 if the render target is *not* sRGB (we must encode ourselves)
    // y: total shrink factor (source width / destination width, all mip levels together)
    p2: vec4<f32>,
};

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> P: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Full-viewport triangle; egui sets the viewport to the callback rect.
@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: VsOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

const PI: f32 = 3.14159265;

fn sinc(x: f32) -> f32 {
    if (abs(x) < 1e-4) { return 1.0; }
    let px = PI * x;
    return sin(px) / px;
}

fn lanczos2(x: f32) -> f32 {
    if (abs(x) >= 2.0) { return 0.0; }
    return sinc(x) * sinc(x * 0.5);
}

fn load(c: vec2<i32>, lvl: i32, size: vec2<i32>) -> vec4<f32> {
    return textureLoad(tex, clamp(c, vec2<i32>(0), size - vec2<i32>(1)), lvl);
}

fn to_srgb(l: vec3<f32>) -> vec3<f32> {
    let lo = l * 12.92;
    let hi = 1.055 * pow(max(l, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, l <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let lvl = i32(P.p0.z);
    let size_u = textureDimensions(tex, lvl);
    let size = vec2<i32>(size_u);
    let sizef = vec2<f32>(size_u);
    let dst = P.p0.xy;
    let src_pos = in.uv * sizef - 0.5; // texel-centre space

    var color: vec4<f32>;
    if (P.p0.w < 0.5) {
        // bilinear (for comparison)
        let b = floor(src_pos);
        let f = src_pos - b;
        let i = vec2<i32>(b);
        let a = mix(load(i, lvl, size), load(i + vec2<i32>(1, 0), lvl, size), f.x);
        let c = mix(load(i + vec2<i32>(0, 1), lvl, size), load(i + vec2<i32>(1, 1), lvl, size), f.x);
        color = mix(a, c, f.y);
    } else {
        // Texels per output pixel. When downscaling, stretch the kernel to cover the
        // footprint (<= 2 texels, guaranteed by mip selection) so we never alias.
        let scale = max(sizef / dst, vec2<f32>(1.0));
        let radius = 2.0 * scale;
        let lo = vec2<i32>(floor(src_pos - radius)) + vec2<i32>(1);
        let hi = vec2<i32>(floor(src_pos + radius));
        var acc = vec4<f32>(0.0);
        var wsum = 0.0;
        var blur = vec4<f32>(0.0);
        var bsum = 0.0;
        // at most 8x8 taps
        for (var y = lo.y; y <= min(hi.y, lo.y + 7); y = y + 1) {
            let dy = (f32(y) - src_pos.y) / scale.y;
            let wy = lanczos2(dy);
            for (var x = lo.x; x <= min(hi.x, lo.x + 7); x = x + 1) {
                let dx = (f32(x) - src_pos.x) / scale.x;
                let w = lanczos2(dx) * wy;
                let t = load(vec2<i32>(x, y), lvl, size);
                acc = acc + t * w;
                wsum = wsum + w;
                let g = exp(-(dx * dx + dy * dy) * 0.9); // ~1 px gaussian for unsharp mask
                blur = blur + t * g;
                bsum = bsum + g;
            }
        }
        color = acc / max(wsum, 1e-5);
        let b = blur / max(bsum, 1e-5);
        color = color + (color - b) * P.p1.x;
        color = clamp(color, vec4<f32>(0.0), vec4<f32>(1.0));
    }

    // Tone adjustments in display (sRGB) space, which is where people judge them.
    var s = to_srgb(color.rgb);

    // Line weight. Averaging in linear light is right for photos, but when a scan is
    // shrunk a lot, thin black ink lines turn into light grey pixels and the drawing looks
    // faded. From about 1.6x shrink on, deepen the in-between greys a little (white stays
    // white, black stays black). Colour areas are left alone.
    let shrink = P.p2.y;
    var k = smoothstep(1.6, 3.5, shrink);
    let sat = max(s.r, max(s.g, s.b)) - min(s.r, min(s.g, s.b));
    k = k * (1.0 - smoothstep(0.08, 0.25, sat));
    s = pow(clamp(s, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 + 0.4 * k));
    s = (s - 0.5) * P.p1.z + 0.5 + P.p1.y;
    s = pow(clamp(s, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / P.p1.w));

    var out = s;
    if (P.p2.x < 0.5) {
        out = to_linear(s); // sRGB target re-encodes on write
    }
    return vec4<f32>(out, color.a);
}
