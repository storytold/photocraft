pub(super) const CANVAS_WGSL: &str = r#"
struct View {
    a: vec4<f32>, // screen_w, screen_h, scale (device px per doc px), pixels_per_point
    b: vec4<f32>, // doc origin x, y (device px), doc w, h (doc px)
    c: vec4<f32>, // filter mode (0 trilinear, 1 bilinear, 2 sharp, 3 nearest), lod, exact doc origin - snapped origin x, y (device px)
    d: vec4<f32>, // unused, unused, display (0 none, 1 LUT, 2 LUT + gamut, 3 matrix/shaper), output linear
    e: vec4<f32>, // unused rgb, gamut warning opacity
    f: vec4<f32>, // unused rgb, 32-bit preview gain (2^exposure; 0 = off)
    g: vec4<f32>, // gamut warning rgb, 32-bit preview 1 / gamma
    h: vec4<f32>, // cos, sin, center_doc_x, center_doc_y
};
struct Tile { r: vec4<f32>, core: vec4<f32>, m: vec4<f32> }; // x, y, w, h in doc px; drawn x0, y0, x1, y1; mip levels

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var samp: sampler;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var<uniform> tile: Tile;
@group(2) @binding(0) var lut: texture_3d<f32>;
@group(2) @binding(1) var display_curves: texture_2d<f32>;
struct DisplayMatrix { r: vec4<f32>, g: vec4<f32>, b: vec4<f32> };
@group(2) @binding(2) var<uniform> display_matrix: DisplayMatrix;

fn curve_entry(index: u32) -> vec3<f32> {
    let width = textureDimensions(display_curves).x;
    return textureLoad(display_curves, vec2<i32>(i32(index % width), i32(index / width)), 0).rgb;
}

fn display_curve(c: vec3<f32>, offset: u32, intervals: f32) -> vec3<f32> {
    let p = clamp(c, vec3(0.0), vec3(1.0)) * intervals;
    let lo = vec3<u32>(floor(p));
    let hi = min(lo + vec3(1u), vec3(u32(intervals)));
    let f = fract(p);
    return vec3(
        mix(curve_entry(offset + lo.r).r, curve_entry(offset + hi.r).r, f.r),
        mix(curve_entry(offset + lo.g).g, curve_entry(offset + hi.g).g, f.g),
        mix(curve_entry(offset + lo.b).b, curve_entry(offset + hi.b).b, f.b)
    );
}

fn matrix_display(c: vec3<f32>) -> vec3<f32> {
    // Layout matches cms::GpuMatrixShaper: 4097 input entries, then 4096 inverse-curve
    // entries indexed by the fourth root. This preserves near-black precision without
    // interpolating across clipped corners of a coarse RGB cube.
    let v = vec4(display_curve(c, 0u, 4096.0), 1.0);
    let linear = vec3(dot(display_matrix.r, v), dot(display_matrix.g, v), dot(display_matrix.b, v));
    let u = sqrt(sqrt(clamp(linear, vec3(0.0), vec3(1.0))));
    return display_curve(u, 4097u, 4095.0);
}

struct VOut { @builtin(position) pos: vec4<f32> };

// Corner `i` of the quad's two triangles: (0, 0), (1, 0), (0, 1), (0, 1), (1, 0), (1, 1). Picked with selects, not
// read from an array: GLSL ES on Mali refuses an array with no precision (#23355).
fn corner(i: u32) -> vec2<f32> {
    return vec2(select(0.0, 1.0, i == 1u || i >= 4u), select(0.0, 1.0, i == 2u || i == 3u || i >= 5u));
}

fn px_to_clip(p: vec2<f32>) -> vec4<f32> {
    let n = p / view.a.xy * 2.0 - 1.0;
    return vec4(n.x, -n.y, 0.0, 1.0);
}

fn screen_center() -> vec2<f32> {
    return view.b.xy + view.h.zw * view.a.z;
}

fn doc_to_px(d: vec2<f32>) -> vec2<f32> {
    let cs = view.h.xy;
    let q = d - view.h.zw;
    let r = vec2(q.x * cs.x - q.y * cs.y, q.x * cs.y + q.y * cs.x);
    return screen_center() + r * view.a.z;
}

