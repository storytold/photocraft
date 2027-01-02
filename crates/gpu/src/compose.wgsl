// PhotoCraft GPU compositor kernels.
//
// Every pass renders one chunk of the canvas into a straight-alpha RGBA32F accumulator, reading
// its inputs with `textureLoad` at the same pixel. Effect-map kernels (`fs_m*`) render
// single-channel maps over a layer's effect region instead (`chunk` = the region). The functions mirror `photocraft-compose`
// (the CPU reference) operation for operation; keep them in sync.

struct Chunk {
    origin: vec2<i32>,
    size: vec2<i32>,
};

struct Op {
    mode: i32,
    kind: i32,
    flags: u32,
    _pad0: u32,
    opacity: f32,
    mask_density: f32,
    mask_default: f32,
    fill: f32,       // layer Fill for fs_blend (psblend::composite_fill); 1 elsewhere
    tex_origin: vec2<i32>,
    tex_size: vec2<i32>,
    mask_origin: vec2<i32>,
    mask_size: vec2<i32>,
    color: vec4<f32>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    p2: vec4<f32>,
    p3: vec4<f32>,
    map_origin: vec2<i32>,
    map_size: vec2<i32>,
    p4: vec4<f32>,
    // fs_layerbatch's third extra layer and the rest of its second (see `batch_layer`); zero
    // elsewhere. With them the record fills its 256-byte stride.
    q0: vec4<f32>,
    q1: vec4<f32>,
    q2: vec4<f32>,
    q3: vec4<f32>,
    q4: vec4<f32>,
};

const F_MASK: u32 = 1u;          // layer has an enabled mask
const F_MASK_TEX: u32 = 2u;      // mask pixels live in `mask_tex`
const F_TEX: u32 = 4u;           // layer pixels live in `layer_tex`
const F_GRADIENT: u32 = 8u;      // gradient fill (stops in `lut_tex`)
const F_KNOCKOUT: u32 = 16u;     // effect paint: the layer knocks out the coverage (drop shadow)
const F_NO_LAYER: u32 = 32u;    // effect merge: A already holds the layer (only the opacity mix)
const F_OUTLINE: u32 = 131072u;      // outside strokes: filled shape outline (effects::outline_share)
const F_VECTOR: u32 = 64u;       // effect paint: shape layer (outside stroke never inside)
const F_ATOP: u32 = 128u;        // effect merge: clipped layer over an opaque base
const F_GATE: u32 = 256u;        // effect paint: coverage only inside the layer's shape
const F_REL: u32 = 512u;         // effect paint: coverage relative to the layer's alpha
const F_STROKE_OUT: u32 = 1024u; // effect paint: outside stroke band
const F_FIRST: u32 = 2048u;      // outside strokes: nothing accumulated yet
const F_CHANNELS: u32 = 4096u;   // lerp: per-channel weights in p0 (channel restrictions)
const F_LAB: u32 = 65536u;      // Lab document: Normal mixes in CIELAB
const F_HDR: u32 = 262144u;     // 32-bit float document: HDR blends and Exposure retain values above 1
const F_EIGHT_BIT: u32 = 33554432u; // 8-bit RGB document: Darker / Lighter Color compare whole levels
const F_QUANT: u32 = 32768u;    // lerp: A rounded to p0.x steps (adjustment results, integer docs)
const F_ADD_DIFF: u32 = 16384u;  // lerp: A + opacity * (B - C) premultiplied (clips on pass-through groups, knockout); p0.x: gate on the shape in layer_tex (knockout)
const F_MIX_C: u32 = 4194304u;   // lerp: A mixed towards B by C's alpha * opacity (knockout); p0.y: keep A's alpha at most; p0.z: individually blended clipped layers and masks hiding effects (B where C >= 1, else the clamped mix even at 0; with p0.x, C is an F_COVER record, its opacity already applied; with p0.w, A untouched where C covers nothing: masks hiding effects); p0.x without p0.z: knockout over an F_COVER record, mixing wherever the coverage is not empty
const F_BLEND_IF: u32 = 524288u; // lerp: B back towards A by the Blend If ranges in p0..p3
const F_REPLACE: u32 = 2097152u; // effect paint: Normal inside/center stroke replaces A by its coverage
const F_TEXT_GAMMA: u32 = 8192u; // blend / atop / fx merge: type layer, mix coverage at gamma p4.w
const F_LAYER_SHAPE: u32 = 1048576u; // fx merge: B is the shape; layer = its colour at fill p0.x inside it × its alpha
const F_SHAPELESS: u32 = 8388608u;   // blend / layer blend: Transparency Shapes Layer off, special eight (content alpha joins Fill; coverage = opacity × mask)
const F_COVER: u32 = 16777216u;      // content: coverage record, k = alpha × mask × opacity (r: k >= 1, g: k <= 0, b: (1 − k) × 1024, a: k × 1024)
const F_PREMERGE: u32 = 67108864u;   // fx merge / fx stroke: premerged layer (B already holds backdrop; mix A towards B by layer_tex.a)

@group(0) @binding(0) var<uniform> chunk: Chunk;
@group(0) @binding(1) var<uniform> op: Op;
@group(1) @binding(0) var tex_a: texture_2d<f32>;
@group(1) @binding(1) var tex_b: texture_2d<f32>;
@group(1) @binding(2) var layer_tex: texture_2d<f32>;
@group(1) @binding(3) var mask_tex: texture_2d<f32>;
@group(1) @binding(4) var lut_tex: texture_2d<f32>;
@group(1) @binding(5) var tex_c: texture_2d<f32>;
@group(1) @binding(6) var map_tex: texture_2d<f32>;
@group(1) @binding(7) var pat_tex: texture_2d<f32>;

// The full-chunk triangle's vertex stage lives in `vertex_shader` (kit.rs): one entry point per
// pipeline build job, so no two threads share a compiled vertex shader.
struct VOut { @builtin(position) pos: vec4<f32> };

fn local(pos: vec4<f32>) -> vec2<i32> { return vec2<i32>(floor(pos.xy)); }
fn doc_px(p: vec2<i32>) -> vec2<i32> { return chunk.origin + p; }

fn inside(p: vec2<i32>, size: vec2<i32>) -> bool {
    return p.x >= 0 && p.y >= 0 && p.x < size.x && p.y < size.y;
}

// Rust's f32::round (half away from zero) for non-negative inputs.
fn round_half_up(x: f32) -> f32 { return floor(x + 0.5); }
fn rem_euclid(x: f32, m: f32) -> f32 { return x - floor(x / m) * m; }

fn mask_value(d: vec2<i32>) -> f32 {
    if ((op.flags & F_MASK) == 0u) {
        return 1.0;
    }
    var v = op.mask_default;
    if ((op.flags & F_MASK_TEX) != 0u) {
        let m = d - op.mask_origin;
        if (inside(m, op.mask_size)) {
            v = textureLoad(mask_tex, m, 0).r;
        }
    }
    if ((op.flags & (F_COVER | F_HDR)) == (F_COVER | F_HDR)) {
        // LayerMask::values_into applies density only below 1. With a normalized mask and
        // density, 1 minus the rounded loss is a multiple of 2^-24: below a loss of 0.5 that
        // is the result's f32 spacing, and above it the loss already lies on that grid.
        // Round and subtract in units of 2^-24 so the backend cannot fuse the subtraction
        // with the density multiplication and change whether coverage is full or partial.
        if (op.mask_density >= 1.0) { return v; }
        let loss = op.mask_density * (1.0 - v);
        if (loss >= 0.0 && loss <= 1.0) {
            let steps = u32(round(loss * 16777216.0));
            return f32(16777216u - steps) * (1.0 / 16777216.0);
        }
    }
    return 1.0 - op.mask_density * (1.0 - v);
}

fn lut(row: i32, v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0) * 4095.0;
    let i = i32(floor(x));
    let j = min(i + 1, 4095);
    let f = x - f32(i);
    return textureLoad(lut_tex, vec2(i, row), 0).r * (1.0 - f) + textureLoad(lut_tex, vec2(j, row), 0).r * f;
}

fn gray(c: vec3<f32>) -> f32 { return 0.299 * c.r + 0.587 * c.g + 0.114 * c.b; }

// ---- blend modes (photocraft_color::blend + compose::psblend) ------------------------------

const M_NORMAL: i32 = 1;
const M_DISSOLVE: i32 = 2;

// Backdrop extremes within EDGE of 0 / 1 count as exact (psblend::EDGE): composited values that
// should be 1 come out a rounding step below it, which would flip Color Burn's corner case.
const EDGE: f32 = 1e-4;
fn color_burn(cb: f32, cs: f32) -> f32 {
    if (cb >= 1.0 - EDGE) { return 1.0; }
    if (cs <= 0.0) { return 0.0; }
    return 1.0 - min((1.0 - cb) / cs, 1.0);
}
fn color_dodge(cb: f32, cs: f32) -> f32 {
    if (cb <= EDGE) { return 0.0; }
    if (cs >= 1.0) { return 1.0; }
    return min(cb / (1.0 - cs), 1.0);
}
fn hard_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) { return cb * 2.0 * cs; }
    let s = 2.0 * cs - 1.0;
    return cb + s - cb * s;
}
// The W3C curve, as Photoshop: D(cb) is the cubic below a quarter, sqrt above it (#8804).
fn soft_light_ps(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) { return 2.0 * cb * cs + cb * cb * (1.0 - 2.0 * cs); }
    let b = max(cb, 0.0);
    var d = sqrt(b);
    if (b <= 0.25) { d = ((16.0 * b - 12.0) * b + 4.0) * b; }
    return 2.0 * cb * (1.0 - cs) + d * (2.0 * cs - 1.0);
}
fn vivid_light_ps(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) {
        if (cs <= 0.0) { return 0.0; }
        return 1.0 - min((1.0 - cb) / (2.0 * cs), 1.0);
    }
    if (cs >= 1.0) { return 1.0; }
    return min(cb / (2.0 * (1.0 - cs)), 1.0);
}
fn vivid_light_generic(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) {
        if (cb >= 1.0 - EDGE) { return 1.0; }
        if (cs <= 0.0) { return 0.0; }
        return 1.0 - min((1.0 - cb) / (2.0 * cs), 1.0);
    }
    if (cb <= EDGE) { return 0.0; }
    if (cs >= 1.0) { return 1.0; }
    return min(cb / (2.0 * (1.0 - cs)), 1.0);
}

// f32::MAX exactly. The decimal 3.40282347e38 is just above it: naga rounds it down, but browsers'
// WebGPU compiler rejects it, which left the web app without a GPU compositor.
const F32_MAX: f32 = 0x1.fffffep+127f;

// FXC (the DX12 compiler between naga's HLSL and the driver) stops following a switch this size
// once every case returns: "error X3507: 'blend_channel': Not all control paths return a value",
// and then no compositor pipeline builds — the whole session composites on the CPU. Each case
// assigns instead; the one return at the end is what FXC's flow analysis can follow.
fn blend_channel(mode: i32, cb: f32, cs: f32) -> f32 {
    // Linear Dodge / Divide clip at 1 at integer depths, at f32::MAX in 32-bit documents.
    let hi = select(1.0, F32_MAX, (op.flags & F_HDR) != 0u);
    var r = cs;                                                 // Normal, Dissolve, PassThrough
    switch mode {
        case 3: { r = min(cb, cs); }                            // Darken
        case 4: { r = cb * cs; }                                // Multiply
        case 5: { r = color_burn(cb, cs); }                     // ColorBurn
        case 6: { r = max(cb + cs - 1.0, 0.0); }                // LinearBurn
        case 8: { r = max(cb, cs); }                            // Lighten
        case 9: { r = cb + cs - cb * cs; }                      // Screen
        case 10: { r = color_dodge(cb, cs); }                   // ColorDodge
        case 11: { r = min(cb + cs, hi); }                      // LinearDodge
        case 13: { r = hard_light(cs, cb); }                    // Overlay
        case 14: { r = soft_light_ps(cb, cs); }                 // SoftLight
        case 15: { r = hard_light(cb, cs); }                    // HardLight
        case 16: { r = vivid_light_ps(cb, cs); }                // VividLight (Photoshop)
        case 17: { r = clamp(cb + 2.0 * cs - 1.0, 0.0, 1.0); }  // LinearLight
        case 18: {                                              // PinLight
            if (cs <= 0.5) { r = min(cb, 2.0 * cs); } else { r = max(cb, 2.0 * cs - 1.0); }
        }
        case 19: {                                              // HardMix (Photoshop)
            r = select(0.0, 1.0, vivid_light_generic(cb, cs) >= 0.5 - 1e-6);
        }
        case 20: { r = abs(cb - cs); }                          // Difference
        case 21: { r = cb + cs - 2.0 * cb * cs; }               // Exclusion
        case 22: { r = max(cb - cs, 0.0); }                     // Subtract
        case 23: {                                              // Divide
            if (cs <= 0.0) { r = select(1.0, 0.0, cb <= 0.0); } else { r = min(cb / cs, hi); }
        }
        case 28: {                                              // Reflect
            if (cs >= 1.0) { r = 1.0; } else { r = min(cb * cb / (1.0 - cs), 1.0); }
        }
        case 29: {                                              // Glow
            if (cb >= 1.0) { r = 1.0; } else { r = min(cs * cs / (1.0 - cb), 1.0); }
        }
        case 30: { r = 1.0 - abs(1.0 - cb - cs); }               // Negation
        case 31: {                                              // XOR (8-bit channel operation)
            let b = u32(floor(clamp(cb, 0.0, 1.0) * 255.0 + 0.5));
            let s = u32(floor(clamp(cs, 0.0, 1.0) * 255.0 + 0.5));
            r = f32(b ^ s) / 255.0;
        }
        case 32: {                                              // Paint.NET Color Burn
            if (cs <= 0.0) { r = 0.0; } else { r = max(1.0 - (1.0 - cb) / cs, 0.0); }
        }
        case 33: {                                              // Paint.NET Color Dodge
            if (cs >= 1.0) { r = 1.0; } else { r = min(cb / (1.0 - cs), 1.0); }
        }
        default: { r = cs; }
    }
    return r;
}

fn lum(c: vec3<f32>) -> f32 { return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b; }

// photocraft_color::blend::clip_color: towards grey until within 0..top; a luminosity outside
// that range has no in-gamut colour (and max − lum is rounding noise), so it gives its grey.
fn clip_color(c: vec3<f32>, top: f32) -> vec3<f32> {
    let l = lum(c);
    let n = min(min(c.r, c.g), c.b);
    let x = max(max(c.r, c.g), c.b);
    var out = c;
    if (n < 0.0) {
        let d = l - n;
        if (l > 0.0 && d > 0.0) { out = l + (out - l) * l / d; } else { out = vec3(l); }
    }
    if (x > top) {
        let d = x - l;
        if (l < top && d > 0.0) { out = l + (out - l) * (top - l) / d; } else { out = vec3(l); }
    }
    return out;
}
fn set_lum(c: vec3<f32>, l: f32, top: f32) -> vec3<f32> { return clip_color(c + (l - lum(c)), top); }
fn sat(c: vec3<f32>) -> f32 { return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b); }
fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mx = max(max(c.r, c.g), c.b);
    let mn = min(min(c.r, c.g), c.b);
    if (mx > mn) { return (c - mn) * s / (mx - mn); }
    return vec3(0.0);
}

