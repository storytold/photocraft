//! Click-local red-eye correction: replace a red pupil around a click with a dark neutral grey.
//!
//! The kernel never scans a full document. Callers pass the search window ([`search_radius`]
//! around the click) plus a [`halo_radius`] margin. Pupil Size sets how wide the dark core is and
//! Darken Amount how dark it gets; neither changes how far the click searches. The pupil edge is
//! soft because the darkening fades out towards it, not because the mask is blurred: a blurred
//! mask would tint the pixels around the pupil (sclera, iris) instead of leaving them alone.

/// Largest window (search + halo) the engine may allocate, in pixels on a side.
pub const MAX_WINDOW: u32 = 512;
/// Clicks one command may apply in a single history step.
pub const MAX_POINTS: usize = 64;
/// Default half-width for callers without document dimensions. Also provides context for measuring small pupils.
pub const SEARCH_RADIUS: f32 = 64.0;

/// Margin beyond the pupil measurement area, in pixels.
pub fn halo_radius() -> i32 {
    1
}

/// Range check for a raw Pupil Size: the read rect (`4 + 1.2 × size` + halo) the value would have
/// needed when Pupil Size set the search radius, before clamping it to 1..=100. The engine keeps
/// rejecting values whose side would exceed [`MAX_WINDOW`].
///
/// `None` when `pupil_size` is non-finite or the side would overflow [`MAX_WINDOW`].
pub fn unclamped_window_side(pupil_size: f32) -> Option<u32> {
    if !pupil_size.is_finite() {
        return None;
    }
    let r = 4.0 + 1.20 * pupil_size;
    if !r.is_finite() {
        return None;
    }
    let half = r.abs() + halo_radius() as f32;
    if !half.is_finite() || half > (MAX_WINDOW as f32) {
        return None;
    }
    let side = (2.0 * half + 1.0).ceil();
    if !side.is_finite() || side > MAX_WINDOW as f32 {
        return None;
    }
    Some(side as u32)
}

