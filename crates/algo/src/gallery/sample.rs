/// Fixed channels keep the bilinear accumulators in registers. Tap and multiply order
/// stay identical to add_sample_premul; alpha is still multiplied by the tap weight first.
pub(super) fn accumulate<const N: usize>(src: &crate::image::Image, x: f32, y: f32, clip: photocraft_geom::Rect, alpha: bool, acc: &mut [f32; 8]) {
    if !x.is_finite() || !y.is_finite() || clip.is_empty() {
        return;
    }
    let fx = (x - 0.5).clamp(clip.x0 as f32, (clip.x1 - 1) as f32);
    let fy = (y - 0.5).clamp(clip.y0 as f32, (clip.y1 - 1) as f32);
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (x1, y1) = ((x0 + 1).min(clip.x1 - 1), (y0 + 1).min(clip.y1 - 1));
    let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
    let w = src.rect.width() as usize;
    let idx = |xx: i32, yy: i32| ((yy - src.rect.y0) as usize * w + (xx - src.rect.x0) as usize) * N;
    for (i, k) in [(idx(x0, y0), (1.0 - ax) * (1.0 - ay)), (idx(x1, y0), ax * (1.0 - ay)), (idx(x0, y1), (1.0 - ax) * ay), (idx(x1, y1), ax * ay)] {
        if k <= 0.0 {
            continue;
        }
        let Some(px) = src.data.get(i..i + N).and_then(|s| s.first_chunk::<N>()) else {
            return;
        };
        let a = if alpha { px.get(N - 1).copied().unwrap_or(0.0) * k } else { k };
        if alpha {
            for (sum, value) in acc.iter_mut().zip(px).take(N - 1) {
                *sum += value * a;
            }
            if let Some(sum) = acc.get_mut(N - 1) {
                *sum += a;
            }
        } else {
            for (sum, value) in acc.iter_mut().zip(px).take(N) {
                *sum += value * a;
            }
        }
    }
}