// What Darker Color and Lighter Color compare: `lum`, or on 8-bit documents
// photocraft_color::blend::level_lum, with the same arithmetic: the luminosity is rounded once to
// a whole level, a half rounding down (#24420). Integers, as float division is not exact. Half-float
// accumulation leaves these 8-bit compares to the CPU (Compositor::check_accumulation).
fn color_lum(c: vec3<f32>) -> f32 {
    if ((op.flags & F_EIGHT_BIT) == 0u) { return lum(c); }
    let s = clamp(c, vec3(0.0), vec3(1.0)) * 255.0;
    let sixteenths = u32(floor(dot(s, vec3(30.0, 59.0, 11.0)) * 16.0 + 0.5));
    return f32((sixteenths + 799u) / 1600u);
}

// color_lum of a source: on 8-bit documents, of the 8-bit pixel nearest it, as
// photocraft_color::blend::blend_rgb_8bit (only the backdrop keeps its fractions).
fn source_lum(c: vec3<f32>) -> f32 {
    if ((op.flags & F_EIGHT_BIT) == 0u) { return lum(c); }
    // floor plus the fraction's own test, like the CPU's round(): adding 0.5 first rounds a
    // value just below a half level up in f32.
    let s = clamp(c, vec3(0.0), vec3(1.0)) * 255.0;
    return color_lum((floor(s) + select(vec3(0.0), vec3(1.0), fract(s) >= vec3(0.5))) / 255.0);
}

fn blend_rgb(mode: i32, cb: vec3<f32>, cs: vec3<f32>) -> vec3<f32> {
    // blend_rgb_within: 32-bit documents keep values above 1 (f32::MAX).
    let top = select(1.0, F32_MAX, (op.flags & F_HDR) != 0u);
    switch mode {
        case 24: { return set_lum(set_sat(cs, sat(cb)), lum(cb), top); } // Hue
        case 25: { return set_lum(set_sat(cb, sat(cs)), lum(cb), top); } // Saturation
        case 26: { return set_lum(cs, lum(cb), top); }                  // Color
        case 27: { return set_lum(cb, lum(cs), top); }                  // Luminosity
        case 7: { return select(cb, cs, source_lum(cs) < color_lum(cb)); }  // DarkerColor
        case 12: { return select(cb, cs, source_lum(cs) > color_lum(cb)); } // LighterColor
        default: {
            return vec3(blend_channel(mode, cb.r, cs.r), blend_channel(mode, cb.g, cs.g), blend_channel(mode, cb.b, cs.b));
        }
    }
}

fn composite(mode: i32, b: vec4<f32>, s: vec4<f32>, opacity: f32) -> vec4<f32> {
    let ab = b.a;
    let as_ = s.a * opacity;
    if (as_ <= 0.0) { return b; }
    if ((op.flags & F_LAB) != 0u && mode == M_NORMAL && ab > 0.0) {
        // psblend::composite on Lab documents: Normal mixes in CIELAB.
        let ao = as_ + ab * (1.0 - as_);
        let m = srgb_to_lab(b.rgb) * (ab * (1.0 - as_) / ao) + srgb_to_lab(s.rgb) * (as_ / ao);
        return vec4(lab_to_srgb(m), ao);
    }
    let bl = blend_rgb(mode, b.rgb, s.rgb);
    let ao = as_ + ab * (1.0 - as_);
    if (ao <= 0.0) { return vec4(0.0); }
    let rgb = ((1.0 - as_) * ab * b.rgb + (1.0 - ab) * as_ * s.rgb + as_ * ab * bl) / ao;
    return vec4(rgb, ao);
}

// `psblend::text_encode` / `text_decode`: linear light raised to 1 / gamma.
fn text_enc(c: vec3<f32>, g: f32) -> vec3<f32> {
    let l = vec3(srgb_to_linear(max(c.r, 0.0)), srgb_to_linear(max(c.g, 0.0)), srgb_to_linear(max(c.b, 0.0)));
    return pow(l, vec3(1.0 / g));
}
fn text_dec(v: vec3<f32>, g: f32) -> vec3<f32> {
    let l = pow(max(v, vec3(0.0)), vec3(g));
    return vec3(linear_to_srgb(l.r), linear_to_srgb(l.g), linear_to_srgb(l.b));
}

// `psblend::composite_gamma`: coverage mixed in the text blending space (type layers, 1.45).
fn composite_g(mode: i32, b: vec4<f32>, s: vec4<f32>, opacity: f32, gamma_on: bool) -> vec4<f32> {
    if (!gamma_on) { return composite(mode, b, s, opacity); }
    let ab = b.a;
    let as_ = s.a * opacity;
    if (as_ <= 0.0) { return b; }
    let bl = blend_rgb(mode, b.rgb, s.rgb);
    let ao = as_ + ab * (1.0 - as_);
    if (ao <= 0.0) { return vec4(0.0); }
    let g = op.p4.w; // psblend::text_gamma
    let pw = (1.0 - as_) * ab * text_enc(b.rgb, g) + (1.0 - ab) * as_ * text_enc(s.rgb, g) + as_ * ab * text_enc(bl, g);
    return vec4(text_dec(pw / ao, g), ao);
}

// psblend::fill_is_special: Color Burn, Linear Burn, Color Dodge, Linear Dodge, Vivid Light,
// Linear Light, Hard Mix, Difference (mode_index 5, 6, 10, 11, 16, 17, 19, 20).
fn fill_is_special(mode: i32) -> bool {
    return mode == 5 || mode == 6 || mode == 10 || mode == 11 || mode == 16 || mode == 17 || mode == 19 || mode == 20;
}

// psblend::composite_fill, with a single blend_rgb call (fs_blend's only composite: every
// inlined blend_rgb copy grows the shader, and WARP compiles it slowly). Normal modes take Fill
// as coverage; below 100% Fill the special eight blend a source pulled toward the mode's neutral
// colour (Hard Mix: (cb - f(1 - cs)) / (1 - f)) at `opacity`, Fill staying coverage over
// transparency. Lab documents mix Normal in CIELAB; type layers mix in the text gamma space.
fn composite_fill(mode: i32, b: vec4<f32>, s: vec4<f32>, opacity: f32, fill: f32, gamma_on: bool) -> vec4<f32> {
    // The same code as fs_layerbatch_normal, so a layer gives the same bits whichever pass
    // draws it (a render resumed from the prefix cache splits runs differently).
    if (mode == M_NORMAL && !gamma_on && (op.flags & F_LAB) == 0u) { return composite_normal_fill(b, s, opacity, fill); }
    let f = clamp(fill, 0.0, 1.0);
    let special = f < 1.0 && fill_is_special(mode);
    let ab = b.a;
    var over = s.a * opacity;
    var alone = over * f;
    if (!special) { over = alone; }
    if (over <= 0.0) { return b; }
    let ao = ab + (1.0 - ab) * alone;
    if (ao <= 0.0) { return vec4(0.0); }
    if (!special && !gamma_on && (op.flags & F_LAB) != 0u && mode == M_NORMAL && ab > 0.0) {
        let m = srgb_to_lab(b.rgb) * (ab * (1.0 - over) / ao) + srgb_to_lab(s.rgb) * (over / ao);
        return vec4(lab_to_srgb(m), ao);
    }
    var neutral = 0.0;
    if (mode == 5 || mode == 6) { neutral = 1.0; }
    if (mode == 16 || mode == 17) { neutral = 0.5; }
    var cs = s.rgb;
    if (special) { cs = vec3(neutral) + (s.rgb - vec3(neutral)) * f; }
    var bl = blend_rgb(mode, b.rgb, cs);
    if (special && mode == 19) { bl = clamp((b.rgb - f * (vec3(1.0) - s.rgb)) / (1.0 - f), vec3(0.0), vec3(1.0)); }
    let wb = ab * (1.0 - over) / ao;
    let wbs = ab * over / ao;
    let ws = (1.0 - ab) * alone / ao;
    if (!gamma_on) { return vec4(wb * b.rgb + wbs * bl + ws * s.rgb, ao); }
    let g = op.p4.w;
    return vec4(text_dec(wb * text_enc(b.rgb, g) + wbs * text_enc(bl, g) + ws * text_enc(s.rgb, g), g), ao);
}

// composite_fill for Normal outside Lab documents and without text gamma: Fill is plain coverage
// and the blend is the source. Kept apart so fs_layerbatch_normal doesn't carry every other
// mode's code, which costs registers and so pixels in flight.
fn composite_normal_fill(b: vec4<f32>, s: vec4<f32>, opacity: f32, fill: f32) -> vec4<f32> {
    let ab = b.a;
    let over = s.a * opacity * clamp(fill, 0.0, 1.0);
    if (over <= 0.0) { return b; }
    let ao = ab + (1.0 - ab) * over;
    if (ao <= 0.0) { return vec4(0.0); }
    let wb = ab * (1.0 - over) / ao;
    let wbs = ab * over / ao;
    let ws = (1.0 - ab) * over / ao;
    return vec4(wb * b.rgb + wbs * s.rgb + ws * s.rgb, ao);
}

// photocraft_color::convert::{srgb_to_lab, lab_to_srgb} (D50, Bradford to sRGB).
const D50: vec3<f32> = vec3(0.96422, 1.0, 0.82521);
fn lab_f(t: f32) -> f32 {
    if (t > 0.008856452) { return pow(t, 1.0 / 3.0); }   // (6/29)^3
    return t / 0.12841855 + 0.13793103;                    // 3 (6/29)^2, 4/29
}
fn lab_finv(t: f32) -> f32 {
    if (t > 0.20689656) { return t * t * t; }             // 6/29
    return 0.12841855 * (t - 0.13793103);
}
fn srgb_to_lab(c: vec3<f32>) -> vec3<f32> {
    let lin = vec3(srgb_to_linear(c.r), srgb_to_linear(c.g), srgb_to_linear(c.b));
    let x = (0.436074 * lin.r + 0.385064 * lin.g + 0.143080 * lin.b) / D50.x;
    let y = (0.222504 * lin.r + 0.716878 * lin.g + 0.060618 * lin.b) / D50.y;
    let z = (0.013932 * lin.r + 0.097104 * lin.g + 0.714173 * lin.b) / D50.z;
    let fx = lab_f(x);
    let fy = lab_f(y);
    let fz = lab_f(z);
    return vec3(116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz));
}
fn lab_to_srgb(lab: vec3<f32>) -> vec3<f32> {
    let fy = (lab.x + 16.0) / 116.0;
    let fx = fy + lab.y / 500.0;
    let fz = fy - lab.z / 200.0;
    let xyz = vec3(lab_finv(fx) * D50.x, lab_finv(fy) * D50.y, lab_finv(fz) * D50.z);
    let r = 3.133856 * xyz.x - 1.616867 * xyz.y - 0.490615 * xyz.z;
    let g = -0.978768 * xyz.x + 1.916142 * xyz.y + 0.033454 * xyz.z;
    let b = 0.071945 * xyz.x - 0.228991 * xyz.y + 1.405243 * xyz.z;
    return vec3(linear_to_srgb(clamp(r, 0.0, 1.0)), linear_to_srgb(clamp(g, 0.0, 1.0)), linear_to_srgb(clamp(b, 0.0, 1.0)));
}

fn dissolve_noise(d: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(d.x) * 0x8da6b343u) ^ (bitcast<u32>(d.y) * 0xd8163841u) ^ 0x9e3779b9u;
    h = h ^ (h >> 15u);
    h = h * 0x2c1b3c6du;
    h = h ^ (h >> 12u);
    return f32(h & 0xffffu) / 65536.0;
}

// ---- adjustments (compose::adjust) ----------------------------------------------------------

fn srgb_to_linear(v: f32) -> f32 {
    if (v <= 0.04045) { return v / 12.92; }
    return pow((v + 0.055) / 1.055, 2.4);
}
fn linear_to_srgb(v: f32) -> f32 {
    if (v <= 0.0031308) { return v * 12.92; }
    return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}
fn t_decode(v: f32, g: f32) -> f32 {
    if (g <= 0.0) { return srgb_to_linear(max(v, 0.0)); }
    return pow(max(v, 0.0), g);
}
fn t_encode(v: f32, g: f32) -> f32 {
    if (g <= 0.0) { return linear_to_srgb(max(v, 0.0)); }
    return pow(max(v, 0.0), 1.0 / g);
}

// Match compose::adjust::vibrance_lin (#26731). VIBRANCE_BOOST packs the ordinary shadow
// coefficients in b0.xyz and the skin coefficients in b0.w and b1.xyz.
fn vibrance_lin(c: vec3<f32>, v: f32, b0: vec4<f32>, b1: vec3<f32>) -> vec3<f32> {
    let mx = max(max(c.r, c.g), c.b);
    let mn = min(min(c.r, c.g), c.b);
    if (mx <= 0.0 || mx - mn <= 1e-9) { return c; }
    let t = 1.0 - mn / mx;
    let x = 1.0 - t;
    let z = max(1.0 - mx, 0.0);
    let shape = t * x * (2.0 - t + t * t) * mx * z;
    var t2: f32;
    var v2: f32;
    if (v < 0.0) {
        let a = -v;
        let shadow = max(1.0 - mx * 16.0, 0.0);
        let reduced = t * (1.0 - a / 4.0) * (1.0 - a + a * t * (1.0 + t) / 2.0);
        t2 = reduced * (1.0 + v * shadow * shadow);
        v2 = mx - a * shape;
    } else {
        let d = mx - mn;
        var h: f32;
        if (mx == c.r) { h = rem_euclid((c.g - c.b) / d, 6.0); }
        else if (mx == c.g) { h = (c.b - c.r) / d + 2.0; }
        else { h = (c.r - c.g) / d + 4.0; }
        h = h * 60.0;
        var w = 0.0;
        if (h <= 30.0) { w = 1.0; }
        else if (h < 45.0) { w = (45.0 - h) / 15.0; }
        else if (h >= 300.0) { w = (h - 300.0) / 60.0; }
        let ordinary = 0.85 * t + x * (0.14 + z * (0.17 + v * (b0.x - b0.y * t + b0.z * z)));
        let skin = 0.83 * t + x * (t * (b0.w * v - b1.x) + z * (b1.y * v + b1.z * t));
        let boost = max(ordinary + w * (skin - ordinary), 0.0);
        t2 = min(t + v * t * x * boost, 1.0);
        v2 = mx + v / 4.0 * shape;
    }
    let m2 = v2 * (1.0 - t2);
    let k = (v2 - m2) / (mx - mn);
    return vec3(m2) + (c - vec3(mn)) * k;
}