fn px_to_doc(p: vec2<f32>) -> vec2<f32> {
    let cs = view.h.xy;
    let q = (p - screen_center()) / view.a.z;
    return vec2(q.x * cs.x + q.y * cs.y, -q.x * cs.y + q.y * cs.x) + view.h.zw;
}


fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3(2.4));
    return select(hi, lo, c <= vec3(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let hi = 1.055 * pow(max(c, vec3(1e-12)), vec3(1.0 / 2.4)) - 0.055;
    return select(hi, c * 12.92, c <= vec3(0.0031308));
}

// --- document tiles ------------------------------------------------------------------------

// Transform associated light before adding it to a covered sample. Using the
// covered sample's alpha to unassociate both would clip bright emitting edges.
fn display_colour(sampled: vec4<f32>) -> vec4<f32> {
    var col = sampled;
    if (col.a <= 0.0 && all(col.rgb <= vec3(0.0))) { return vec4(0.0); }
    let weight = select(col.a, 1.0, col.a <= 0.0);
    if (view.f.w > 0.0) {
        // View › 32-bit Preview Options: exposure and gamma in linear light on the sRGB-encoded
        // texture value, before the display LUT. A float canvas keeps values above 1.0, so they
        // are brought into range by the exposure instead of clipped.
        let lin = srgb_to_linear(max(col.rgb / weight, vec3(0.0))) * view.f.w;
        let v = linear_to_srgb(min(pow(max(lin, vec3(1e-12)), vec3(view.g.w)), vec3(1.0)));
        col = vec4(v * weight, col.a);
    }
    if (view.d.z > 0.5) {
        // Colour management, Proof Colors, Gamut Warning: the document's display LUT (alpha flags
        // out-of-gamut colours).
        let c = clamp(col.rgb / weight, vec3(0.0), vec3(1.0));
        var shown: vec3<f32>;
        if (view.d.z > 2.5) {
            shown = matrix_display(c);
        } else {
            let n = f32(textureDimensions(lut).x);
            let l = textureSampleLevel(lut, samp, (c * (n - 1.0) + 0.5) / n, 0.0);
            shown = select(l.rgb, mix(l.rgb, view.g.xyz, view.e.w), view.d.z > 1.5 && l.a > 0.5);
        }
        col = vec4(shown * weight, col.a);
    }
    // Document pixels only, premultiplied: the canvas draws the checkerboard under them and the pixel grid over them.
    var rgb = col.rgb;
    if (view.d.w > 0.5) {
        rgb = srgb_to_linear(rgb / weight) * weight;
    }
    return vec4(rgb, col.a);
}

// The fraction of the span [lo, hi) that texel `i` covers.
fn box_weight(lo: f32, hi: f32, i: f32) -> f32 {
    return max(min(hi, i + 1.0) - max(lo, i), 0.0) / (hi - lo);
}

// Zoomed out: the average of the texels under one screen pixel, `lod` levels below the
// texture's (`c`: level-0 texel coordinates of the pixel centre), read over the pixel's whole
// footprint (one to two texels a side) on the finer of the two levels around `lod`. Trilinear
// filtering blends that level with the coarser one, which blurs every zoom between them
// (#24460). At whole levels (50 %, 25 %) the footprint is one texel, centred on it: the same
// texels as before. This is the level the background redraw's reduced picture goes to
// (`preview_level`), and a footprint of at most two texels stays inside a viewport page's
// one-texel apron.
fn area_average(c: vec2<f32>, lod: f32) -> vec4<f32> {
    let level = clamp(floor(lod), 0.0, tile.m.x - 1.0);
    let dims = vec2<i32>(textureDimensions(tex, i32(level)));
    // A level's side is half the one before, rounded down, and its texels average their share of
    // the whole side (`MIP_WGSL`): map by the level's real size, which an odd side makes a little
    // more than half.
    let k = vec2<f32>(dims) / vec2<f32>(textureDimensions(tex, 0));
    let at = c * k;
    let r = clamp(exp2(lod) * k, vec2(1.0), vec2(2.0)) * 0.5;
    let lo = at - r;
    let hi = at + r;
    // Texel `i` covers [i, i + 1): the span starts in texel floor(lo) and covers at most three.
    let first = floor(lo);
    var sum = vec4(0.0);
    var light = vec3(0.0);
    for (var y = 0; y < 3; y++) {
        let ty = first.y + f32(y);
        let wy = box_weight(lo.y, hi.y, ty);
        if (wy <= 0.0) { continue; }
        for (var x = 0; x < 3; x++) {
            let tx = first.x + f32(x);
            let w = box_weight(lo.x, hi.x, tx) * wy;
            if (w <= 0.0) { continue; }
            let q = clamp(vec2<i32>(vec2(tx, ty)), vec2(0), dims - 1);
            let tap = textureLoad(tex, q, i32(level));
            if (tap.a == 0.0 && any(tap.rgb > vec3(0.0))) {
                light += display_colour(tap).rgb * w;
            } else {
                sum += tap * w;
            }
        }
    }
    return display_colour(sum) + vec4(light, 0.0);
}

fn bilinear(uv: vec2<f32>) -> vec4<f32> {
    let col = textureSampleLevel(tex, samp, uv, 0.0);
    // A unit-width box has the bilinear weights. Visit its taps separately only
    // when a nonlinear display step could mix light with unrelated coverage.
    if (col.a < 1.0 && any(col.rgb > vec3(0.0)) && (view.f.w > 0.0 || view.d.z > 0.5 || view.d.w > 0.5)) {
        return area_average(uv * vec2<f32>(textureDimensions(tex, 0)), 0.0);
    }
    return display_colour(col);
}

@vertex
fn vs_tile(@builtin(vertex_index) vi: u32) -> VOut {
    // The texels are drawn from the snapped origin (crisp at 100 %), but the document's outer edge sits where the
    // canvas draws the checkerboard and the edge, at the exact origin: there it shows the edge texels, never a line
    // of checkerboard, and nothing past it (#17099). Inner tile edges stay put, so tiles still meet.
    var q = clamp(tile.r.xy + tile.r.zw * corner(vi), vec2(0.0), view.b.zw);
    let cs = view.h.xy;
    let s = view.c.zw / view.a.z;
    let shift = vec2(s.x * cs.x + s.y * cs.y, -s.x * cs.y + s.y * cs.x);
    let outer = (q <= vec2(0.0)) | (q >= view.b.zw);
    q = select(q, q + shift, outer);
    return VOut(px_to_clip(doc_to_px(q)));
}

@fragment
fn fs_tile(in: VOut) -> @location(0) vec4<f32> {
    let p = in.pos.xy;
    let scale = view.a.z;
    let d = px_to_doc(p);                  // document pixel coordinates
    // A viewport page's apron is only sampled; its neighbour draws those pixels. Past the document's own edge there
    // is no neighbour: the half pixel the vertex stage adds there is this page's.
    let lo = select(tile.core.xy, vec2(-1e30), tile.core.xy <= vec2(0.0));
    let hi = select(tile.core.zw, vec2(1e30), tile.core.zw >= view.b.zw);
    if (any(d < lo) || any(d >= hi)) { discard; }
    let size = tile.r.zw;
    let t = d - tile.r.xy;                 // texel coordinates within this tile
    let mode = view.c.x;
    var col: vec4<f32>;
    if (mode < 0.5) {
        let per = vec2<f32>(textureDimensions(tex, 0)) / size;
        col = area_average(t * per, view.c.y + log2(max(per.x, per.y)));
    } else if (mode < 1.5) {
        col = bilinear(t / size);
    } else if (mode < 2.5) {
        // Crisp texels with a one-device-pixel anti-aliased edge ("sharp bilinear"), worked out
        // in stored texels: a reduced viewport page's texel covers several document pixels, so
        // the edge must not depend on the reduction, only on where and how large it is drawn
        // (#11122). `per` is texels per document pixel (1 for a full-resolution texture).
        let texels = vec2<f32>(textureDimensions(tex, 0));
        let per = texels / size;
        let tt = t * per - 0.5;
        let i = floor(tt);
        let f = clamp((tt - i - 0.5) * (scale / per) + 0.5, vec2(0.0), vec2(1.0));
        col = bilinear((i + 0.5 + f) / texels);
    } else {
        // View › Pixel Art Preview: the one stored texel under the pixel centre, from the full-resolution level, never
        // an average of several (#9831).
        let texels = vec2<f32>(textureDimensions(tex, 0));
        let i = clamp(floor(t * texels / size), vec2(0.0), texels - 1.0);
        col = display_colour(textureLoad(tex, vec2<i32>(i), 0));
    }
    if (col.a <= 0.0 && all(col.rgb <= vec3(0.0))) { discard; }
    return col;
}
"#;

pub(super) const ENCODE_WGSL: &str = r#"
@group(0) @binding(0) var acc: texture_2d<f32>;
@group(0) @binding(1) var<uniform> offset: vec4<i32>; // x, y, encode sRGB, keep values above 1.0

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(acc, vec2<i32>(floor(pos.xy)) - offset.xy, 0);
    let bits = bitcast<u32>(c.a);
    let associated = bits >= 0xbf800000u && bits < 0xff000000u;
    let a = select(clamp(c.a, 0.0, 1.0), bitcast<f32>(bits - 0xbf800000u), associated);
    var rgb = max(c.rgb, vec3(0.0));
    if (offset.w == 0) {
        rgb = min(rgb, vec3(1.0));
    }
    if (offset.z != 0) {
        // Linear composite: store its sRGB encoding (8-bit precision where it matters).
        rgb = srgb_encode(rgb);
    }
    let light = min(rgb * select(a, 1.0, associated), vec3(65504.0));
    // Keep positive coverage distinct from emission on the RGBA16F target.
    let alpha = select(a, max(a, 0x1p-24f), a > 0.0 && any(light > vec3(0x1p-25f)));
    return vec4(light, alpha);
}
"#;