fn luma(p: [f32; 4]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// Whether `p` is a visible red-eye pixel. A pixel with zero (or NaN) alpha is never one, whatever
/// RGB it still holds after erasing: otherwise it could join the pupil's region and run it out to
/// the window edge, where [`is_pupil_shaped`] rejects the whole region (#16148 review). Alpha is
/// the normalised 0..=1 value at every bit depth, and 1 on a layer without alpha.
fn is_red_eye(p: [f32; 4]) -> bool {
    let (r, g, b) = (p[0], p[1], p[2]);
    if !(r.is_finite() && g.is_finite() && b.is_finite() && p[3] > 0.0) {
        return false;
    }
    if r <= g + 0.15 || r <= b + 0.15 {
        return false;
    }
    if luma(p) >= 0.92 {
        return false;
    }
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    max - min >= 0.08
}

fn idx(x: usize, y: usize, w: usize) -> Option<usize> {
    y.checked_mul(w).and_then(|row| row.checked_add(x))
}

fn within_search(dx: i32, dy: i32, radius: f32) -> bool {
    dx.unsigned_abs().max(dy.unsigned_abs()) as f32 <= radius
}

fn nearest_seed(mask: &[bool], w: usize, h: usize, origin: (i32, i32), click: (i32, i32), radius: f32) -> Option<usize> {
    let mut best: Option<(usize, i64)> = None;
    for y in 0..h {
        for x in 0..w {
            let Some(i) = idx(x, y, w) else { continue };
            if !mask.get(i).copied().unwrap_or(false) {
                continue;
            }
            let dx = origin.0.saturating_add(x as i32).saturating_sub(click.0);
            let dy = origin.1.saturating_add(y as i32).saturating_sub(click.1);
            if !within_search(dx, dy, radius) {
                continue;
            }
            let d2 = (dx as i64).saturating_mul(dx as i64).saturating_add((dy as i64).saturating_mul(dy as i64));
            match best {
                Some((_, bd)) if d2 >= bd => {}
                _ => best = Some((i, d2)),
            }
        }
    }
    best.map(|(i, _)| i)
}

fn flood_keep(mask: &mut [bool], w: usize, h: usize, seed: usize) {
    let n = mask.len();
    if seed >= n || w == 0 {
        return;
    }
    let mut keep = vec![false; n];
    let mut stack = vec![seed];
    while let Some(i) = stack.pop() {
        let Some(slot) = keep.get_mut(i) else { continue };
        if *slot || !mask.get(i).copied().unwrap_or(false) {
            continue;
        }
        *slot = true;
        let x = i % w;
        let y = i / w;
        if x > 0 {
            stack.push(i - 1);
        }
        if x + 1 < w {
            stack.push(i + 1);
        }
        if y > 0
            && let Some(up) = i.checked_sub(w)
        {
            stack.push(up);
        }
        if y + 1 < h
            && let Some(down) = i.checked_add(w)
        {
            stack.push(down);
        }
        if stack.len() > n.saturating_mul(4) {
            break;
        }
    }
    for (m, k) in mask.iter_mut().zip(keep.iter()) {
        *m = *k;
    }
}

/// One seed pixel per separate red-eye region: a pixel of every connected `is_red_eye` component
/// in the window, as window-local `(x, y)` pairs, in the scan order of the components' first
/// pixels. The seed is the component's first pixel in scan order for which `prefer` holds (the box
/// form passes "inside the selection", so a region crossing the selection edge is clicked where it
/// can be corrected), or its first pixel when none does. Read-only; used by the box form (#12569)
/// to run [`apply`] once per region a box covers, at most `max` seeds. It decides no pixel of the
/// picture - [`apply`] still owns the correction.
pub fn region_seeds(px: &[[f32; 4]], w: usize, h: usize, max: usize, prefer: impl Fn(i32, i32) -> bool) -> Vec<(i32, i32)> {
    let n = w.saturating_mul(h);
    let mut out = Vec::new();
    if w == 0 || h == 0 || max == 0 || px.len() < n {
        return out;
    }
    let at = |i: usize| ((i % w) as i32, (i / w) as i32);
    let mut rest: Vec<bool> = px[..n].iter().map(|p| is_red_eye(*p)).collect();
    while let Some(first) = rest.iter().position(|on| *on) {
        // Flood from the first pixel to learn its whole region, then clear that region so the
        // next round finds the next one.
        let mut region = rest.clone();
        flood_keep(&mut region, w, h, first);
        let seed = region
            .iter()
            .enumerate()
            .position(|(i, on)| {
                *on && {
                    let (x, y) = at(i);
                    prefer(x, y)
                }
            })
            .unwrap_or(first);
        out.push(at(seed));
        if out.len() >= max {
            break;
        }
        for (left, on) in rest.iter_mut().zip(region.iter()) {
            if *on {
                *left = false;
            }
        }
    }
    out
}

/// Reject an incomplete region at the measurement or canvas edge, a thin streak or a sparse mask.
fn is_pupil_shaped(mask: &[bool], w: usize, h: usize, origin: (i32, i32), click: (i32, i32), radius: f32) -> bool {
    let (mut n, mut x0, mut y0, mut x1, mut y1) = (0usize, usize::MAX, usize::MAX, 0usize, 0usize);
    for (i, on) in mask.iter().enumerate() {
        if !*on || w == 0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let dx = origin.0.saturating_add(x as i32).saturating_sub(click.0);
        let dy = origin.1.saturating_add(y as i32).saturating_sub(click.1);
        if !within_search(dx, dy, radius - 1.0) || x == 0 || y == 0 || x + 1 >= w || y + 1 >= h {
            return false;
        }
        n = n.saturating_add(1);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    if n == 0 {
        return false;
    }
    let (bw, bh) = (x1.saturating_sub(x0).saturating_add(1), y1.saturating_sub(y0).saturating_add(1));
    let (long, short) = (bw.max(bh) as f64, bw.min(bh) as f64);
    long <= 3.0 * short && n as f64 >= 0.25 * long * short
}

/// How red a pixel is: `(R − max(G, B)) / R`, 0..=1.
fn redness(p: [f32; 4]) -> f32 {
    let (r, g, b) = (p[0], p[1], p[2]);
    if r > 1.0e-6 { ((r - g.max(b)) / r).clamp(0.0, 1.0) } else { 0.0 }
}

/// Redness bars tried after the plain red mask, from the weakest. Pinkish skin under a flash
/// (225,160,150) is about 0.29.
const REDNESS_BARS: [f32; 11] = [0.30, 0.35, 0.40, 0.45, 0.50, 0.55, 0.60, 0.65, 0.70, 0.75, 0.80];

/// The pupil region the click finds in the red mask `red`: the red pixels flood-filled from the
/// one nearest the click, if shaped like a pupil. Flash-lit skin passes the red test too, and a
/// pupil that touches it (an eyelid over the pupil, no white around the iris) floods into the skin
/// and runs out of the search box (#25049). The reference still corrects that pupil, so the red
/// mask is narrowed to ever redder pixels until the region is shaped like a pupil, less the skin
/// it still holds ([`peel_skin`]).
fn find_pupil(
    px: &[[f32; 4]],
    red: &[bool],
    (w, h): (usize, usize),
    origin: (i32, i32),
    click: (i32, i32),
    (radius, context): (f32, f32),
) -> Option<Vec<bool>> {
    let mut plain = red.to_vec();
    let seed = nearest_seed(&plain, w, h, origin, click, radius)?;
    flood_keep(&mut plain, w, h, seed);
    if is_pupil_shaped(&plain, w, h, origin, click, context) {
        return Some(plain);
    }
    for bar in REDNESS_BARS {
        let mut mask: Vec<bool> = red.iter().zip(px).map(|(&on, &p)| on && redness(p) >= bar).collect();
        let seed = nearest_seed(&mask, w, h, origin, click, radius)?;
        flood_keep(&mut mask, w, h, seed);
        if !is_pupil_shaped(&mask, w, h, origin, click, context) {
            continue;
        }
        let leaked: Vec<bool> = plain.iter().zip(&mask).map(|(&p, &m)| p && !m).collect();
        if !peel_skin(px, &mut mask, &leaked, w) {
            continue;
        }
        // Peeling can split the region; keep only the part nearest the click.
        let Some(seed) = nearest_seed(&mask, w, h, origin, click, radius) else { continue };
        flood_keep(&mut mask, w, h, seed);
        if is_pupil_shaped(&mask, w, h, origin, click, context) {
            return Some(mask);
        }
    }
    None
}

/// How much redder (median) than the left-out skin a narrowed region must be to be a pupil. A pale
/// pink pupil (235,150,160 to 190,100,110) on flash-lit skin beats it by about 0.08; a redder patch
/// of that skin (225,150,140) by 0.044.
const PUPIL_OVER_SKIN: f32 = 0.05;

fn median_redness(px: &[[f32; 4]], mask: &[bool]) -> Option<f32> {
    let mut v: Vec<f32> = px.iter().zip(mask).filter(|(_, on)| **on).map(|(p, _)| redness(*p)).collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// Drops the skin the narrowed `region` still holds next to the skin it left out (`leaked`), such
/// as a redder patch of lid against the pupil (#25049): from the region's pixels that touch the
/// left-out skin, it removes those whose redness is nearer the skin's than the pupil's, and goes
/// on inward through such pixels. The reference leaves such skin about as it was.
///
/// False when the region is no pupil: its median redness does not beat the skin's by
/// [`PUPIL_OVER_SKIN`], as for that patch of lid alone on a second click.
fn peel_skin(px: &[[f32; 4]], region: &mut [bool], leaked: &[bool], w: usize) -> bool {
    let (Some(skin), Some(core)) = (median_redness(px, leaked), median_redness(px, region)) else { return false };
    let n = region.len();
    if w == 0 || core - skin < PUPIL_OVER_SKIN {
        return false;
    }
    let near_skin = |i: usize| px.get(i).is_some_and(|p| (redness(*p) - skin).abs() < (redness(*p) - core).abs());
    let neighbours = |i: usize| {
        let (x, y) = (i % w, i / w);
        [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), i.checked_add(w).filter(|&d| d < n)]
    };
    let on = |m: &[bool], i: usize| m.get(i).copied().unwrap_or(false);
    let mut stack: Vec<usize> = (0..n).filter(|&i| on(region, i) && near_skin(i) && neighbours(i).into_iter().flatten().any(|j| on(leaked, j))).collect();
    while let Some(i) = stack.pop() {
        let Some(slot) = region.get_mut(i) else { continue };
        if !*slot {
            continue;
        }
        *slot = false;
        stack.extend(neighbours(i).into_iter().flatten().filter(|&j| on(region, j) && near_skin(j)));
    }
    true
}

/// Darkening at the core for a Darken Amount fraction `t` in 0..=1 (before the redness weight).
fn depth(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    0.13 + 0.81 * (1.0 - u * u)
}

/// What the click found: the flood-filled pupil and its shape.
struct Pupil {
    /// Centroid in window pixel coordinates (pixel centres at `+0.5`).
    centre: (f32, f32),
    /// Radius of a disc with the pupil's area.
    radius: f32,
    /// Mean redness `(R − max(G, B)) / R` over the pupil, 0..=1.
    redness: f32,
}

fn measure(px: &[[f32; 4]], mask: &[bool], w: usize) -> Option<Pupil> {
    let (mut n, mut sx, mut sy, mut red) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (i, on) in mask.iter().enumerate() {
        if !*on || w == 0 {
            continue;
        }
        let Some(p) = px.get(i) else { continue };
        n += 1.0;
        sx += (i % w) as f64 + 0.5;
        sy += (i / w) as f64 + 0.5;
        red += f64::from(redness(*p));
    }
    if n < 1.0 {
        return None;
    }
    let centre = ((sx / n) as f32, (sy / n) as f32);
    let radius = ((n / std::f64::consts::PI).sqrt() as f32).max(0.5);
    let redness = (red / n) as f32;
    [centre.0, centre.1, radius, redness].iter().all(|v| v.is_finite()).then_some(Pupil { centre, radius, redness })
}

/// Half-width of the click square (#12568). Leave space for both halo pixels and the centre.
pub fn search_radius(width: u32, height: u32) -> f32 {
    let limit = (MAX_WINDOW - 1) / 2 - halo_radius() as u32;
    (width.min(height) / 8).min(limit) as f32
}

// A warm, weak red can be nearer than the pupil. A dim pupil can have a small absolute
// gap too, but red at least twice as strong as green still belongs in the pupil mask.
fn skin_tone(p: [f32; 4]) -> bool {
    p[1] > p[2] && p[0] - p[1] <= 0.25 && p[1] > 0.5 * p[0]
}

/// On plain skin the reference gently removes chroma around the click, regardless of the sliders.
/// Leave tiny windows alone: there is too little room to fade to the edge without a visible step.
fn soften_skin(px: &mut [[f32; 4]], w: usize, origin: (i32, i32), click: (i32, i32), radius: f32) -> u32 {
    if radius < 12.0 {
        return 0;
    }
    let mut changed = 0u32;
    for (i, p) in px.iter_mut().enumerate() {
        let dx = origin.0.saturating_add((i % w) as i32).saturating_sub(click.0);
        let dy = origin.1.saturating_add((i / w) as i32).saturating_sub(click.1);
        let t = (dx as f32).hypot(dy as f32) / radius;
        if t >= 1.0 {
            continue;
        }
        // The measured row still changes by about three levels near the edge, even at 8 bits.
        let weight = (-2.5 * t * t).exp();
        // Blend towards Rec. 601 luma to match the measured skin centre (#12568).
        let grey = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
        for c in p.iter_mut().take(3) {
            *c += ((grey - *c) * 0.78).clamp(-40.0 / 255.0, 40.0 / 255.0) * weight;
        }
        changed = changed.saturating_add(1);
    }
    changed
}

/// Correct a fixed-size window for callers without document dimensions.
pub fn apply(px: &mut [[f32; 4]], w: usize, h: usize, click: (i32, i32), origin: (i32, i32), pupil_size: f32, darken: f32) -> u32 {
    apply_in_window(px, (w, h), click, origin, SEARCH_RADIUS, pupil_size, darken)
}

/// Search a square around the click in document coordinates. Only the nearest pupil is corrected.
/// A buffer wider than the search area lets us measure a pupil spanning a small box without
/// writing outside it. Return the number of changed pixels.
pub fn apply_in_window(px: &mut [[f32; 4]], (w, h): (usize, usize), click: (i32, i32), origin: (i32, i32), radius: f32, pupil_size: f32, darken: f32) -> u32 {
    let n = w.saturating_mul(h);
    let Some(px) = px.get_mut(..n) else { return 0 };
    if w == 0 || h == 0 || !radius.is_finite() || radius < 0.0 {
        return 0;
    }
    let context = radius.max(SEARCH_RADIUS);
    let t_amt = if darken.is_finite() { (darken.clamp(0.0, 100.0) / 100.0).clamp(0.0, 1.0) } else { 0.5 };
    // Darken Amount 0 changes no pixel, as in the reference (#12573).
    if t_amt <= 0.0 {
        return 0;
    }
    // A click on a fully transparent pixel lands on nothing and corrects nothing, also when a red
    // pupil on the same layer is within reach (#12573).
    let at_click = usize::try_from(click.0.saturating_sub(origin.0))
        .ok()
        .zip(usize::try_from(click.1.saturating_sub(origin.1)).ok())
        .filter(|&(x, y)| x < w && y < h)
        .and_then(|(x, y)| idx(x, y, w))
        .and_then(|i| px.get(i));
    if at_click.is_some_and(|p| p[3].is_nan() || p[3] <= 0.0) {
        return 0;
    }
    let s_pupil = if pupil_size.is_finite() { pupil_size.clamp(1.0, 100.0) / 100.0 } else { 0.5 };
    let mut hard = vec![false; n];
    // A canvas-clipped patch does not establish that the full search box is skin.
    let fits = |pos: i32, start: i32, len: usize| {
        let offset = pos.saturating_sub(start) as f32;
        offset >= radius && offset + radius < len as f32
    };
    let mut plain_skin = fits(click.0, origin.0, w) && fits(click.1, origin.1, h);
    for y in 0..h {
        for x in 0..w {
            let Some(i) = idx(x, y, w) else { continue };
            let Some(p) = px.get(i).copied() else { continue };
            let dx = origin.0.saturating_add(x as i32).saturating_sub(click.0);
            let dy = origin.1.saturating_add(y as i32).saturating_sub(click.1);
            let red = is_red_eye(p);
            let skin = red && skin_tone(p);
            if within_search(dx, dy, radius) && !skin {
                plain_skin = false;
            }
            if within_search(dx, dy, context)
                && red
                && !skin
                && let Some(slot) = hard.get_mut(i)
            {
                *slot = true;
            }
        }
    }
    if plain_skin {
        return soften_skin(px, w, origin, click, radius);
    }
    let Some(hard) = find_pupil(px, &hard, (w, h), origin, click, (radius, context)) else {
        return 0;
    };
    let Some(pupil) = measure(px, &hard, w) else {
        return 0;
    };
    // Pupil Size widens the dark core and deepens it a little; Darken Amount sets the depth.
    let core = (pupil.radius * (0.3 + 0.95 * s_pupil)).max(0.5);
    let amp = depth(t_amt) * (0.75 + 0.5 * s_pupil) * (pupil.redness / 0.8).clamp(0.0, 1.0);
    let mut changed = 0u32;
    for y in 0..h {
        for x in 0..w {
            let Some(i) = idx(x, y, w) else { continue };
            let dx = origin.0.saturating_add(x as i32).saturating_sub(click.0);
            let dy = origin.1.saturating_add(y as i32).saturating_sub(click.1);
            if !within_search(dx, dy, radius) {
                continue;
            }
            if !hard.get(i).copied().unwrap_or(false) {
                continue;
            }
            let Some(p) = px.get_mut(i) else { continue };
            let (r0, g0, b0, a0) = (p[0], p[1], p[2], p[3]);
            let d = (x as f32 + 0.5 - pupil.centre.0).hypot(y as f32 + 0.5 - pupil.centre.1) / core;
            let profile = (-(d * d * d)).exp();
            let dark = (amp * profile).clamp(0.0, 0.97);
            let level = (0.2126 * r0 + 0.7874 * 0.5 * (g0 + b0)) * (1.0 - dark);
            if !level.is_finite() {
                continue;
            }
            let (r2, g2, b2) = (level, level, level);
            if (r2 - r0).abs() < 1.0e-6 && (g2 - g0).abs() < 1.0e-6 && (b2 - b0).abs() < 1.0e-6 {
                continue;
            }
            *p = [r2, g2, b2, a0];
            changed = changed.saturating_add(1);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 4]) -> Vec<[f32; 4]> {
        let mut px = vec![[0.0; 4]; w * h];
        for y in 0..h {
            for x in 0..w {
                if let Some(slot) = px.get_mut(y * w + x) {
                    *slot = f(x, y);
                }
            }
        }
        px
    }

    fn disc(x: usize, y: usize, cx: f32, cy: f32, r: f32) -> bool {
        (x as f32 - cx).hypot(y as f32 - cy) <= r
    }

    fn portrait_pixel(x: usize, y: usize) -> [f32; 4] {
        // Brown that fails R > G+0.15 so the iris is never in the red-eye mask.
        let iris = [0.38, 0.28, 0.16, 1.0];
        let red = [0.95, 0.10, 0.10, 1.0];
        let white = [1.0, 1.0, 1.0, 1.0];
        if disc(x, y, 16.0, 16.0, 1.2) {
            white
        } else if disc(x, y, 16.0, 16.0, 10.0) {
            red
        } else {
            iris
        }
    }

    #[test]
    fn halo_and_search_radius() {
        assert_eq!(halo_radius(), 1);
        assert_eq!(SEARCH_RADIUS, 64.0);
        assert!(unclamped_window_side(50.0).is_some_and(|s| s < MAX_WINDOW));
        assert!(unclamped_window_side(10_000.0).is_none());
        assert!(unclamped_window_side(f32::NAN).is_none());
    }

    #[test]
    fn red_disc_is_neutralized_and_iris_is_left_alone() {
        let w = 32usize;
        let mut px = sample(w, w, portrait_pixel);
        let iris_before = px[2 * w + 2];
        let n = apply(&mut px, w, w, (16, 16), (0, 0), 50.0, 100.0);
        assert!(n > 0, "corrected {n} pixels");
        // 5 px from the centre: in the red ring, outside the catchlight.
        let after = px[11 * w + 16];
        assert!((after[0] - after[1]).abs() < 1e-5 && (after[0] - after[2]).abs() < 1e-5, "neutral grey: {after:?}");
        assert!(after[0] < 0.2126 * 0.95 + 0.7874 * 0.10, "darker than the pupil's own grey: {after:?}");
        assert!(luma(after) < luma([0.95, 0.10, 0.10, 1.0]) - 0.05, "pupil darkened");
        let iris_after = px[2 * w + 2];
        for c in 0..4 {
            assert!((iris_after[c] - iris_before[c]).abs() < 1e-5, "iris {iris_after:?} vs {iris_before:?}");
        }
        let catch = px[16 * w + 16];
        assert!(catch[0] >= 0.9 && catch[1] >= 0.9 && catch[2] >= 0.9, "catchlight {catch:?}");
    }

    #[test]
    fn gray_pixels_are_not_treated_as_red_eye() {
        let w = 16usize;
        let mut px = sample(w, w, |_, _| [0.4, 0.4, 0.4, 1.0]);
        let n = apply(&mut px, w, w, (8, 8), (0, 0), 50.0, 50.0);
        assert_eq!(n, 0);
        assert_eq!(px[8 * w + 8], [0.4, 0.4, 0.4, 1.0]);
    }

    /// Apply on the engine's read rect (search + `halo`) cut out of `src`, pasted back.
    fn apply_windowed(src: &[[f32; 4]], w: usize, h: usize, click: (i32, i32), halo: i32) -> Vec<[f32; 4]> {
        let ext = SEARCH_RADIUS.ceil() as i32 + halo;
        let x0 = (click.0 - ext).max(0) as usize;
        let y0 = (click.1 - ext).max(0) as usize;
        let x1 = ((click.0 + ext + 1) as usize).min(w);
        let y1 = ((click.1 + ext + 1) as usize).min(h);
        let (bw, bh) = (x1 - x0, y1 - y0);
        let mut buf: Vec<[f32; 4]> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| src[y * w + x])).collect();
        apply(&mut buf, bw, bh, click, (x0 as i32, y0 as i32), 50.0, 50.0);
        let mut out = src.to_vec();
        for y in 0..bh {
            for x in 0..bw {
                out[(y0 + y) * w + x0 + x] = buf[y * bw + x];
            }
        }
        out
    }

    fn max_err(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
        a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
    }

    #[test]
    fn the_read_rect_with_its_halo_matches_the_whole_image() {
        let w = 256usize;
        let eye = |r: f32| sample(w, w, move |x, y| if disc(x, y, 128.0, 128.0, r) { [0.95, 0.10, 0.10, 1.0] } else { [0.38, 0.28, 0.16, 1.0] });
        // A red pupil nearly as wide as the search circle: the mask reaches close to the window edge.
        let src = eye(60.0);
        let mut reference = src.clone();
        assert!(apply(&mut reference, w, w, (128, 128), (0, 0), 50.0, 50.0) > 0);
        let windowed = apply_windowed(&src, w, w, (128, 128), halo_radius());
        let err = max_err(&reference, &windowed);
        assert!(err < 1e-4, "windowed vs whole image max err {err}");
        // A red region wider than the search circle is not a pupil, in the window or the whole image.
        let src = eye(90.0);
        let mut reference = src.clone();
        assert_eq!(apply(&mut reference, w, w, (128, 128), (0, 0), 50.0, 50.0), 0);
        assert_eq!(max_err(&src, &apply_windowed(&src, w, w, (128, 128), halo_radius())), 0.0);
    }

    #[test]
    fn a_click_on_a_transparent_pixel_changes_nothing() {
        let w = 32usize;
        let red = |x, y| if disc(x, y, 16.0, 16.0, 6.0) { [0.95, 0.10, 0.10, 1.0] } else { [0.0; 4] };
        let mut px = sample(w, w, red);
        assert_eq!(apply(&mut px, w, w, (2, 2), (0, 0), 50.0, 50.0), 0);
        assert_eq!(px, sample(w, w, red));
        assert!(apply(&mut px, w, w, (16, 16), (0, 0), 50.0, 50.0) > 0, "a click on the pupil still corrects it");
    }

    #[test]
    fn transparent_red_around_a_pupil_does_not_join_it() {
        // Erased pixels still hold red RGB under zero alpha and run out to the edge of a window
        // clipped to a small canvas. Only visible pixels are candidates, so the opaque pupil is still
        // corrected and the erased pixels keep their values (#16148 review).
        let w = 40usize;
        let erased = [0.95, 0.10, 0.10, 0.0];
        let f = |x, y| if disc(x, y, 20.0, 20.0, 6.0) { [0.95, 0.10, 0.10, 1.0] } else { erased };
        let mut px = sample(w, w, f);
        let n = apply(&mut px, w, w, (20, 20), (0, 0), 50.0, 50.0);
        assert!(n > 0, "the opaque pupil is corrected, changed {n}");
        let p = px[20 * w + 20];
        assert!((p[0] - p[1]).abs() < 1e-5 && p[3] == 1.0, "pupil {p:?}");
        assert_eq!(px[0], erased);
        assert_eq!(px[20 * w + 30], erased);
    }

    #[test]
    fn empty_or_mismatched_buffer_changes_nothing() {
        let mut px: Vec<[f32; 4]> = Vec::new();
        assert_eq!(apply(&mut px, 0, 0, (0, 0), (0, 0), 50.0, 50.0), 0);
        let mut tiny = vec![[0.95, 0.1, 0.1, 1.0]; 4];
        assert_eq!(apply(&mut tiny, 8, 8, (1, 1), (0, 0), 50.0, 50.0), 0);
    }

    #[test]
    fn region_seeds_find_each_red_region_once() {
        // Two red 3x3 blocks, separated by white, on a white field.
        let red: [f32; 4] = [0.95, 0.1, 0.1, 1.0];
        let off: [f32; 4] = [0.9, 0.9, 0.9, 1.0];
        let mut px = vec![off; 20 * 10];
        for (x, y) in [(1usize, 1usize), (2, 1), (1, 2), (11, 6), (12, 6), (11, 7)] {
            px[y * 20 + x] = red;
        }
        let seeds = region_seeds(&px, 20, 10, 8, |_, _| true);
        assert_eq!(seeds, vec![(1, 1), (11, 6)], "one seed per region, scan order");
        // A single region yields one seed; the cap cuts at `max`; a clear window yields none.
        assert_eq!(region_seeds(&px, 20, 10, 1, |_, _| true).len(), 1);
        assert_eq!(region_seeds(&vec![off; 20 * 10], 20, 10, 8, |_, _| true).len(), 0);
    }
}

#[cfg(test)]
#[path = "redeye_neutral_result_tests.rs"]
mod neutral_result_tests;

#[cfg(test)]
#[path = "redeye_search_area_tests.rs"]
mod search_area_tests;

#[cfg(test)]
#[path = "redeye_flash_skin_tests.rs"]
mod flash_skin_tests;