fn rgb_to_hsl(c: vec3<f32>) -> vec3<f32> {
    let mx = max(max(c.r, c.g), c.b);
    let mn = min(min(c.r, c.g), c.b);
    let l = (mx + mn) / 2.0;
    if (abs(mx - mn) < 1e-7) { return vec3(0.0, 0.0, l); }
    let d = mx - mn;
    var s: f32;
    if (l > 0.5) { s = d / (2.0 - mx - mn); } else { s = d / (mx + mn); }
    var h: f32;
    if (mx == c.r) {
        h = rem_euclid((c.g - c.b) / d, 6.0);
    } else if (mx == c.g) {
        h = (c.b - c.r) / d + 2.0;
    } else {
        h = (c.r - c.g) / d + 4.0;
    }
    return vec3(h / 6.0, s, l);
}

// compose::adjust::hue_saturation_in at 8/16 bits.
fn scale_saturation(v: f32, s: f32) -> f32 {
    if (s > 0.0) { return v / max(1.0 - s, 1.0 / 512.0); }
    return v * (1.0 + s);
}

// compose::adjust::color::hdr_saturation_factor, in whole numbers.
fn hdr_saturation_factor(s: f32) -> f32 {
    if (s <= 0.0) { return 1.0 - floor(-s * 256.0 + 1e-4) / 256.0; }
    let steps = min(u32(floor(s * 254.0 + 1e-4)), 254u);
    return f32(min(65280u / (255u - steps), 32767u)) / 256.0;
}

fn hue_ch(p: f32, q: f32, t0: f32) -> f32 {
    let t = rem_euclid(t0, 1.0);
    if (t < 1.0 / 6.0) { return p + (q - p) * 6.0 * t; }
    if (t < 0.5) { return q; }
    if (t < 2.0 / 3.0) { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
    return p;
}
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> vec3<f32> {
    if (s <= 0.0) { return vec3(l); }
    var q: f32;
    if (l < 0.5) { q = l * (1.0 + s); } else { q = l + s - l * s; }
    let p = 2.0 * l - q;
    return vec3(hue_ch(p, q, h + 1.0 / 3.0), hue_ch(p, q, h), hue_ch(p, q, h - 1.0 / 3.0));
}

fn posterize(v: f32, n: f32) -> f32 {
    let x = round_half_up(clamp(v, 0.0, 1.0) * 255.0);
    // The byte path expands the five-bit bin by repeating its top bits (#25892).
    if (n == 32.0 && (op.flags & F_HDR) == 0u) {
        let k = u32(x) >> 3u;
        return f32((k << 3u) | (k >> 2u)) / 255.0;
    }
    let bin = min(floor(x * n / 256.0), n - 1.0);
    return floor(bin * 255.0 / (n - 1.0)) / 255.0;
}

// compose::adjust::posterize_in at 16 bits: bins of the 16-bit sample, landing on 8-bit levels
// through a 16-bit step. Every product and sum here is a whole number below 2^24, exact in f32;
// 16-bit layers reach the GPU as half floats, though, so a sample within their precision of a
// bin's edge can land in the neighbouring bin (the CPU, which exports, is exact).
fn posterize16(v: f32, n: f32) -> f32 {
    let x = floor(clamp(v, 0.0, 1.0) * 32768.0 + 0.5);
    let bin = min(floor(x * n / 32768.0), n - 1.0);
    let step = floor(bin * 32768.0 / (n - 1.0));
    return floor((step * 255.0 + 16384.0) / 32768.0) / 255.0;
}

// Document pixel being adjusted (for ordered dither).
var<private> adj_px: vec2<i32>;

fn lut_at(i: i32) -> f32 {
    return textureLoad(lut_tex, vec2(i % 4096, i / 4096), 0).r;
}

fn lut3(n: i32, r: i32, g: i32, b: i32) -> vec3<f32> {
    let i = ((b * n + g) * n + r) * 3;
    return vec3(lut_at(i), lut_at(i + 1), lut_at(i + 2));
}

// The 4x4 Bayer matrix (rows 0 8 2 10 / 12 4 14 6 / 3 11 1 9 / 15 7 13 5), built from the bits of x ^ y and y
// rather than read from an array: GLSL ES on Mali refuses an array with no precision (#23355).
fn bayer4(p: vec2<i32>) -> f32 {
    let x = p.x & 3;
    let y = p.y & 3;
    let d = x ^ y;
    let m = ((d & 1) << 3) | ((y & 1) << 2) | (((d >> 1) & 1) << 1) | ((y >> 1) & 1);
    return (f32(m) + 0.5) / 16.0 - 0.5;
}

// Component `i` (0..15) of the four vectors `a`, `b`, `c`, `d` read in order: an array index without an array
// (#23355).
fn pick16(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, i: u32) -> f32 {
    let k = i % 4u;
    switch (i / 4u) {
        case 0u: { return a[k]; }
        case 1u: { return b[k]; }
        case 2u: { return c[k]; }
        default: { return d[k]; }
    }
}

// compose::adjust::grain: seeded monochrome noise fixed to the document pixel grid.
fn grain_hash(i: i32, j: i32, seed: u32) -> f32 {
    var v = (bitcast<u32>(i) * 0x8da6b343u) ^ (bitcast<u32>(j) * 0xd8163841u) ^ (seed * 0xcb1ab31fu);
    v ^= v >> 13u;
    v *= 0x5bd1e995u;
    v ^= v >> 15u;
    return f32(v >> 8u) / 16777216.0;
}

fn grain_value(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = floor(x);
    let y0 = floor(y);
    let tx = x - x0;
    let ty = y - y0;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let i = i32(x0);
    let j = i32(y0);
    let top = grain_hash(i, j, seed) + (grain_hash(i + 1, j, seed) - grain_hash(i, j, seed)) * sx;
    let bottom = grain_hash(i, j + 1, seed) + (grain_hash(i + 1, j + 1, seed) - grain_hash(i, j + 1, seed)) * sx;
    // Same spread at every position in the cell (compose::adjust::grain::value_noise).
    let ax = (1.0 - sx) * (1.0 - sx) + sx * sx;
    let ay = (1.0 - sy) * (1.0 - sy) + sy * sy;
    return (top + (bottom - top) * sy - 0.5) / sqrt(ax * ay);
}

fn grain_octave(inv_cell: f32, seed: u32) -> f32 {
    if (inv_cell == 1.0) {
        return grain_hash(adj_px.x, adj_px.y, seed) - 0.5;
    }
    let pos = vec2<f32>(adj_px) * inv_cell;
    return grain_value(pos.x, pos.y, seed);
}

// p0 = (amount, inverse coarse cell, roughness, inverse fine cell).
fn grain_noise(p0: vec4<f32>, seed: u32) -> f32 {
    let coarse = grain_octave(p0.y, seed) * 2.0;
    let fine = grain_octave(p0.w, seed + 7u);
    return coarse + (fine - coarse) * p0.z;
}

fn grain(c: vec3<f32>, p0: vec4<f32>, p1: vec4<f32>, hdr: bool) -> vec3<f32> {
    if (p0.x <= 0.0 || all(c == vec3(0.0)) || all(c == vec3(1.0))) { return c; }
    var e = c;
    if (hdr) { e = sign(c) * pow(abs(c), vec3(1.0 / 2.2)); }
    let l = lum(e);
    let k = p0.x * clamp(21.0 * min(abs(l), abs(1.0 - l)), 0.0, 1.0);
    let seed = u32(p1.x) | (u32(p1.y) << 16u);
    let o = e + vec3(grain_noise(p0, seed) * k);
    if (hdr) { return sign(o) * pow(abs(o), vec3(2.2)); }
    return clamp(o, vec3(0.0), vec3(1.0));
}

fn gradient_dither(p: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(p.x) * 0x8da6b343u) ^ (bitcast<u32>(p.y) * 0xd8163841u) ^ 0x9e3779b9u;
    h = h ^ (h >> 15u);
    h = h * 0x2c1b3c6du;
    h = h ^ (h >> 12u);
    let a = f32(h & 0xffffu) / 65536.0 - 0.5;
    let b = f32((h >> 16u) & 0xffffu) / 65536.0 - 0.5;
    return a + 0.38 * b;
}

// compose::adjust::lut3d_sample
fn color_lookup(c: vec3<f32>, n: i32, tetra: bool) -> vec3<f32> {
    let m = f32(n - 1);
    let pos = clamp(c, vec3(0.0), vec3(1.0)) * m;
    let i0 = min(vec3<i32>(floor(pos)), vec3(n - 2));
    let f = pos - vec3<f32>(i0);
    let r = i0.x;
    let g = i0.y;
    let b = i0.z;
    if (tetra) {
        let c000 = lut3(n, r, g, b);
        let c111 = lut3(n, r + 1, g + 1, b + 1);
        if (f.x > f.y) {
            if (f.y > f.z) {
                return (1.0 - f.x) * c000 + (f.x - f.y) * lut3(n, r + 1, g, b) + (f.y - f.z) * lut3(n, r + 1, g + 1, b) + f.z * c111;
            } else if (f.x > f.z) {
                return (1.0 - f.x) * c000 + (f.x - f.z) * lut3(n, r + 1, g, b) + (f.z - f.y) * lut3(n, r + 1, g, b + 1) + f.y * c111;
            }
            return (1.0 - f.z) * c000 + (f.z - f.x) * lut3(n, r, g, b + 1) + (f.x - f.y) * lut3(n, r + 1, g, b + 1) + f.y * c111;
        }
        if (f.z > f.y) {
            return (1.0 - f.z) * c000 + (f.z - f.y) * lut3(n, r, g, b + 1) + (f.y - f.x) * lut3(n, r, g + 1, b + 1) + f.x * c111;
        } else if (f.z > f.x) {
            return (1.0 - f.y) * c000 + (f.y - f.z) * lut3(n, r, g + 1, b) + (f.z - f.x) * lut3(n, r, g + 1, b + 1) + f.x * c111;
        }
        return (1.0 - f.y) * c000 + (f.y - f.x) * lut3(n, r, g + 1, b) + (f.x - f.z) * lut3(n, r + 1, g + 1, b) + f.z * c111;
    }
    let c00 = mix(lut3(n, r, g, b), lut3(n, r + 1, g, b), f.x);
    let c10 = mix(lut3(n, r, g + 1, b), lut3(n, r + 1, g + 1, b), f.x);
    let c01 = mix(lut3(n, r, g, b + 1), lut3(n, r + 1, g, b + 1), f.x);
    let c11 = mix(lut3(n, r, g + 1, b + 1), lut3(n, r + 1, g + 1, b + 1), f.x);
    return mix(mix(c00, c10, f.y), mix(c01, c11, f.y), f.z);
}

// One Selective Color range: its CMYK percentages (LUT row 0, 4 per range) weighted by `w`.
fn selective_row(r: i32, w: f32, c: vec3<f32>, relative: bool) -> vec3<f32> {
    let k = lut_at(r * 4 + 3) / 100.0;
    let a = vec3(lut_at(r * 4), lut_at(r * 4 + 1), lut_at(r * 4 + 2)) / 100.0;
    // Black compounds with the ink (a + k + a·k); relative scales by the ink present (1 − c).
    var d = a + k + a * k;
    if (relative) {
        d = d * (1.0 - c);
    }
    // Clamped to what the ink can take: −ink … 1 − ink, i.e. c − 1 … c, with 0 always inside
    // so out-of-range (32-bit) samples are not moved by zero sliders.
    d = min(max(d, min(c - 1.0, vec3(0.0))), max(c, vec3(0.0)));
    return select(vec3(0.0), d * w, w > 0.0);
}

// compose::adjust::selective_color (ranges × CMYK percentages in LUT row 0). Written without
// loops: FXC (D3D12) aborts compiling loops with dynamic indexing inside `adjust`'s switch.
fn selective_color(c: vec3<f32>, relative: bool) -> vec3<f32> {
    let mx = max(max(c.r, c.g), c.b);
    let mn = min(min(c.r, c.g), c.b);
    let md = c.r + c.g + c.b - mx - mn;
    var delta = selective_row(0, select(0.0, mx - md, c.r >= mx), c, relative);
    delta += selective_row(1, select(0.0, md - mn, c.b <= mn), c, relative);
    delta += selective_row(2, select(0.0, mx - md, c.g >= mx), c, relative);
    delta += selective_row(3, select(0.0, md - mn, c.r <= mn), c, relative);
    delta += selective_row(4, select(0.0, mx - md, c.b >= mx), c, relative);
    delta += selective_row(5, select(0.0, md - mn, c.g <= mn), c, relative);
    delta += selective_row(6, max((mn - 0.5) * 2.0, 0.0), c, relative);
    delta += selective_row(7, clamp(1.0 - abs(mx - 0.5) - abs(mn - 0.5), 0.0, 1.0), c, relative);
    delta += selective_row(8, max((0.5 - mx) * 2.0, 0.0), c, relative);
    return clamp(c - delta, vec3(0.0), vec3(1.0));
}

// Exposure on one channel (p = exposure scale, offset, gamma, transfer gamma). Per channel, not a
// loop over `c[i]`: FXC aborts on that inside `adjust`'s switch.
fn exposure(v: f32, p: vec4<f32>) -> f32 {
    if ((op.flags & F_HDR) != 0u) {
        let lin = v * p.x + p.y;
        if (p.z == 1.0) { return lin; }
        return sign(lin) * pow(abs(lin), 1.0 / p.z);
    }
    if (p.x == 1.0 && p.y == 0.0 && p.z == 1.0) { return v; }
    let lin = pow(max(t_decode(v, p.w) * p.x + p.y, 0.0), 1.0 / p.z);
    if (p.w == 2.2) { return clamp(exposure_encode(lin), 0.0, 1.0); }
    return clamp(t_encode(lin, p.w), 0.0, 1.0);
}

// compose::adjust::exposure_encode: the 2.2 power with a linear toe near black.
fn exposure_encode(v: f32) -> f32 {
    if (v < 2.44e-4) { return max(v, 0.0) * 93.4; }
    return pow(v, 1.0 / 2.2);
}

// Mirrors compose::adjust::levels_float; coefficients are master, R, G, B in LUT row 0.
fn levels_float(record: i32, v: f32) -> f32 {
    let base = record * 5;
    let range = lut_at(base + 1) - lut_at(base);
    // An empty or reversed input range is a threshold at the black point (#25750).
    if (!(range > 0.000001)) {
        return lut_at(base + 3) + select(0.0, 1.0, v > lut_at(base)) * (lut_at(base + 4) - lut_at(base + 3));
    }
    let t = (v - lut_at(base)) / range;
    let mapped = sign(t) * pow(abs(t), 1.0 / lut_at(base + 2));
    return lut_at(base + 3) + mapped * (lut_at(base + 4) - lut_at(base + 3));
}