pub(super) const MIP_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
}

// The source texels a destination texel `i` of `n` covers along one axis of `m` source texels,
// [i·m/n, (i+1)·m/n): the first one, and the weight of each of the (at most four) from there.
// With `n = max(m / 2, 1)` the span is two texels for an even side and up to three for an odd
// one, so this is the exact area average either way, never a point sample (#17425). The first texel and the
// weights come apart, as a number and a vector: GLSL ES on Mali refuses an array with no precision (#23355).
fn span_first(i: f32, n: f32, m: f32) -> f32 {
    return floor(i * m / n);
}

fn span_weights(i: f32, n: f32, m: f32) -> vec4<f32> {
    let a = i * m / n;
    let b = (i + 1.0) * m / n;
    let lo = vec4(floor(a)) + vec4(0.0, 1.0, 2.0, 3.0);
    return max(min(vec4(b), lo + 1.0) - max(vec4(a), lo), vec4(0.0));
}

// One texel of the next mip level: the area average of the source texels it covers.
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let m = vec2<f32>(textureDimensions(src, 0));
    let n = max(floor(m / 2.0), vec2(1.0));
    let d = floor(pos.xy);
    let sx = span_weights(d.x, n.x, m.x);
    let sy = span_weights(d.y, n.y, m.y);
    let last = vec2<i32>(m) - 1;
    let origin = vec2(i32(span_first(d.x, n.x, m.x)), i32(span_first(d.y, n.y, m.y)));
    // Sum differences from the first texel, so an area of one colour comes back exactly: the
    // weights' rounding can't darken it a step per level (a half-float target may round down).
    let base = textureLoad(src, min(origin, last), 0);
    var diff = vec4(0.0);
    var total = 0.0;
    for (var y = 0; y < 4; y++) {
        let wy = sy[y];
        if (wy <= 0.0) { continue; }
        let ty = min(origin.y + y, last.y);
        for (var x = 0; x < 4; x++) {
            let w = sx[x] * wy;
            if (w <= 0.0) { continue; }
            diff += (textureLoad(src, vec2(min(origin.x + x, last.x), ty), 0) - base) * w;
            total += w;
        }
    }
    let filtered = base + diff / max(total, 1e-6);
    let alpha = select(filtered.a, max(filtered.a, 0x1p-24f), filtered.a > 0.0 && any(filtered.rgb > vec3(0x1p-25f)));
    return vec4(filtered.rgb, alpha);
}

// Writes a scratch level into the canvas texture texel for texel (`separate_mip_targets`).
@fragment
fn fs_copy(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(src, vec2<i32>(pos.xy), 0);
}
"#;