fn tone_channel(row: i32, v: f32, identity: f32, extrapolate: f32) -> f32 {
    if (identity > 0.5) { return v; }
    // Mirrors compose::adjust::lut_extended: past 0..1 along the end segments' slopes, measured
    // over TONE_SLOPE_SPAN (16) table steps.
    if (extrapolate > 0.5 && abs(v) <= 3.0e38) {
        if (v < 0.0) {
            let a = textureLoad(lut_tex, vec2(0, row), 0).r;
            let b = textureLoad(lut_tex, vec2(16, row), 0).r;
            return a + v * (b - a) * (4095.0 / 16.0);
        }
        if (v > 1.0) {
            let a = textureLoad(lut_tex, vec2(4079, row), 0).r;
            let b = textureLoad(lut_tex, vec2(4095, row), 0).r;
            return b + (v - 1.0) * (b - a) * (4095.0 / 16.0);
        }
    }
    return lut(row, v);
}

// compose::adjust::temperature_tint::on_grid for its 33-level grid: 8 levels a step, the last
// (248 to 255) 7.
fn tt_grid(v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0) * 255.0;
    return select(31.0 + (x - 248.0) / 7.0, x / 8.0, x <= 248.0) / 32.0;
}

fn adjust(c: vec3<f32>) -> vec3<f32> {
    let hdr = (op.flags & F_HDR) != 0u;
    let p0 = op.p0;
    let p1 = op.p1;
    let p2 = op.p2;
    let p3 = op.p3;
    switch op.kind {
        case 1: { return 1.0 - c; }                                            // Invert
        case 2: {                                                              // Threshold (compose::adjust::threshold_white)
            // p0.x = 8-bit level; p0.y = 1: 8-bit levels, 2: 16-bit samples against p0.z, 0: float.
            // The weighted sums over whole samples are exact in f32.
            var white = lum(c) * 255.0 >= p0.x;
            if p0.y > 0.5 {
                let q = select(32768.0, 255.0, p0.y < 1.5);
                let v = floor(clamp(c, vec3(0.0), vec3(1.0)) * q + 0.5);
                let s8 = 4915.0 * v.r + 9667.0 * v.g + 1802.0 * v.b;
                let s16 = 30.0 * v.r + 59.0 * v.g + 11.0 * v.b;
                white = select(s16 >= 100.0 * p0.z, s8 >= 16384.0 * p0.x - 8192.0, p0.y < 1.5);
            }
            return vec3(select(0.0, 1.0, white));
        }
        case 3: {                                                              // Posterize (p0.x levels; p0.y = 1: 16-bit)
            if p0.y > 0.5 { return vec3(posterize16(c.r, p0.x), posterize16(c.g, p0.x), posterize16(c.b, p0.x)); }
            return vec3(posterize(c.r, p0.x), posterize(c.g, p0.x), posterize(c.b, p0.x));
        }
        case 4: {                                                              // B/C legacy: brightness before (p0.x) or after (p0.w) contrast around the pivot (p0.z); 32-bit unclipped
            let v = (c + p0.x - p0.z) * p0.y + p0.z + p0.w;
            if (hdr) { return v; }
            return clamp(v, vec3(0.0), vec3(1.0));
        }
        case 6: { return vec3(exposure(c.r, p0), exposure(c.g, p0), exposure(c.b, p0)); }  // Exposure
        case 7: { return vec3(tone_channel(0, c.r, p0.x, p0.w), tone_channel(1, c.g, p0.y, p0.w), tone_channel(2, c.b, p0.z, p0.w)); } // Levels / Curves / modern Brightness/Contrast (compose::adjust::modern_lut)
        case 17: { return vec3(levels_float(0, levels_float(1, c.r)), levels_float(0, levels_float(2, c.g)), levels_float(0, levels_float(3, c.b))); }
        case 8: {                                                              // Hue/Saturation
            let hsl = rgb_to_hsl(c);
            var hh: f32;
            var ss: f32;
            // Range edits (LUT rows indexed by the original hue), in full however dull the colour.
            var dh = 0.0;
            var ds = 0.0;
            var dl = 0.0;
            if (p1.x > 0.5) {
                dh = lut(0, hsl.x);
                ds = lut(1, hsl.x);
                dl = lut(2, hsl.x);
            }
            let sat = clamp(p0.y, -1.0, 1.0);
            let rs = clamp(ds, -1.0, 1.0);
            let light = clamp(p0.z, -1.0, 1.0);
            if (p0.w > 0.5) {
                // compose::adjust::hue_saturation: Colorize at the lightened / darkened lightness.
                var ll = hsl.z * (1.0 + light);
                if (light > 0.0) { ll = hsl.z + (1.0 - hsl.z) * light; }
                return hsl_to_rgb(rem_euclid(p0.x, 360.0) / 360.0, min(abs(sat), 1.0), ll);
            }
            // Lightness first, then the range lightness (compose::adjust::range_lightness: towards
            // the brightest channel when raised, the darkest when lowered), then hue and saturation
            // of the result.
            var lc = c * (1.0 + light);
            if (light > 0.0) { lc = c + (1.0 - c) * light; }
            let rl = clamp(dl, -1.0, 1.0);
            if (rl > 0.0) {
                lc = lc + (vec3(max(lc.r, max(lc.g, lc.b))) - lc) * rl;
            } else if (rl < 0.0) {
                lc = lc + (vec3(min(lc.r, min(lc.g, lc.b))) - lc) * -rl;
            }
            let lh = rgb_to_hsl(lc);
            hh = rem_euclid(lh.x + (p0.x + dh) / 360.0, 1.0);
            var rgb: vec3<f32>;
            if (hdr) {
                // 32-bit: the chroma scaled around the lightness, unclipped, by Photoshop's factor
                // in whole numbers (compose::adjust::hue_saturation_in, hdr_saturation_factor).
                let k = hdr_saturation_factor(sat) * hdr_saturation_factor(rs);
                let d = (max(max(lc.r, lc.g), lc.b) - min(min(lc.r, lc.g), lc.b)) * k;
                let lo = lh.z - d / 2.0;
                let hi = lh.z + d / 2.0;
                rgb = vec3(hue_ch(lo, hi, hh + 1.0 / 3.0), hue_ch(lo, hi, hh), hue_ch(lo, hi, hh - 1.0 / 3.0));
            } else {
                ss = clamp(scale_saturation(scale_saturation(lh.y, sat), rs), 0.0, 1.0);
                rgb = hsl_to_rgb(hh, ss, lh.z);
            }
            return rgb;
        }
        case 9: {                                                              // Vibrance
            // compose::adjust::vibrance_px: linear light (transfer p0.z), Vibrance (p0.x, boost
            // fit p1, p2.xyz) then Saturation (p0.y) towards 0.288 R + 0.712 G; p0.w the ceiling.
            // Temperature and Tint come first, on the encoded samples (#18836): with p3.x set, the
            // LUT rows hold compose::adjust::temperature_tint's 33-level table.
            var s = c;
            if (p3.x != 0.0) { s = color_lookup(vec3(tt_grid(c.r), tt_grid(c.g), tt_grid(c.b)), 33, true); }
            var l = vec3(t_decode(s.r, p0.z), t_decode(s.g, p0.z), t_decode(s.b, p0.z));
            if (p0.x != 0.0) { l = vibrance_lin(l, p0.x, p1, p2.xyz); }
            if (p0.y != 0.0) {
                let g = 0.288 * l.r + 0.712 * l.g;
                l = clamp(vec3(g) + (1.0 + p0.y) * (l - vec3(g)), vec3(0.0), vec3(p0.w));
            }
            l = clamp(l, vec3(0.0), vec3(p0.w));
            return vec3(t_encode(l.r, p0.z), t_encode(l.g, p0.z), t_encode(l.b, p0.z));
        }
        case 10: {                                                             // Channel mixer (32-bit unclipped)
            let lo = select(0.0, -F32_MAX, hdr);
            let hi = select(1.0, F32_MAX, hdr);
            let r = clamp(dot(p0.xyz, c) + p0.w, lo, hi);
            if (p3.x > 0.5) { return vec3(r); }
            return vec3(r, clamp(dot(p1.xyz, c) + p1.w, lo, hi), clamp(dot(p2.xyz, c) + p2.w, lo, hi));
        }
        case 11: {                                                             // Photo filter
            // compose::adjust::photo_filter_matrix (rows p0..p2) in linear light, then SetLum.
            // 32-bit samples are linear already and stay unclipped.
            if (hdr) { return vec3(dot(p0.xyz, c), dot(p1.xyz, c), dot(p2.xyz, c)); }
            let g = p3.y;
            let lin = vec3(t_decode(c.r, g), t_decode(c.g, g), t_decode(c.b, g));
            var f = vec3(t_encode(dot(p0.xyz, lin), g), t_encode(dot(p1.xyz, lin), g), t_encode(dot(p2.xyz, lin), g));
            if (p3.x > 0.5) { f = set_lum(f, lum(c), 1.0); }
            return clamp(f, vec3(0.0), vec3(1.0));
        }
        case 12: {                                                             // Black & White
            // compose::adjust::black_white_gray: grey + secondary + primary parts, weighted.
            // The six weights are p0.xyzw, p1.xy.
            let mx = max(c.r, max(c.g, c.b));
            let mn = min(c.r, min(c.g, c.b));
            let mid = c.r + c.g + c.b - mx - mn;
            var primary = 4;
            if (c.r >= c.g && c.r >= c.b) { primary = 0; } else if (c.g >= c.b) { primary = 2; }
            var secondary = 5;
            if (c.b <= c.r && c.b <= c.g) { secondary = 1; } else if (c.r <= c.g) { secondary = 3; }
            // 32-bit: superwhites stay, up to Photoshop's 16
            let g = clamp(mn + (mid - mn) * pick16(p0, p1, p1, p1, u32(secondary)) / 100.0 + (mx - mid) * pick16(p0, p1, p1, p1, u32(primary)) / 100.0, 0.0, select(1.0, 16.0, hdr));
            if (p1.z > 0.5) {
                if (hdr) { return set_lum(p2.rgb, g, F32_MAX); }                // 32-bit: nothing clips at 1
                return clamp(set_lum(p2.rgb, g, 1.0), vec3(0.0), vec3(1.0));   // Color blend of the tint
            }
            return vec3(g);
        }
        case 13: {                                                             // Gradient map (driven by the W3C luminosity)
            var t = lum(c);
            if (p0.x > 0.5) { t = 1.0 - t; }
            var o = vec3(lut(0, t), lut(1, t), lut(2, t));
            if (p0.y > 1.5) {
                o = clamp(o + bayer4(adj_px) / 255.0, vec3(0.0), vec3(1.0));
            } else if (p0.y > 0.5) {
                let eps = 1.0 / 255.0;
                let t_lo = max(t - eps, 0.0);
                let t_hi = min(t + eps, 1.0);
                let c_lo = vec3(lut(0, t_lo), lut(1, t_lo), lut(2, t_lo));
                let c_hi = vec3(lut(0, t_hi), lut(1, t_hi), lut(2, t_hi));
                let span = max(t_hi - t_lo, 1e-6);
                let diff = abs(c_hi - c_lo) / span;
                let slope = max(diff.x, max(diff.y, diff.z));
                // Mirrors compose::adjust::gradient_dither_amp: continuous through the same knots.
                var amp = 8.29;
                if (slope < 0.50) {
                    amp = 0.50 + (1.425 - 0.50) * slope / 0.50;
                } else if (slope < 1.00) {
                    amp = 1.425 + (2.12 - 1.425) * (slope - 0.50) / 0.50;
                } else if (slope < 1.45) {
                    amp = 2.12 + (2.39 - 2.12) * (slope - 1.00) / 0.45;
                } else if (slope < 1.75) {
                    amp = 2.39 + (3.60 - 2.39) * (slope - 1.45) / 0.30;
                } else if (slope < 2.20) {
                    amp = 3.60 + (3.70 - 3.60) * (slope - 1.75) / 0.45;
                } else if (slope < 2.454) {
                    amp = 3.70;
                } else if (slope < 4.05) {
                    amp = 3.70 + (8.29 - 3.70) * (slope - 2.454) / 1.596;
                }
                let d = gradient_dither(adj_px) * (amp / 255.0);
                o = clamp(o + vec3(d), vec3(0.0), vec3(1.0));
            }
            return o;
        }
        case 15: { return selective_color(c, p0.x > 0.5); }                       // Selective color
        case 18: { return grain(c, p0, p1, hdr); }                                   // Grain (compose::adjust::grain)
        case 16: {                                                             // Color lookup (3D LUT)
            var o = color_lookup(c, i32(p0.x), p0.y > 0.5);
            if (p0.z > 0.5) { o = clamp(o + bayer4(adj_px) / 255.0, vec3(0.0), vec3(1.0)); }
            return o;
        }
        default: { return c; }
    }
}

// ---- fills ----------------------------------------------------------------------------------

fn gradient_t(d: vec2<f32>, origin: vec2<f32>) -> f32 {
    // p0 = (angle°, scale, reverse, style), p1 = frame (x0, y0, w, h)
    let w = max(op.p1.z, 1.0);
    let h = max(op.p1.w, 1.0);
    // p2.xy: centre offset as a fraction of the bounds.
    let cx = origin.x + w / 2.0 + op.p2.x * w;
    let cy = origin.y + h / 2.0 + op.p2.y * h;
    let a = radians(op.p0.x);
    let s = sin(a);
    let c = cos(a);
    // p0.w: style, + 8 for a Gradient Overlay (effects::overlay_gradient_t), whose Radial, Angle
    // and Diamond sample the pixel's top-left corner and whose Diamond is a pixel shorter.
    let overlay = i32(op.p0.w) >= 8;
    let style = i32(op.p0.w) % 8;
    let corner_px = select(0.0, 0.5, overlay && (style == 1 || style == 2 || style == 4));
    let dx = d.x + 0.5 - corner_px - cx;
    let dy = d.y + 0.5 - corner_px - cy;
    let along = dx * c - dy * s;
    let across = dx * s + dy * c;
    let len = max(sqrt((c * w) * (c * w) + (s * h) * (s * h)), 1.0) * max(op.p0.y, 1e-3);
    // effects::gradient_t: Linear / Reflected span the bounds' chord along the angle.
    let chord = max(min(w / max(abs(c), 1e-6), h / max(abs(s), 1e-6)), 1.0) * max(op.p0.y, 1e-3);
    // Linear / Reflected sample the pixel's top-left corner (effects::gradient_t).
    let corner = 0.5 * (c - s);
    var t: f32;
    switch style {
        case 1: { t = sqrt(dx * dx + dy * dy) / (len / 2.0); }                  // Radial
        // Angle; the centre pixel (an overlay's, or any on an odd-sized frame) samples (0, 0)
        // exactly, where Rust's atan2 is 0 and Metal's is not.
        // A point on the start ray (and the centre) takes the start colour, as effects::gradient_t has it (#13061).
        case 2: {
            if (!overlay && along >= 0.0 && abs(across) <= 1e-5 * (abs(dx) + abs(dy))) {
                t = 0.0;
            } else {
                t = rem_euclid((a - select(atan2(-dy, dx), 0.0, dx == 0.0 && dy == 0.0)) / 6.28318530718, 1.0);
            }
        }
        case 3: { t = abs((along - corner) / (chord / 2.0)); }                  // Reflected
        case 4: { t = (abs(along) + abs(across)) / select(len / 2.0, max(len / 2.0 - 1.0, 0.5), overlay); } // Diamond
        default: { t = (along - corner) / chord + 0.5; }                        // Linear
    }
    t = clamp(t, 0.0, 1.0);
    if (op.p0.z > 0.5) { t = 1.0 - t; }
    return t;
}

// Only genuine elliptical fills need perpendicular scaling. Keep the shared gradient
// function for circular fills, other styles, and overlays.
fn ellipse_fill_t(d: vec2<i32>, style: i32, ratio: f32) -> f32 {
    let w = max(op.p1.z, 1.0);
    let h = max(op.p1.w, 1.0);
    let cx = op.p1.x + w / 2.0 + op.p2.x * w;
    let cy = op.p1.y + h / 2.0 + op.p2.y * h;
    let a = radians(op.p0.x);
    let s = sin(a);
    let c = cos(a);
    let dx = f32(d.x) + 0.5 - cx;
    let dy = f32(d.y) + 0.5 - cy;
    let along = dx * c - dy * s;
    let across = (dx * s + dy * c) * ratio;
    let len = max(sqrt((c * w) * (c * w) + (s * h) * (s * h)), 1.0) * max(op.p0.y, 1e-3);
    var reach: f32;
    if (style == 1) {
        reach = sqrt(along * along + across * across);
    } else {
        reach = abs(along) + abs(across);
    }
    let t = clamp(reach / (len / 2.0), 0.0, 1.0);
    return select(t, 1.0 - t, op.p0.z > 0.5);
}

// photocraft_color::dither_noise: the gradient dither's position hash, in [0, 1).
fn dither_noise(d: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(d.x) * 0x9E3779B1u) ^ (bitcast<u32>(d.y) * 0x85EBCA77u);
    h = h ^ (h >> 15u);
    h = h * 0x2C1B3C6Du;
    h = h ^ (h >> 12u);
    return f32(h & 0xFFFFu) / 65536.0;
}

fn layer_texel(d: vec2<i32>) -> vec4<f32> {
    if ((op.flags & F_GRADIENT) != 0u) {
        let style = i32(op.p0.w);
        let ratio = clamp(op.p3.x, 1.0, 20.0);
        var t: f32;
        if (ratio > 1.0 && (style == 1 || style == 4)) {
            t = ellipse_fill_t(d, style, ratio);
        } else if (style == 2 && any(op.p2.xy != vec2<f32>(0.0))) {
            // Preserve which side of the start ray the pixel lies on, as in gradient_fill.
            t = gradient_t(vec2<f32>(d) - op.p1.xy, vec2<f32>(0.0));
        } else {
            t = gradient_t(vec2<f32>(d), op.p1.xy);
        }
        var c = vec4(lut(0, t), lut(1, t), lut(2, t), lut(3, t));
        // p2.w: dither (gradient fills), rounded to p2.z levels on integer documents.
        if (op.p2.w > 0.5) {
            var rgb = clamp(c.rgb + (dither_noise(d) - 0.5) / 255.0, vec3(0.0), vec3(1.0));
            if (op.p2.z > 0.0) { rgb = floor(rgb * op.p2.z + 0.5) / op.p2.z; }
            c = vec4(rgb, c.a);
        }
        return c;
    }
    if ((op.flags & F_TEX) != 0u) {
        let q = d - op.tex_origin;
        if (inside(q, op.tex_size)) {
            return textureLoad(layer_tex, q, 0);
        }
    }
    return op.color;
}

// ---- passes ---------------------------------------------------------------------------------

// A layer's own pixels (raster / fill), times its mask.
@fragment
fn fs_content(in: VOut) -> @location(0) vec4<f32> {
    let d = doc_px(local(in.pos));
    var c = layer_texel(d);
    c.a = c.a * mask_value(d);
    if ((op.flags & F_COVER) != 0u) {
        // compose::advanced: k = alpha × masks × opacity, classified and kept at both ends here,
        // before a half-float target rounds a k near 1 to 1 (× 1024 is exact and keeps a small
        // end a normal half down to 2^-24).
        let k = c.a * op.opacity;
        return vec4(select(0.0, 1.0, k >= 1.0), select(0.0, 1.0, k <= 0.0), (1.0 - k) * 1024.0, k * 1024.0);
    }
    return c;
}

// Multiply alpha of A by the mask (isolated group content).
@fragment
fn fs_mask(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    var c = textureLoad(tex_a, p, 0);
    c.a = c.a * mask_value(doc_px(p));
    return c;
}

// What composite_fill needs of a layer at one pixel.
struct LayerPx { src: vec4<f32>, mode: i32, opacity: f32, fill: f32, gamma_on: bool };

// This pass's own layer with source `src` at chunk pixel p.
fn own_layer(p: vec2<i32>, src: vec4<f32>) -> LayerPx {
    var l = LayerPx(src, op.mode, op.opacity, op.fill, (op.flags & F_TEXT_GAMMA) != 0u);
    if ((op.flags & F_SHAPELESS) != 0u && src.a > 0.0) {
        // compose::blend_layer_into: `src` carries alpha × mask; split them again. Coverage is
        // opacity × mask, and the content's own alpha joins Fill inside the blend. An opaque
        // texel gives exactly 1, as the CPU's m / m does (a shader's division may not). A
        // Frame's stroke can carry more alpha than the mask: it covers there (#15600).
        let cover = max(mask_value(doc_px(p)), src.a);
        l.fill = op.fill * select(clamp(src.a / cover, 0.0, 1.0), 1.0, src.a >= cover);
        l.src.a = cover;
    }
    if (op.mode == M_DISSOLVE) {
        l.src.a = select(0.0, 1.0, dissolve_noise(doc_px(p)) < l.src.a * op.opacity * op.fill);
        l = LayerPx(l.src, M_NORMAL, 1.0, 1.0, false);
    }
    return l;
}

// blend_into(backdrop = b, src = s, mode, opacity) at chunk pixel p, including Dissolve.
fn blend_px(p: vec2<i32>, b: vec4<f32>, src: vec4<f32>) -> vec4<f32> {
    let l = own_layer(p, src);
    if (l.src.a <= 0.0) { return b; }
    return composite_fill(l.mode, b, l.src, l.opacity, l.fill, l.gamma_on);
}

// blend_into(backdrop = A, src = B, mode, opacity), including Dissolve.
@fragment
fn fs_blend(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    return blend_px(p, textureLoad(tex_a, p, 0), textureLoad(tex_b, p, 0));
}

// fs_content then fs_blend in one pass: the layer's own pixels (times its mask) blended straight
// onto A, without writing them to a chunk texture and reading them back.
@fragment
fn fs_layerblend(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let d = doc_px(p);
    var s = layer_texel(d);
    s.a = s.a * mask_value(d);
    return blend_px(p, textureLoad(tex_a, p, 0), s);
}

// The pixel at document pixel d of an extra layer of fs_layerbatch: an unmasked plain layer whose
// pixels are in texture `t` (0: tex_b, 1: tex_c, 2: map_tex). Three vec4 of the record describe
// it: geo = (texture origin x, y, size w, h), color = its colour outside the texture,
// prm = (opacity, fill, mode, 1 when it has a texture), all whole numbers stored as floats.
fn batch_texel(t: i32, d: vec2<i32>, geo: vec4<f32>, color: vec4<f32>, prm: vec4<f32>) -> vec4<f32> {
    let q = d - vec2<i32>(geo.xy);
    if (prm.w > 0.5 && inside(q, vec2<i32>(geo.zw))) {
        if (t == 0) {
            return textureLoad(tex_b, q, 0);
        } else if (t == 1) {
            return textureLoad(tex_c, q, 0);
        }
        return textureLoad(map_tex, q, 0);
    }
    return color;
}

// One extra layer of fs_layerbatch (see batch_texel) at document pixel d.
fn batch_layer(t: i32, d: vec2<i32>, geo: vec4<f32>, color: vec4<f32>, prm: vec4<f32>) -> LayerPx {
    return LayerPx(batch_texel(t, d, geo, color, prm), i32(prm.z), prm.x, prm.y, false);
}

// One extra Normal layer of fs_layerbatch_normal blended onto b, outside Lab documents.
fn batch_layer_normal(t: i32, d: vec2<i32>, b: vec4<f32>, geo: vec4<f32>, color: vec4<f32>, prm: vec4<f32>) -> vec4<f32> {
    let s = batch_texel(t, d, geo, color, prm);
    if (s.a <= 0.0) { return b; }
    return composite_normal_fill(b, s, prm.x, prm.y);
}

// fs_layerblend of this pass's layer, then `op.kind` (at most 3) more plain layers: consecutive
// LayerBlend passes the executor draws as one, reading and writing the chunk once for all of them.
@fragment
fn fs_layerbatch(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let d = doc_px(p);
    var s = layer_texel(d);
    s.a = s.a * mask_value(d);
    var l = own_layer(p, s);
    var b = textureLoad(tex_a, p, 0);
    // A loop, so the blend modes' code is in the shader once and not once per layer: FXC needs
    // seconds for each copy, at every launch (#6419).
    for (var i = 0; i <= min(op.kind, 3); i++) {
        switch i {
            case 1: { l = batch_layer(0, d, op.p0, op.p1, op.p2); }
            case 2: { l = batch_layer(1, d, op.p3, op.q0, op.q1); }
            case 3: { l = batch_layer(2, d, op.q2, op.q3, op.q4); }
            default: {}
        }
        if (l.src.a > 0.0) { b = composite_fill(l.mode, b, l.src, l.opacity, l.fill, l.gamma_on); }
    }
    return b;
}

// fs_layerbatch for a run of Normal layers without text gamma, outside Lab documents.
@fragment
fn fs_layerbatch_normal(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let d = doc_px(p);
    var s = layer_texel(d);
    s.a = s.a * mask_value(d);
    var b = textureLoad(tex_a, p, 0);
    if (s.a > 0.0) { b = composite_normal_fill(b, s, op.opacity, op.fill); }
    if (op.kind >= 1) { b = batch_layer_normal(0, d, b, op.p0, op.p1, op.p2); }
    if (op.kind >= 2) { b = batch_layer_normal(1, d, b, op.p3, op.q0, op.q1); }
    if (op.kind >= 3) { b = batch_layer_normal(2, d, b, op.q2, op.q3, op.q4); }
    return b;
}

// composite_atop(base = A, src = B): blend as if the base were opaque, keep its alpha.
@fragment
fn fs_atop(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let base = textureLoad(tex_a, p, 0);
    if (base.a <= 0.0) { return base; }
    let s = textureLoad(tex_b, p, 0);
    if (op.mode == M_DISSOLVE) {
        return select(base, vec4(s.rgb, base.a), dissolve_noise(doc_px(p)) < s.a * op.opacity);
    }
    let gamma_on = (op.flags & F_TEXT_GAMMA) != 0u;
    // Below 100% Fill only for the special eight (planner's `adjustment_fill`, #15696).
    let r = composite_fill(op.mode, vec4(base.rgb, 1.0), s, op.opacity, op.fill, gamma_on);
    return vec4(r.rgb, base.a);
}

// Adjustment applied to A (transparent pixels untouched).
@fragment
fn fs_adjust(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let c = textureLoad(tex_a, p, 0);
    if (c.a <= 0.0) { return c; }
    adj_px = doc_px(p);
    return vec4(adjust(c.rgb), c.a);
}

// Mix an adjusted result B back over the original A with blend mode, opacity and mask.
// Both ordinary and clipped adjustments use this pass, retaining the original alpha.
@fragment
fn fs_adjmix(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let b = textureLoad(tex_a, p, 0);
    let k = op.opacity * mask_value(doc_px(p));
    if (k <= 0.0) { return b; }
    let a = textureLoad(tex_b, p, 0);
    if (op.mode == M_DISSOLVE) {
        return select(b, vec4(a.rgb, b.a), dissolve_noise(doc_px(p)) < k);
    }
    // Fill below 100% in one of the special eight (compose::blend_back, psblend::blend_rgb_fill):
    // the result pulled toward the mode's neutral colour; Hard Mix (cb - f(1 - cs)) / (1 - f).
    let f = clamp(op.fill, 0.0, 1.0);
    let special = f < 1.0 && fill_is_special(op.mode);
    var cs = a.rgb;
    if (special) {
        var neutral = 0.0;
        if (op.mode == 5 || op.mode == 6) { neutral = 1.0; }
        if (op.mode == 16 || op.mode == 17) { neutral = 0.5; }
        cs = vec3(neutral) + (a.rgb - vec3(neutral)) * f;
    }
    var bl = blend_rgb(op.mode, b.rgb, cs);
    if (special && op.mode == 19) { bl = clamp((b.rgb - f * (vec3(1.0) - a.rgb)) / (1.0 - f), vec3(0.0), vec3(1.0)); }
    // Keep bounded adjustment results exact at full coverage over HDR backdrops.
    return vec4(b.rgb * (1.0 - k) + bl * k, b.a);
}

// Pass-through group coverage mixes premultiplied colour, then returns straight alpha.
@fragment
fn fs_lerp(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let a = textureLoad(tex_a, p, 0);
    let b = textureLoad(tex_b, p, 0);
    if ((op.flags & F_QUANT) != 0u) {
        return floor(a * op.p0.x + 0.5) / op.p0.x;
    }
    if ((op.flags & F_CHANNELS) != 0u) {
        return a + (b - a) * op.p0;
    }
    if ((op.flags & F_ADD_DIFF) != 0u) {
        // Knockout passes its shape in layer_tex (p0.x); outside it the drawn pixel stays as drawn,
        // unclamped (compose::advanced::knockout_with skips zero coverage).
        if (op.p0.x > 0.5 && textureLoad(layer_tex, p, 0).a <= 0.0) { return a; }
        // compose: pass-through group + (with clipped − without), premultiplied; knockout scales the
        // difference by `opacity` (1 − layer opacity, compose::advanced::knockout_with).
        let c = textureLoad(tex_c, p, 0);
        var pm = vec4(a.rgb * a.a, a.a) + op.opacity * (vec4(b.rgb * b.a, b.a) - vec4(c.rgb * c.a, c.a));
        let al = clamp(pm.a, 0.0, 1.0);
        if (al <= 0.0) { return vec4(0.0); }
        let rgb = pm.rgb / al;
        // A 32-bit pass-through group keeps HDR values; the knockout correction clamps inside
        // its shape, as compose::advanced::knockout_with does at every depth.
        if ((op.flags & F_HDR) != 0u && op.p0.x <= 0.5) { return vec4(rgb, al); }
        return vec4(clamp(rgb, vec3(0.0), vec3(1.0)), al);
    }
    if ((op.flags & F_MIX_C) != 0u) {
        // compose::advanced::knockout_with: where the shape C is present the backdrop A is mixed
        // towards the knockout target B (premultiplied, as `advanced::mix`); `p0.y` keeps the
        // alpha from growing (clipped layers stay inside their base).
        let c = textureLoad(tex_c, p, 0);
        var k = min(c.a * op.opacity, 1.0);
        if (op.p0.z > 0.5) {
            // compose::advanced::composite_clipped_individually_with and apply_hiding_mask: B
            // untouched where the base (or the hiding mask) is fully covered, so HDR values
            // survive; elsewhere the clamped mix, also at 0 (which clamps A). With p0.x, C is an
            // F_COVER record: r says the coverage is full and g that there is none, and k comes
            // from whichever of a (k) and b (1 − k) holds the smaller, finer value.
            var full = k >= 1.0;
            var empty = k <= 0.0;
            if (op.p0.x > 0.5) {
                full = c.r > 0.5;
                empty = c.g > 0.5;
                k = select(1.0 - c.b / 1024.0, c.a / 1024.0, c.a < 512.0);
            }
            if (full) { return b; }
            // A fully hiding mask leaves the backdrop as it was, whatever tile the CPU renders.
            if (op.p0.w > 0.5 && empty) { return a; }
            k = clamp(k, 0.0, 1.0);
        } else if (op.p0.x > 0.5) {
            // Knockout over an F_COVER record: any positive coverage mixes, however small.
            if (c.g > 0.5) { return a; }
            k = clamp(select(1.0 - c.b / 1024.0, c.a / 1024.0, c.a < 512.0), 0.0, 1.0);
        } else if (k <= 0.0) {
            return a;
        }
        let alpha = a.a + (b.a - a.a) * k;
        if (alpha <= 0.0) { return vec4(0.0); }
        let rgb = clamp((a.rgb * a.a + (b.rgb * b.a - a.rgb * a.a) * k) / alpha, vec3(0.0), vec3(1.0));
        var out_a = min(alpha, 1.0);
        if (op.p0.y > 0.5) { out_a = min(out_a, a.a); }
        return vec4(rgb, out_a);
    }
    if ((op.flags & F_BLEND_IF) != 0u) {
        // compose::apply_blend_if: "This Layer" is C (the layer's own content with its masks, or an
        // adjustment's result before Opacity, #9542), B when p4.y is set; "Underlying Layer" is A.
        var this_px = b;
        if (op.p4.y < 0.5) {
            this_px = textureLoad(tex_c, p, 0);
        }
        let k = blend_if_weight(this_px, a);
        if (k >= 1.0) {
            return b;
        }
        let alpha = a.a + (b.a - a.a) * k;
        if (alpha <= 0.0) { return vec4(0.0); }
        return vec4(clamp((a.rgb * a.a + (b.rgb * b.a - a.rgb * a.a) * k) / alpha, vec3(0.0), vec3(1.0)), alpha);
    }
    let k = op.opacity * mask_value(doc_px(p));
    let wa = a.a * (1.0 - k);
    let wb = b.a * k;
    let alpha = wa + wb;
    if (alpha <= 0.0) { return vec4(0.0); }
    return vec4((a.rgb * wa + b.rgb * wb) / alpha, alpha);
}

// ---- Blend If (photocraft_doc::BlendRange, compose::blend_if_weight) ---------------------------

// 0 at or below `lo`, 1 at or above `hi`; a hard step at `lo` when unsplit. In an 8-bit
// RGB document (`p4.z`) a split ramp counts both ends, 0 only below `lo` (BlendRange::weight_8bit).
fn bi_ramp(lo: f32, hi: f32, x: f32) -> f32 {
    if (hi <= lo) {
        return select(0.0, 1.0, x >= lo);
    }
    let lo_end = select(lo, lo - 1.0, op.p4.z > 0.5);
    return clamp((x - lo_end) / (hi - lo_end), 0.0, 1.0);
}

// How much of value `v` (0..255) shows through range `e` (0 = Gray, then the channels) on side
// `s` (0 = this layer, 1 = underlying). The ranges are packed by `plan::blend_if_params`.
fn bi_weight(e: u32, s: u32, v: f32) -> f32 {
    let i = (e * 2u + s) * 2u;
    let black = pick16(op.p0, op.p1, op.p2, op.p3, i);
    let white = pick16(op.p0, op.p1, op.p2, op.p3, i + 1u);
    let b_lo = floor(black / 256.0);
    let b_hi = black - b_lo * 256.0;
    let w_lo = floor(white / 256.0);
    let w_hi = white - w_lo * 256.0;
    return bi_ramp(b_lo, b_hi, v) * bi_ramp(255.0 - w_hi, 255.0 - w_lo, 255.0 - v);
}

// The product of every range over the layer's own colour and the colour beneath it (a side
// without content, alpha 0, doesn't count). `p4.x` marks a one-channel document.
fn blend_if_weight(this_px: vec4<f32>, under: vec4<f32>) -> f32 {
    var k = 1.0;
    for (var s = 0u; s < 2u; s = s + 1u) {
        let px = select(this_px, under, s == 1u);
        if (px.a <= 0.0) {
            continue;
        }
        // compose::blend_if_level: a value on a level's 16-bit step (Photoshop's 0..32768,
        // round(c × 32768 / 255)) is that level, as Photoshop compares Blend If (#9521); every
        // 8-bit level is on its own step, a few millionths of GPU drift included.
        let x = clamp(px.rgb, vec3(0.0), vec3(1.0));
        let raw = x * 255.0;
        let level = round(raw);
        let v = select(raw, level, round(x * 32768.0) == round(level * 32768.0 / 255.0));
        if (op.p4.x > 0.5) {
            k = k * bi_weight(0u, s, v.r) * bi_weight(1u, s, v.r);
        } else {
            // compose::blend_if_gray: (30 R + 59 G + 11 B) / 100, rounded half down on whole levels.
            let sum = 30.0 * v.r + 59.0 * v.g + 11.0 * v.b;
            var gray = sum / 100.0;
            if (all(v == round(v))) {
                // Float division can undershoot an integer before floor, e.g. 9700 / 100.
                gray = f32((u32(sum) + 49u) / 100u);
            }
            k = k * bi_weight(0u, s, gray) * bi_weight(1u, s, v.r) * bi_weight(2u, s, v.g) * bi_weight(3u, s, v.b);
        }
        if (k <= 0.0) {
            return 0.0;
        }
    }
    return k;
}

// ---- layer effects (compose::effects::composite_with_effects) -------------------------------

const INSIDE_EPS: f32 = 0.5 / 255.0;

// Effect map value at document pixel `d` (`outside` beyond the map's region, like
// `FxMaps::crop`).
fn map_value(d: vec2<i32>, outside: f32) -> f32 {
    let q = d - op.map_origin;
    if (inside(q, op.map_size)) {
        return textureLoad(map_tex, q, 0).r;
    }
    return outside;
}

fn wrap(i: i32, n: i32) -> i32 {
    return ((i % n) + n) % n;
}

// One bilinear, wrapping, premultiplied tap at tile coordinates (u, v) (Tile::sample_premul).
fn pattern_tap(u0: f32, v0: f32) -> vec4<f32> {
    let u = u0 - 0.5;
    let v = v0 - 0.5;
    let x0 = floor(u);
    let y0 = floor(v);
    let fx = u - x0;
    let fy = v - y0;
    let tw = abs(i32(op.p4.y));
    let th = abs(i32(op.p4.z));
    let ix = i32(x0);
    let iy = i32(y0);
    var acc = vec4(0.0);
    // The weights of row j and column i, as selects rather than two-element arrays (#23355).
    for (var j = 0; j < 2; j++) {
        let wy = select(1.0 - fy, fy, j == 1);
        if (wy == 0.0) { continue; }
        for (var i = 0; i < 2; i++) {
            let wx = select(1.0 - fx, fx, i == 1);
            if (wx == 0.0) { continue; }
            acc += textureLoad(pat_tex, vec2(wrap(ix + i, tw), wrap(iy + j, th)), 0) * (wx * wy);
        }
    }
    return acc;
}

// compose::pattern::lowered_axis: tile coordinate `t` on an axis of `n` texels that a
// quarter-turned Pattern Fill reads one texel lower. Every texel but the first reads its lower
// neighbour, so a period shows the first texel twice and never the last one.
fn pattern_lowered_axis(t: f32, n: i32) -> f32 {
    if (wrap(i32(floor(t)), n) > 0) { return t - 1.0; }
    return t;
}

// compose::pattern::Tile::sample_area through Placement::map. p3 = (origin, cos, sin),
// p4 = (1 / scale, tile w, tile h); `pat_tex` holds premultiplied RGBA. Below 100 % a pixel
// averages n x n taps over its footprint (n = ceil(1 / scale), at most 8), like the CPU.
// A negative tile w or h marks the axis a quarter-turned Pattern Fill reads one texel lower.
fn pattern_sample(d: vec2<i32>) -> vec4<f32> {
    var n = 1;
    if (op.p4.x > 1.0) { n = i32(min(ceil(op.p4.x), 8.0)); }
    let c = op.p3.z;
    let s = op.p3.w;
    var acc = vec4(0.0);
    for (var j = 0; j < n; j++) {
        for (var i = 0; i < n; i++) {
            let ox = (f32(i) + 0.5) / f32(n) - 0.5;
            let oy = (f32(j) + 0.5) / f32(n) - 0.5;
            let dx = f32(d.x) + 0.5 + ox - op.p3.x;
            let dy = f32(d.y) + 0.5 + oy - op.p3.y;
            var u = (dx * c - dy * s) * op.p4.x;
            var v = (dx * s + dy * c) * op.p4.x;
            if (op.p4.y < 0.0) { u = pattern_lowered_axis(u, i32(-op.p4.y)); }
            if (op.p4.z < 0.0) { v = pattern_lowered_axis(v, i32(-op.p4.z)); }
            acc += pattern_tap(u, v);
        }
    }
    acc = acc / f32(n * n);
    if (acc.a <= 0.0) { return vec4(0.0); }
    return vec4(acc.rgb / acc.a, min(acc.a, 1.0));
}

// effects::glow_jitter: the gradient position `t` moved by up to ± `amount`, from the pixel's
// noise with the axes swapped (not Dissolve's speckle); nothing moves at the gradient's end
// (t >= 1, which may lie past the last colour stop), where a measured inner glow's interior is.
fn glow_jitter(t: f32, amount: f32, d: vec2<i32>) -> f32 {
    if (amount <= 0.0 || t >= 1.0) { return t; }
    return clamp(t + min(amount, 1.0) * (2.0 * dissolve_noise(d.yx) - 1.0), 0.0, 1.0);
}

// Effect paint colour at `d`: p2.z = 0 solid (`color`), 1 gradient (stops in `lut_tex`,
// dithered when p3.x is set, to p3.y levels), 2 pattern (4, a glow's gradient, is resolved in `fs_fxpaint`).
fn fx_color(d: vec2<i32>) -> vec4<f32> {
    let kind = i32(op.p2.z);
    if (kind == 1) {
        let t = gradient_t(vec2<f32>(d), op.p1.xy);
        let c = vec4(lut(0, t), lut(1, t), lut(2, t), lut(3, t));
        if (op.p3.x > 0.5) {
            // effects::paint_gradient: the Gradient Fill noise, rounded to p3.y levels on integer documents.
            var rgb = clamp(c.rgb + (dither_noise(d) - 0.5) / 255.0, vec3(0.0), vec3(1.0));
            if (op.p3.y > 0.0) { rgb = floor(rgb * op.p3.y + 0.5) / op.p3.y; }
            return vec4(rgb, c.a);
        }
        return c;
    }
    if (kind == 2) {
        return pattern_sample(d);
    }
    return op.color;
}

// effects::paint: blend an effect's colour `s` (alpha = colour alpha × coverage × opacity) into
// `dst` at document pixel `d`. Dissolve takes the effect fully or not at all (effects::dissolves_in).
fn fx_composite(d: vec2<i32>, dst: vec4<f32>, s: vec4<f32>) -> vec4<f32> {
    var mode = op.mode;
    var src = s;
    if (mode == M_DISSOLVE) {
        mode = M_NORMAL;
        src.a = select(0.0, 1.0, dissolve_noise(d) < s.a);
    }
    return composite(mode, dst, src, 1.0);
}

// effects::local_coverage for an unfilled shape. Only those coverage seeds bind the
// shape map. Its document-space neighbourhood is independent of the chunk pool.
fn stroke_edge_coverage(d: vec2<i32>) -> f32 {
    if (op.map_size.x == 0) { return 1.0; }
    let a = map_value(d, 0.0);
    if (a <= INSIDE_EPS) { return a; }
    var mx = a;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            mx = max(mx, map_value(d + vec2<i32>(dx, dy), 0.0));
        }
    }
    return min(a / mx, 1.0);
}

// Effect chain steps (`kind`): 0 A at `opacity` × alpha; 1 an opaque copy of A (a clipping base
// for clipped layers' effects); 2 A's colour with alpha `opacity` inside B's shape (the layer
// before its interior effects); 3 A with its alpha × B's alpha (the shape's own alpha); 4 the
// vector stroke C over A, relative to the shape B, at `opacity`; 5 A's colour with alpha
// `opacity` × A's alpha relative to B's (the layer within a filled shape's outline); 6 the
// outside-stroke seed (0, A's alpha, edge coverage); 7 A with alpha joined with the effect shape (map);
// 8 A replaced (premultiplied) by D, bound as layer_tex, by the vector stroke C's coverage relative
// to the shape B.
@fragment
fn fs_fxinit(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let c = textureLoad(tex_a, p, 0);
    switch op.kind {
        case 1: { return vec4(c.rgb, 1.0); }
        case 2: { return vec4(c.rgb, select(0.0, op.opacity, c.a > INSIDE_EPS)); }
        case 3: { return vec4(c.rgb, c.a * min(textureLoad(tex_b, p, 0).a, 1.0)); }
        case 4: {
            let a = textureLoad(tex_b, p, 0).a;
            let s = textureLoad(tex_c, p, 0);
            if (s.a <= 0.0 || a <= INSIDE_EPS) { return c; }
            return fx_composite(doc_px(p), c, vec4(s.rgb, op.opacity * min(s.a / a, 1.0)));
        }
        case 5: {
            let a = textureLoad(tex_b, p, 0).a;
            if (a <= INSIDE_EPS) { return vec4(c.rgb, 0.0); }
            return vec4(c.rgb, op.opacity * min(c.a / a, 1.0));
        }
        case 6: { return vec4(0.0, c.a, stroke_edge_coverage(doc_px(p)), 0.0); }
        case 7: { return vec4(c.rgb, max(c.a, map_value(doc_px(p), 0.0))); }
        case 8: {
            let a = textureLoad(tex_b, p, 0).a;
            let s = textureLoad(tex_c, p, 0);
            if (s.a <= 0.0 || a <= INSIDE_EPS) { return c; }
            return mix_premul(c, textureLoad(layer_tex, p, 0), min(s.a / a, 1.0));
        }
        default: { return vec4(c.rgb, c.a * op.opacity); }
    }
}

// effects::outline_share: an outside stroke's share of an edge pixel the outline covers `cov` of,
// beneath a layer of alpha `l` (disjoint areas).
fn outline_share(cov: f32, l: f32) -> f32 {
    let outside = max(1.0 - clamp(cov, 0.0, 1.0), 0.0);
    if (outside <= 1e-6) { return 0.0; }
    let rest = 1.0 - clamp(l, 0.0, 1.0);
    if (rest <= 1e-6) { return 1.0; }
    return min(outside / rest, 1.0);
}

// effects::paint: composite `colour × coverage × opacity` into A. B is the layer (its alpha `a`
// is the effect shape). Coverage `kind`: 0 the effect map, 1 full; then F_KNOCKOUT m × (1 − a k)
// (k = `p4.w`),
// F_GATE inside ? m : 0, F_REL inside ? min(m / a, 1) : 0, F_STROKE_OUT inside ? (vector ? 0 : 1)
// : m. F_REPLACE: the paint replaces A by the coverage instead of blending over it.
@fragment
fn fs_fxpaint(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let d = doc_px(p);
    let dst = textureLoad(tex_a, p, 0);
    let a = textureLoad(tex_b, p, 0).a;
    let inside_shape = a > INSIDE_EPS;
    var m = 1.0;
    if (op.kind == 0) { m = map_value(d, op.p2.w); }
    if ((op.flags & F_KNOCKOUT) != 0u) { m = m * (1.0 - a * op.p4.w); }
    if ((op.flags & F_GATE) != 0u && !inside_shape) { m = 0.0; }
    if ((op.flags & F_REL) != 0u) {
        if (inside_shape) { m = min(m / a, 1.0); } else { m = 0.0; }
    }
    if ((op.flags & F_STROKE_OUT) != 0u && inside_shape) {
        m = select(1.0, 0.0, (op.flags & F_VECTOR) != 0u);
    }
    var k = m * op.opacity;
    var c: vec4<f32>;
    if (i32(op.p2.z) == 4) {
        // effects::paint_glow: the gradient at 1 - strength, opaque from strength 1 / gain (p0.x),
        // its colour moved by Jitter (p0.z), its opacity not; or over the whole shape when p0.y is
        // set (an inner glow).
        k = select(min(m * op.p0.x, 1.0), select(0.0, 1.0, inside_shape), op.p0.y > 0.5) * op.opacity;
        if (k <= 0.0) { return dst; }
        let t0 = 1.0 - clamp(m, 0.0, 1.0);
        let t = glow_jitter(t0, op.p0.z, d);
        c = vec4(lut(0, t), lut(1, t), lut(2, t), lut(3, t0));
    } else {
        if (k <= 0.0) { return dst; }
        c = fx_color(d);
    }
    if ((op.flags & F_REPLACE) != 0u) {
        // effects.rs: a Normal inside stroke knocks the layer out by its coverage and adds the
        // stroke (`layer × (1 − coverage) + stroke × opacity × coverage`, premultiplied), also on
        // Lab documents (no CIELAB mix). When the layer was premerged into `tex_c`, replacing the
        // layer reveals `tex_c` beneath the translucent part of the stroke.
        let sa = c.a * k;
        if (sa <= 0.0) { return dst; }
        let cov = clamp(m, 0.0, 1.0);
        let kept = dst.a * (1.0 - cov);
        var bg = vec4(0.0);
        var kept_bg = 0.0;
        if ((op.flags & F_PREMERGE) != 0u) {
            bg = textureLoad(tex_c, p, 0);
            kept_bg = bg.a * max(cov - sa, 0.0);
        }
        let ao = kept + kept_bg + sa;
        if (ao <= 0.0) { return dst; }
        return vec4((dst.rgb * kept + bg.rgb * kept_bg + c.rgb * sa) / ao, min(ao, 1.0));
    }
    return fx_composite(d, dst, vec4(c.rgb, c.a * k));
}

// Outside strokes (A = the exterior result before them, B = the layer, C = coverage so far in
// `.r`, layer alpha in `.g` and estimated edge coverage in `.b`, D
// (`layer_tex`) = accumulated premultiplied colour). Each stroke takes its band × opacity not yet
// covered above it; `kind` 0 accumulates that share of the stroke blended over A at full
// coverage, `kind` 1 the coverage.
@fragment
fn fs_fxstroke(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let d = doc_px(p);
    let a = textureLoad(tex_b, p, 0).a;
    let outline = (op.flags & F_OUTLINE) != 0u;
    let first = (op.flags & F_FIRST) != 0u;
    let vector = (op.flags & F_VECTOR) != 0u;
    let cv = textureLoad(tex_c, p, 0);
    let cover = cv.r;
    let lay_a = cv.g;
    let premerged = (op.flags & F_PREMERGE) != 0u;
    var k = map_value(d, 0.0);
    if (premerged) {
        if (!outline && vector && a > INSIDE_EPS) {
            k = 0.0;
        }
    } else if (outline) {
        k = k * outline_share(a, lay_a);
    } else if (a > INSIDE_EPS) {
        // Pixel layers: the stroke shows beneath only through the part the shape leaves
        // (`effects.rs`): (1 - a) / (1 - layer alpha), none beneath a fully covered pixel.
        // Shape layers without an outline use the estimate, or full coverage if none.
        let edge = select(a, cv.b, vector);
        k = k * outline_share(edge, lay_a);
    }
    var cov = k * op.opacity;
    if (op.mode == M_DISSOLVE) {
        // effects.rs: a Dissolve stroke covers each pixel fully or not at all.
        cov = select(0.0, 1.0, cov > 0.0 && dissolve_noise(d) < cov);
    }
    let share = cov * (1.0 - cover);
    if (op.kind == 1) { return vec4(cover + share, lay_a, cv.b, 0.0); }
    var acc = vec4(0.0);
    if (!first) { acc = textureLoad(layer_tex, p, 0); }
    if (share > 0.0) {
        let base = textureLoad(tex_a, p, 0);
        var bl = base;
        if (i32(op.p2.z) != 3) {
            let c = fx_color(d);
            bl = composite(op.mode, base, vec4(c.rgb, c.a), 1.0);
        }
        acc += share * vec4(bl.rgb * bl.a, bl.a);
    }
    return acc;
}

// Resolve outside strokes: A = exterior result, B = accumulated colour, C = coverage.
@fragment
fn fs_fxstrokeend(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let w = textureLoad(tex_a, p, 0);
    let cover = textureLoad(tex_c, p, 0).r;
    if (cover <= 0.0) { return w; }
    let acc = textureLoad(tex_b, p, 0);
    let k = 1.0 - min(cover, 1.0);
    let alpha = w.a * k + acc.a;
    if (alpha <= 0.0) { return w; }
    return vec4((w.rgb * w.a * k + acc.rgb) / alpha, min(alpha, 1.0));
}

fn mix_premul(a: vec4<f32>, b: vec4<f32>, k: f32) -> vec4<f32> {
    let alpha = a.a + (b.a - a.a) * k;
    if (alpha <= 0.0) { return vec4(0.0); }
    return vec4((a.rgb * a.a + (b.rgb * b.a - a.rgb * a.a) * k) / alpha, alpha);
}

fn mix_premul_g(a: vec4<f32>, b: vec4<f32>, k: f32, gamma_on: bool) -> vec4<f32> {
    let lab = !gamma_on && (op.flags & F_LAB) != 0u;
    if (!gamma_on && !lab) { return mix_premul(a, b, k); }
    let alpha = a.a + (b.a - a.a) * k;
    if (alpha <= 0.0) { return vec4(0.0); }
    let wa = (1.0 - k) * a.a / alpha;
    let wb = k * b.a / alpha;
    if (lab) {
        if (wa > 0.0 && wb > 0.0) {
            let m = srgb_to_lab(a.rgb) * wa + srgb_to_lab(b.rgb) * wb;
            return vec4(lab_to_srgb(m), alpha);
        }
        return mix_premul(a, b, k);
    }
    let g = op.p4.w;
    let pw = wa * text_enc(a.rgb, g) + wb * text_enc(b.rgb, g);
    return vec4(text_dec(pw, g), alpha);
}

// The layer with its interior effects (B) over the exterior result (A) in the layer's mode, then
// layer opacity against the backdrop C. F_ATOP: C is a clipping base: effects were painted over
// it as if opaque and the base keeps its alpha.
@fragment
fn fs_fxmerge(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    var w = textureLoad(tex_a, p, 0);
    var l = textureLoad(tex_b, p, 0);
    let c = textureLoad(tex_c, p, 0);
    if ((op.flags & F_LAYER_SHAPE) != 0u) {
        // fs_fxinit INIT_INSIDE then INIT_ALPHA, on the shape in B.
        l = vec4(l.rgb, select(0.0, op.p0.x, l.a > INSIDE_EPS) * min(l.a, 1.0));
    }
    if ((op.flags & F_NO_LAYER) == 0u) {
        if ((op.flags & F_PREMERGE) != 0u) {
            let k = min(textureLoad(layer_tex, p, 0).a, 1.0);
            if (k > 0.0) { w = mix_premul_g(w, l, k, (op.flags & F_TEXT_GAMMA) != 0u); }
        } else if (l.a > 0.0) {
            w = composite_g(op.mode, w, l, 1.0, (op.flags & F_TEXT_GAMMA) != 0u);
        }
    }
    let atop = (op.flags & F_ATOP) != 0u;
    var before = c;
    if (atop) { before = vec4(c.rgb, 1.0); }
    var o: vec4<f32>;
    if (op.mode == M_DISSOLVE) {
        // Match the CPU effects compositor: opacity gates the completed stack, not
        // its individual colours or alpha. Use document coordinates across chunks.
        o = select(before, w, dissolve_noise(doc_px(p)) < op.opacity);
    } else {
        o = mix_premul(before, w, op.opacity);
    }
    if (atop) {
        if (c.a > 0.0) { return vec4(o.rgb, c.a); }
        return c;
    }
    return o;
}

// The cached stack above a boundary (`suffix.rs`) applied to its backdrop A. That stack is
// affine in the premultiplied backdrop x: with F0, F1 and F2 (B, C, layer_tex) the stack rendered
// over transparent, opaque black and opaque white, it gives F0 + (F1 - F0) x.a + (F2 - F1) x.rgb.
@fragment
fn fs_suffix(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let x = textureLoad(tex_a, p, 0);
    let f0 = textureLoad(tex_b, p, 0);
    let f1 = textureLoad(tex_c, p, 0);
    let f2 = textureLoad(layer_tex, p, 0);
    let c0 = f0.rgb * f0.a;
    let c1 = f1.rgb * f1.a;
    let c2 = f2.rgb * f2.a;
    let a = f0.a + (f1.a - f0.a) * x.a;
    if (a <= 0.0) { return vec4(0.0); }
    return vec4((c0 + (c1 - c0) * x.a + (c2 - c1) * (x.rgb * x.a)) / a, a);
}

// ---- effect maps (compose::effects::build_maps) ----------------------------------------------
//
// Targets cover the effect region (`chunk` = region origin and size); reads outside it return 0,
// like `Map::get`. Each kernel mirrors one step of the CPU map builders. The shape and its
// distance fields come from the CPU (`compose::layer_shape`, `compose::effects::distance_field`).

fn ra(p: vec2<i32>) -> f32 {
    if (inside(p, chunk.size)) { return textureLoad(tex_a, p, 0).r; }
    return 0.0;
}
fn mout(v: f32) -> vec4<f32> { return vec4(v, 0.0, 0.0, 1.0); }

// Map::shifted, whole-pixel or sub-pixel: p0 = (dx, dy, outside, invert). The invert is taken per
// tap, as the CPU inverts its map before sampling it and uses `outside` for taps off the map. A
// whole-pixel offset weights its four taps 1 and 0, so it reads exactly the one texel the old
// whole-pixel path read; the arithmetic order matches `Map::shifted` term by term.
fn mtap(p: vec2<i32>, outside: f32, invert: f32) -> f32 {
    if (!inside(p, chunk.size)) { return outside; }
    let v = textureLoad(tex_a, p, 0).r;
    if (invert > 0.5) { return 1.0 - v; }
    return v;
}
@fragment
fn fs_mshift(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let fx = floor(op.p0.x);
    let fy = floor(op.p0.y);
    let ax = op.p0.x - fx;
    let ay = op.p0.y - fy;
    let s = p - vec2<i32>(i32(fx), i32(fy));
    let v00 = mtap(s, op.p0.z, op.p0.w);
    let v10 = mtap(s - vec2<i32>(1, 0), op.p0.z, op.p0.w);
    let v01 = mtap(s - vec2<i32>(0, 1), op.p0.z, op.p0.w);
    let v11 = mtap(s - vec2<i32>(1, 1), op.p0.z, op.p0.w);
    let top = v00 * (1.0 - ax) + v10 * ax;
    let bot = v01 * (1.0 - ax) + v11 * ax;
    return mout(top * (1.0 - ay) + bot * ay);
}

// effects::dilate: inside (distance < 0) min(A + r, 1), else max(A, clamp(r + 0.5 - dist_outside));
// B = distances, p0.x = r.
@fragment
fn fs_mdilate(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let a = textureLoad(tex_a, p, 0).r;
    let d = textureLoad(tex_b, p, 0).r;
    if (d < 0.0) { return mout(min(a + op.p0.x, 1.0)); }
    return mout(max(a, clamp(op.p0.x + 0.5 - d, 0.0, 1.0)));
}

// effects::blur, one separable pass: p0 = (vertical, radius); weights in LUT row 0; zero outside
// the region.
@fragment
fn fs_mblur(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let r = i32(op.p0.y);
    var step = vec2(1, 0);
    var n = chunk.size.x;
    var c = p.x;
    if (op.p0.x > 0.5) {
        step = vec2(0, 1);
        n = chunk.size.y;
        c = p.y;
    }
    var acc = 0.0;
    for (var k = 0; k <= 2 * r; k++) {
        let i = c + k - r;
        if (i >= 0 && i < n) {
            acc += textureLoad(tex_a, p + step * (k - r), 0).r * textureLoad(lut_tex, vec2(k, 0), 0).r;
        }
    }
    return mout(acc);
}

// Precise glow from a distance map (`effects::glow_map`): p0 = (solid, soft, alpha distance scale, contour).
// Coverage is 0.5 at the spread edge falling to 0 at `size + 1` px centre to centre (the field
// is 0.5 px short of that), solid within the spread / choke. For #14955, tex_b is the shape alpha.
// p1.x selects a variant: 1 the Inner Glow inside translucent shapes (#14928, p1.yzw its
// parameters), 2 the ramp continued through the spread for a higher-Range linear Outer Glow (#26288).
@fragment
fn fs_mglow(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    if (op.p1.x > 0.5 && op.p1.x < 1.5) {
        let a = textureLoad(tex_b, p, 0).r;
        if (a == 0.0) { return mout(0.0); }
        // Linear contour and 50% Range double the raw falloff.
        let d = textureLoad(tex_a, p, 0).r + 0.5;
        var ramp = 1.0;
        if (d > 0.0) { ramp = clamp(1.0 - d / op.p0.y, 0.0, 1.0); }
        var uniform_w = 0.0;
        if (a < 1.0) { uniform_w = partial_alpha_patch(p, a); }
        if (uniform_w > 0.0) {
            let plateau = 1.0 - (a + op.p1.y) / op.p0.y;
            ramp = ramp + uniform_w * (plateau - ramp);
        }
        return mout(ramp * a);
    }
    var d = textureLoad(tex_a, p, 0).r + 0.5;
    if (op.p0.z > 0.0 && d == 0.0) {
        let a = textureLoad(tex_b, p, 0).r;
        if (a > 0.0 && a < 1.0) {
            // The 3x3 neighbourhood clamped at the map edge (`paint::glow_alpha_weight`): the
            // adjustment fades out as the most opaque neighbour exceeds `a` by 0.125 (GLOW_ALPHA_RANGE).
            var hi = a;
            for (var j = -1; j <= 1; j++) {
                for (var i = -1; i <= 1; i++) {
                    let q = clamp(p + vec2(i, j), vec2(0), chunk.size - vec2(1));
                    let n = textureLoad(tex_b, q, 0).r;
                    hi = max(hi, n);
                }
            }
            d = (1.0 - a) * op.p0.z * (1.0 - smoothstep(0.0, 0.125, hi - a));
        }
    }
    let ramp = 1.0 - (d - op.p0.x) / op.p0.y;
    var m = 0.5 * clamp(ramp, 0.0, 1.0);
    if (op.p1.x > 1.5) {
        m = clamp(0.5 * ramp, 0.0, 1.0);
    } else if (d <= op.p0.x) { m = 1.0; }
    if (op.p0.w > 0.5) { m = lut(0, m); }
    return mout(m);
}

// How much a translucent pixel follows the uniform-patch value (`effects::translucent_patch`):
// 1 for a uniform neighbourhood, falling linearly to 0 as the non-zero neighbours' alpha range
// grows (p1.z = slack, p1.w = limit). Pixels outside the chunk count as transparent; an
// isolated partial pixel (fewer than four non-zero pixels around it) gets 0.
fn partial_alpha_patch(p: vec2<i32>, a: f32) -> f32 {
    var covered = 1.0;
    var low = a;
    var high = a;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = p + vec2(dx, dy);
            if ((dx == 0 && dy == 0) || any(q < vec2(0)) || any(q >= chunk.size)) { continue; }
            let v = textureLoad(tex_b, q, 0).r;
            if (v != 0.0) {
                covered += 1.0;
                low = min(low, v);
                high = max(high, v);
            }
        }
    }
    if (covered < 4.0) { return 0.0; }
    let variation = (high - low - op.p1.z) / (op.p1.w - op.p1.z);
    return (1.0 - clamp(variation, 0.0, 1.0)) * (1.0 - smoothstep(0.5, 1.0, a));
}

// Softer Gaussian Outer Glow (#15302). Match effects::paint::antialias_glow on the CPU.
fn glow_contour(p: vec2<i32>, a: f32) -> f32 {
    let b = mtap(p + vec2<i32>(1, 0), 0.0, 0.0);
    let c = mtap(p + vec2<i32>(0, 1), 0.0, 0.0);
    let d = mtap(p + vec2<i32>(1, 1), 0.0, 0.0);
    if (a == b && a == c && a == d) { return lut(0, a); }
    var sum = 0.0;
    for (var y = 0; y < 2; y++) {
        let t = (1.0 / 3.0 - 0.25) + f32(y) * 0.5;
        let left = a + (c - a) * t;
        let right = b + (d - b) * t;
        for (var x = 0; x < 2; x++) {
            let u = (1.0 / 3.0 - 0.25) + f32(x) * 0.5;
            sum += lut(0, left + (right - left) * u);
        }
    }
    return sum * 0.25;
}

// Last step of a coverage map: p0 = (|A - B| (satin), 1 - v (1: before the contour, 2: after it,
// as a centre-source inner glow), contour (1: LUT row 0, 2: supersampled), × shape (`layer_tex`)).
@fragment
fn fs_mfinish(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    var v = textureLoad(tex_a, p, 0).r;
    if (op.p0.x > 0.5) { v = abs(v - textureLoad(tex_b, p, 0).r); }
    if (op.p0.y > 0.5 && op.p0.y < 1.5) { v = 1.0 - v; }
    if (op.p0.z > 1.5) { v = glow_contour(p, v); }
    else if (op.p0.z > 0.5) { v = lut(0, v); }
    if (op.p1.x > 0.5) {
        // Inner Glow: integrate the bilinear contoured falloff over a centred unit pixel.
        // Each axis contributes [1/8, 3/4, 1/8], before the original shape alpha clips it.
        var area = 36.0 * v;
        for (var j = -1; j <= 1; j++) {
            for (var i = -1; i <= 1; i++) {
                if (i == 0 && j == 0) { continue; }
                let q = clamp(p + vec2(i, j), vec2(0), chunk.size - vec2(1));
                var a = textureLoad(tex_a, q, 0).r;
                if (op.p0.z > 0.5) { a = lut(0, a); }
                area += select(1.0, 6.0, i == 0 || j == 0) * a;
            }
        }
        v = area * (1.0 / 64.0);
    }
    if (op.p0.y > 1.5) { v = 1.0 - v; }
    if (op.p0.w > 0.5) { v = v * textureLoad(layer_tex, p, 0).r; }
    return mout(v);
}

// Chiselled bevel height from A = dist_inside, B = dist_outside (`effects::bevel_chisel_h`):
// p0 = (paint (0 outer, 1 both / emboss, 2 inner), size, Chisel Soft).
@fragment
fn fs_mbevelh(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let din = textureLoad(tex_a, p, 0).r;
    let dout = textureLoad(tex_b, p, 0).r;
    let size = op.p0.y;
    var h: f32;
    // The ramp spans size + 1 px, from half a pixel beyond the edge (`effects::bevel_chisel_h`).
    let ramp = size + 1.0;
    let soft = op.p0.z > 0.5;
    switch i32(op.p0.x) {
        case 0: {
            if (soft) {
                h = select((size + 2.0) / ramp, 1.0 - clamp((dout + 0.5) / ramp, 0.0, 1.0), dout > 0.0);
            } else {
                let top = (size + 2.0) / ramp;
                h = select(top, clamp((size + 1.5 - dout) / ramp, 0.0, top), dout > 0.0);
            }
        }
        case 1: {
            let half = size / 2.0 + 0.5;
            if (din > 0.0) {
                h = 0.5 + 0.5 * clamp(din / half, 0.0, 1.0);
            } else {
                h = 0.5 - 0.5 * clamp(dout / half, 0.0, 1.0);
            }
        }
        default: {
            if (soft) {
                h = select(0.0, clamp((din + 1.5) / ramp, 0.0, (size + 2.0) / ramp), din > 0.0);
            } else {
                h = select(0.0, clamp((din + 0.5) / ramp, 0.0, 1.0), din > 0.0);
            }
        }
    }
    return mout(h);
}

// Shape coverage at `q` for `irregular_shape`, 0 off the region (as `Map::get` reads off the map).
fn shape_cover(q: vec2<i32>) -> f32 {
    if (inside(q, chunk.size)) { return textureLoad(tex_a, q, 0).r; }
    return 0.0;
}

fn partial_cover(v: f32) -> bool { return v > INSIDE_EPS && v < 1.0 - INSIDE_EPS; }

// `effects::bevel::is_irregular` at `q` (shape in A): a partially covered pixel, or a 2x2 block
// at `q` without one that has three covered pixels or two diagonal ones (a bend of a curved or
// diagonal edge).
fn irregular_shape(q: vec2<i32>, v: f32) -> bool {
    if (partial_cover(v)) { return true; }
    let vb = shape_cover(q + vec2(1, 0));
    let vc = shape_cover(q + vec2(0, 1));
    let vd = shape_cover(q + vec2(1, 1));
    if (partial_cover(vb) || partial_cover(vc) || partial_cover(vd)) { return false; }
    let a = v > 0.5;
    let b = vb > 0.5;
    let c = vc > 0.5;
    let d = vd > 0.5;
    let covered = i32(a) + i32(b) + i32(c) + i32(d);
    return covered == 3 || (covered == 2 && a == d);
}

// One pass of `effects::bevel::partial_within` over a square window of p0.y px: p0.x = 0 marks
// the pixels with an irregular shape pixel (A; partially covered, or a bend of a curved or
// diagonal edge) within reach along the row, p0.x = 1 those with a pixel that pass (A) marked
// within reach down the column. Off the region reads unmarked.
@fragment
fn fs_mpartial(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let r = i32(op.p0.y);
    let columns = op.p0.x > 0.5;
    var dir = vec2(1, 0);
    if (columns) { dir = vec2(0, 1); }
    var found = 0.0;
    for (var k = -r; k <= r; k++) {
        let q = p + dir * k;
        if (inside(q, chunk.size)) {
            let v = textureLoad(tex_a, q, 0).r;
            var hit = false;
            if (columns) { hit = v > 0.5; } else { hit = irregular_shape(q, v); }
            if (hit) {
                found = 1.0;
                break;
            }
        }
    }
    return mout(found);
}

// Bevel shading of the blurred height map A over shape S (`layer_tex`): p0 = light vector,
// sin(altitude); p1 = (depth, outer, shadow (else highlight), contour (LUT row 0)).
@fragment
fn fs_mbevelshade(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let s = textureLoad(layer_tex, p, 0).r;
    // effects::bevel_maps' on_bevel: the height above BEVEL_H_EPS (emboss styles: or a
    // 4-neighbour's).
    let own = ra(p);
    var hmax = own;
    // p3.x: an outer bevel, which also reaches one pixel past its ramp or blur.
    if (op.p1.y > 1.5 || op.p3.x > 0.5) {
        hmax = max(max(hmax, max(ra(p + vec2(1, 0)), ra(p - vec2(1, 0)))), max(ra(p + vec2(0, 1)), ra(p - vec2(0, 1))));
    }
    // p3.w: that reach is withheld where B marks an irregular shape pixel (anti-aliased, curved
    // or diagonal edge) within `BevelGeom::reach_hard_radius` (`fs_mpartial`).
    if (op.p3.w > 0.5 && own <= 1e-5 && hmax > 1e-5 && textureLoad(tex_b, p, 0).r > 0.5) {
        hmax = own;
    }
    let outside = select(0.0, 1.0, s < 1.0 - INSIDE_EPS && hmax > 1e-5);
    // p1.y: 0 inside (× alpha), 1 under the edge and outside (outer bevel), 2 / 3 emboss / pillow
    // emboss (inside where the shape is, plus the outside half, flipped for pillow, × 1 − alpha).
    if (op.p1.y < 0.5) { return mout(bevel_part(p, op.p1.x, s)); }
    if (op.p1.y < 1.5) { return mout(bevel_part(p, op.p1.x, outside)); }
    var inner = 0.0;
    if (s > INSIDE_EPS) { inner = bevel_part(p, op.p1.x, s); }
    let od = select(op.p1.x, -op.p1.x, op.p1.y > 2.5);
    return mout(inner + bevel_part(p, od, outside) * (1.0 - min(s, 1.0)));
}

// One bevel shading value (`bevel_maps`' shade_into): highlight (p1.z = 0) or shadow amount for
// height-gradient scale `depth`, times `region`, with the shading through the gloss contour.
fn bevel_part(p: vec2<i32>, depth: f32, region: f32) -> f32 {
    var gx = (ra(p + vec2(1, 0)) - ra(p - vec2(1, 0))) * 0.5 * depth;
    var gy = (ra(p + vec2(0, 1)) - ra(p - vec2(0, 1))) * 0.5 * depth;
    // p3.y: a measured textured bevel (#14841) takes each difference of the height averaged over
    // the three pixels across it (`bevel_maps`' smooth_gradient).
    if (op.p3.y > 0.5) {
        let up = vec2(0, 1);
        let rt = vec2(1, 0);
        gx = (ra(p + rt - up) + ra(p + rt) + ra(p + rt + up) - ra(p - rt - up) - ra(p - rt) - ra(p - rt + up)) * (0.5 / 3.0) * depth;
        gy = (ra(p + up - rt) + ra(p + up) + ra(p + up + rt) - ra(p - up - rt) - ra(p - up) - ra(p - up + rt)) * (0.5 / 3.0) * depth;
    }
    let n = vec3(-gx, -gy, 1.0);
    let len = sqrt(n.x * n.x + n.y * n.y + 1.0);
    let shade = (n.x * op.p0.x + n.y * op.p0.y + n.z * op.p0.z) / len;
    let se = op.p0.w;
    var k = shade - se;
    // effects::bevel_maps: the gloss contour maps the shading; a flat face's unmapped shading
    // stays the neutral (#7360).
    if (op.p1.w > 0.5) { k = lut(0, shade) - se; }
    var v = 0.0;
    if (op.p1.z > 0.5) {
        // effects::bevel_maps: an inner bevel lit from the horizon (p3.z) casts no shadow.
        if (k <= 0.0 && op.p3.z < 0.5) { v = clamp(-k / max(se, 1e-3), 0.0, 1.0) * region; }
    } else if (k > 0.0) {
        v = clamp(k / max(1.0 - se, 1e-3), 0.0, 1.0) * region;
    }
    return v;
}

// Bevel texture (`effects::bevel_height`): A + k × luminance of the pattern (× its alpha; 1 −
// that when inverted); p0 = (k, invert), placement in p3 / p4 as for pattern paints.
@fragment
fn fs_mbeveltex(in: VOut) -> @location(0) vec4<f32> {
    let p = local(in.pos);
    let c = pattern_sample(doc_px(p));
    var l = (0.299 * c.r + 0.587 * c.g + 0.114 * c.b) * c.a;
    if (op.p0.y > 0.5) { l = 1.0 - l; }
    return mout(textureLoad(tex_a, p, 0).r + op.p0.x * l);
}

// Stroke band from a distance map: clamp(width + 0.5 - d), p0.x = width.
@fragment
fn fs_mstroke(in: VOut) -> @location(0) vec4<f32> {
    let d = textureLoad(tex_a, local(in.pos), 0).r;
    return mout(clamp(op.p0.x + 0.5 - d, 0.0, 1.0));
}
