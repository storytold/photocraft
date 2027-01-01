//! Connected edge-path detection for turning image edges into vector paths.
//!
//! Computes a two-scale Di Zenzo multi-channel colour gradient over premultiplied RGBA pixels:
//! - A fixed localization scale (`SIGMA_LOC`) places edge points at sub-pixel accuracy (`99.5` for
//!   a crisp step between pixels `99` and `100`) so crisp shapes produce identical geometry across
//!   all [`TracingSetting`] values.
//! - A setting-dependent gate scale (`Detailed`, `Normal`, `Simplified`) suppresses progressively
//!   more fine texture and noise while keeping crisp step responses calibrated to the same
//!   contrast threshold curve.
//!
//! Non-maximum suppression uses asymmetric tie-breaking so crisp pixel steps produce a single
//! 1-pixel-wide ridge, hysteresis links weak pixels connected to strong seeds, and chain tracing
//! continues straight through T-junctions while terminating perpendicular stems cleanly.

use std::collections::{HashSet, VecDeque};

use serde::{Deserialize, Serialize};

/// Maximum pixels processed directly without downsampling (4 MP, e.g. 2048 x 2048).
pub const MAX_EDGE_PIXELS: usize = 4 * 1024 * 1024;
/// Maximum single dimension accepted directly without downsampling.
pub const MAX_EDGE_DIM: u32 = 8192;

/// Fixed localization Gaussian sigma so crisp edges localize identically across settings.
const SIGMA_LOC: f32 = 0.8;

/// Channel weights for the Di Zenzo colour structure tensor: RGB share unit weight (`1/3` each)
/// so a grey step of height `S` has exact magnitude `S`, while alpha has full weight `1.0` so
/// opaque-over-transparent edges are detected at full strength.
const CHANNEL_WEIGHTS: [f32; 4] = [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 1.0];

/// Hysteresis low-to-high threshold ratio.
const LOW_THRESHOLD_RATIO: f32 = 0.5;

/// Tie-breaking epsilon for non-maximum suppression on symmetric crisp steps.
const NMS_TIE_EPS: f32 = 1e-6;

/// Maximum chain length traced from a single query point.
const MAX_CHAIN_STEPS: usize = 65_536;

/// 8-connected neighbor offsets.
const DIRS_8: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// Contrast threshold control points `(detail_percent, step_levels_out_of_255)` calibrated
/// against crisp 60 px squares in the `Normal` setting.
const DETAIL_CURVE: [(f32, f32); 6] = [(1.0, 165.0), (10.0, 110.0), (25.0, 75.0), (50.0, 50.0), (75.0, 22.5), (100.0, 7.5)];

/// How much fine texture and noise edge detection ignores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TracingSetting {
    /// Preserves fine texture and weaker local contrast.
    Detailed,
    /// Balanced noise suppression (default).
    #[default]
    Normal,
    /// Ignores fine texture and noise more aggressively.
    Simplified,
}

impl TracingSetting {
    /// Parses a tracing setting name (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "detailed" => Some(Self::Detailed),
            "normal" => Some(Self::Normal),
            "simplified" => Some(Self::Simplified),
            _ => None,
        }
    }

    /// Canonical lowercase name for JSON responses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Detailed => "detailed",
            Self::Normal => "normal",
            Self::Simplified => "simplified",
        }
    }

    fn gate_sigma(self) -> f32 {
        match self {
            Self::Detailed => 0.20,
            Self::Normal => 0.42,
            Self::Simplified => 1.2,
        }
    }

    fn min_chain_points(self) -> usize {
        match self {
            Self::Detailed => 2,
            Self::Normal => 4,
            Self::Simplified => 8,
        }
    }
}

/// Parameters controlling edge-path detection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgePathParams {
    /// Contrast sensitivity from `1.0` to `100.0` (default `50.0`).
    /// Higher values detect weaker contrast steps.
    pub detail: f32,
    /// Noise and texture suppression setting (default [`TracingSetting::Normal`]).
    pub tracing: TracingSetting,
    /// Maximum distance in pixels from the query point to snap to an edge (default `8.0`).
    pub tolerance: f64,
}

impl Default for EdgePathParams {
    fn default() -> Self {
        Self { detail: 50.0, tracing: TracingSetting::Normal, tolerance: 8.0 }
    }
}

/// A traced connected edge polyline in pixel coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeTrace {
    /// Ordered sub-pixel coordinates `[x, y]` along the edge.
    pub points: Vec<[f64; 2]>,
    /// Whether the traced edge forms a closed loop.
    pub closed: bool,
}

/// Precomputed edge map for an image at a given `detail` and [`TracingSetting`].
#[derive(Clone, Debug)]
pub struct EdgeMap {
    width: usize,
    height: usize,
    tracing: TracingSetting,
    low_thresh: f32,
    edge: Vec<bool>,
    mag_gate: Vec<f32>,
    sub_pos: Vec<[f64; 2]>,
    tangent: Vec<[f32; 2]>,
}

impl EdgeMap {
    /// Builds an empty edge map (used for empty, transparent, or uniform images).
    fn empty(width: usize, height: usize, tracing: TracingSetting) -> Self {
        Self { width, height, tracing, low_thresh: 0.0, edge: Vec::new(), mag_gate: Vec::new(), sub_pos: Vec::new(), tangent: Vec::new() }
    }

    /// Builds an edge map from straight-alpha RGBA float pixels (`width * height`).
    ///
    /// Returns an empty map if the dimensions are too small, exceed [`MAX_EDGE_PIXELS`] /
    /// [`MAX_EDGE_DIM`], do not match `rgba.len()`, or if the image is uniform or transparent.
    pub fn build(rgba: &[[f32; 4]], width: u32, height: u32, detail: f32, tracing: TracingSetting) -> Self {
        let (w, h) = (width as usize, height as usize);
        let Some(len) = w.checked_mul(h) else {
            return Self::empty(0, 0, tracing);
        };
        if w < 3 || h < 3 || width > MAX_EDGE_DIM || height > MAX_EDGE_DIM || len > MAX_EDGE_PIXELS || rgba.len() != len {
            return Self::empty(0, 0, tracing);
        }

        // Convert to sanitized premultiplied RGBA and detect uniform / fully transparent images early.
        let mut premul = Vec::with_capacity(len);
        let mut first_px = None;
        let mut has_variation = false;
        let mut any_opaque = false;
        for &[r, g, b, a] in rgba {
            let a = if a.is_finite() { a.clamp(0.0, 1.0) } else { 0.0 };
            let r = if r.is_finite() { r * a } else { 0.0 };
            let g = if g.is_finite() { g * a } else { 0.0 };
            let b = if b.is_finite() { b * a } else { 0.0 };
            let px = [r, g, b, a];
            if a > 0.0 {
                any_opaque = true;
            }
            match first_px {
                None => first_px = Some(px),
                Some(f)
                    if !has_variation
                        && ((px[0] - f[0]).abs() > 1e-6 || (px[1] - f[1]).abs() > 1e-6 || (px[2] - f[2]).abs() > 1e-6 || (px[3] - f[3]).abs() > 1e-6) =>
                {
                    has_variation = true;
                }
                _ => {}
            }
            premul.push(px);
        }
        if !any_opaque || !has_variation {
            return Self::empty(w, h, tracing);
        }

        let high_thresh = detail_threshold(detail);
        let low_thresh = high_thresh * LOW_THRESHOLD_RATIO;

        // 1. Localization gradient (fixed sigma for identical crisp-edge geometry across settings).
        let (mag_loc, normal_loc) = compute_gradient(&premul, w, h, SIGMA_LOC);

        // 2. Gate gradient (setting-dependent sigma for progressive noise suppression).
        let gate_sigma = tracing.gate_sigma();
        let mag_gate = if (gate_sigma - SIGMA_LOC).abs() < 1e-4 { mag_loc.clone() } else { compute_gradient(&premul, w, h, gate_sigma).0 };

        // 3. Non-maximum suppression with asymmetric tie-breaking and sub-pixel localization.
        let mut class = vec![0u8; len];
        let mut sub_pos = vec![[0.0f64; 2]; len];
        let mut tangent = vec![[0.0f32; 2]; len];
        let mut queue = VecDeque::new();

        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let idx = y * w + x;
                let mg = mag_gate[idx];
                let m = mag_loc[idx];
                if mg < low_thresh || m < low_thresh * 0.5 {
                    continue;
                }
                let [nx, ny] = normal_loc[idx];
                let m_pos = sample_bilinear(&mag_loc, w, h, x as f32 + nx, y as f32 + ny);
                let m_neg = sample_bilinear(&mag_loc, w, h, x as f32 - nx, y as f32 - ny);
                if m + NMS_TIE_EPS < m_neg || m <= m_pos + NMS_TIE_EPS {
                    continue;
                }

                // Parabolic interpolation along the normal for sub-pixel edge centre.
                let denom = m_neg - 2.0 * m + m_pos;
                let delta = if denom.abs() > 1e-6 { (0.5 * (m_neg - m_pos) / denom).clamp(-0.5, 0.5) } else { 0.0 };
                sub_pos[idx] = [x as f64 + f64::from(delta * nx), y as f64 + f64::from(delta * ny)];
                tangent[idx] = [-ny, nx];

                if mg >= high_thresh {
                    class[idx] = 2;
                    queue.push_back(idx);
                } else {
                    class[idx] = 1;
                }
            }
        }

        // 4. Hysteresis: keep strong pixels and 8-connected weak pixels.
        let mut edge = vec![false; len];
        while let Some(idx) = queue.pop_front() {
            if edge[idx] {
                continue;
            }
            edge[idx] = true;
            let x = (idx % w) as i32;
            let y = (idx / w) as i32;
            for (dx, dy) in DIRS_8 {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 1 && ny >= 1 && (nx as usize) < w - 1 && (ny as usize) < h - 1 {
                    let nidx = ny as usize * w + nx as usize;
                    if !edge[nidx] && class[nidx] > 0 {
                        queue.push_back(nidx);
                    }
                }
            }
        }

        Self { width: w, height: h, tracing, low_thresh, edge, mag_gate, sub_pos, tangent }
    }

    /// Number of surviving edge pixels in this map.
    pub fn edge_pixel_count(&self) -> usize {
        self.edge.iter().filter(|&&e| e).count()
    }

    /// Sub-pixel positions (in pixel-index coordinates) of all surviving edge pixels in this map.
    pub fn edge_points(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.edge.iter().enumerate().filter_map(|(idx, &is_edge)| is_edge.then_some(self.sub_pos[idx]))
    }

    /// Counts distinct connected edge components that meet the setting's minimum length.
    pub fn count_edges(&self) -> usize {
        if self.edge.is_empty() {
            return 0;
        }
        let min_len = self.tracing.min_chain_points();
        let mut seen = vec![false; self.edge.len()];
        let mut queue = VecDeque::new();
        let mut count = 0usize;
        for start in 0..self.edge.len() {
            if !self.edge[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            queue.push_back(start);
            let mut size = 0usize;
            while let Some(idx) = queue.pop_front() {
                size += 1;
                let x = (idx % self.width) as i32;
                let y = (idx / self.width) as i32;
                for (dx, dy) in DIRS_8 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx >= 1 && ny >= 1 && (nx as usize) < self.width - 1 && (ny as usize) < self.height - 1 {
                        let nidx = ny as usize * self.width + nx as usize;
                        if self.edge[nidx] && !seen[nidx] {
                            seen[nidx] = true;
                            queue.push_back(nidx);
                        }
                    }
                }
            }
            if size >= min_len {
                count += 1;
            }
        }
        count
    }

    /// Traces the connected edge nearest to `point` within `tolerance` pixels.
    pub fn trace_at(&self, point: [f64; 2], tolerance: f64) -> Option<EdgeTrace> {
        self.trace_at_matching(point, tolerance, |_| true)
    }

    /// Traces the nearest connected edge within `tolerance` pixels of `point` that satisfies
    /// `accept`. Candidate seeds are tried in ascending distance order, and each connected piece
    /// is walked at most once so short noise fragments do not shadow a nearby real edge.
    pub fn trace_at_matching<F>(&self, point: [f64; 2], tolerance: f64, mut accept: F) -> Option<EdgeTrace>
    where
        F: FnMut(&EdgeTrace) -> bool,
    {
        if self.edge.is_empty() || !point[0].is_finite() || !point[1].is_finite() || !tolerance.is_finite() || tolerance <= 0.0 {
            return None;
        }
        // Adjacent 8-connected edge samples are at most sqrt(2) px apart, so a query lying directly
        // on a segment between two samples can be up to sqrt(2)/2 (~0.71) px from both endpoints.
        // Gather seeds within `tolerance + 0.75` and enforce the exact `tolerance` against the
        // traced polyline segments below.
        let candidates = self.find_candidate_seeds(point, tolerance + 0.75);
        let max_d2 = tolerance * tolerance;
        let min_pts = self.tracing.min_chain_points();
        let mut tried = HashSet::new();

        for seed in candidates {
            if tried.contains(&seed) {
                continue;
            }
            let t0 = self.tangent[seed];
            let dir_fwd = [f64::from(t0[0]), f64::from(t0[1])];
            let dir_bwd = [-dir_fwd[0], -dir_fwd[1]];

            let mut visited = HashSet::new();
            visited.insert(seed);

            let (fwd, closed_loop) = self.walk(seed, dir_fwd, &mut visited);
            let trace = if closed_loop {
                let points: Vec<[f64; 2]> = fwd.iter().map(|&idx| self.sub_pos[idx]).collect();
                (points.len() >= 3.max(min_pts)).then_some(EdgeTrace { points, closed: true })
            } else {
                let (bwd, _) = self.walk(seed, dir_bwd, &mut visited);
                let mut chain = Vec::with_capacity(bwd.len() + fwd.len());
                for &idx in bwd.iter().skip(1).rev() {
                    chain.push(idx);
                }
                chain.extend(fwd);

                if chain.len() < min_pts {
                    None
                } else {
                    let points: Vec<[f64; 2]> = chain.iter().map(|&idx| self.sub_pos[idx]).collect();
                    let closed = points.len() >= 8 && points.first().zip(points.last()).is_some_and(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) <= 2.0);
                    Some(EdgeTrace { points, closed })
                }
            };

            if let Some(t) = trace
                && point_to_trace_dist_sq(point, &t) <= max_d2
                && accept(&t)
            {
                return Some(t);
            }
            tried.extend(visited);
        }
        None
    }

    fn find_candidate_seeds(&self, point: [f64; 2], tolerance: f64) -> Vec<usize> {
        let max_d2 = tolerance * tolerance;
        let x0 = ((point[0] - tolerance).floor() as i64).clamp(1, (self.width - 2) as i64) as usize;
        let x1 = ((point[0] + tolerance).ceil() as i64).clamp(1, (self.width - 2) as i64) as usize;
        let y0 = ((point[1] - tolerance).floor() as i64).clamp(1, (self.height - 2) as i64) as usize;
        let y1 = ((point[1] + tolerance).ceil() as i64).clamp(1, (self.height - 2) as i64) as usize;

        let mut candidates: Vec<(usize, f64)> = Vec::new();
        for y in y0..=y1 {
            let row = y * self.width;
            for x in x0..=x1 {
                let idx = row + x;
                if !self.edge[idx] {
                    continue;
                }
                let p = self.sub_pos[idx];
                let dx = p[0] - point[0];
                let dy = p[1] - point[1];
                let d2 = dx * dx + dy * dy;
                if d2 <= max_d2 {
                    candidates.push((idx, d2));
                }
            }
        }
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        candidates.into_iter().map(|(idx, _)| idx).collect()
    }

    fn walk(&self, seed: usize, initial_dir: [f64; 2], visited: &mut HashSet<usize>) -> (Vec<usize>, bool) {
        let mut chain = vec![seed];
        let mut cur = seed;
        let mut dir = normalize2(initial_dir);
        if dir[0] == 0.0 && dir[1] == 0.0 {
            return (chain, false);
        }

        let seed_x = (seed % self.width) as i32;
        let seed_y = (seed / self.width) as i32;

        for _ in 0..MAX_CHAIN_STEPS {
            let cx = (cur % self.width) as i32;
            let cy = (cur / self.width) as i32;

            // Check if we have looped back to the seed after walking at least 6 pixels.
            if chain.len() >= 6 && (cx - seed_x).abs().max((cy - seed_y).abs()) <= 1 {
                return (chain, true);
            }

            // Collect unvisited 8-connected edge neighbors.
            let mut best_fwd: Option<(usize, f64, [f64; 2])> = None;
            let mut best_turn: Option<(usize, f64, [f64; 2])> = None;

            for (dx, dy) in DIRS_8 {
                let (nx, ny) = (cx + dx, cy + dy);
                if nx < 1 || ny < 1 || (nx as usize) >= self.width - 1 || (ny as usize) >= self.height - 1 {
                    continue;
                }
                let nidx = ny as usize * self.width + nx as usize;
                if !self.edge[nidx] || visited.contains(&nidx) {
                    continue;
                }
                let step = normalize2([f64::from(dx), f64::from(dy)]);
                let align_dir = dot2(step, dir);
                let nt = [f64::from(self.tangent[nidx][0]), f64::from(self.tangent[nidx][1])];
                let align_tan = dot2(dir, nt).abs();

                if align_dir > 0.35 {
                    let score = 2.0 * align_dir + align_tan;
                    if best_fwd.is_none_or(|(_, bs, _)| score > bs) {
                        best_fwd = Some((nidx, score, step));
                    }
                } else if align_dir > -0.15 {
                    let step_tan = dot2(step, nt).abs();
                    let score = align_dir + 0.5 * step_tan;
                    if best_turn.is_none_or(|(_, bs, _)| score > bs) {
                        best_turn = Some((nidx, score, step));
                    }
                }
            }

            // 1. Prefer continuing straight ahead along the edge.
            if let Some((next, _, step)) = best_fwd {
                visited.insert(next);
                chain.push(next);
                cur = next;
                dir = self.update_dir(&chain, dir, step);
                continue;
            }

            // 2. If there is a 1-pixel NMS gap right at a T-junction, bridge straight across it.
            if let Some(bridge) = self.find_straight_bridge(cx, cy, dir, visited) {
                visited.insert(bridge);
                chain.push(bridge);
                cur = bridge;
                let bx = (bridge % self.width) as i32;
                let by = (bridge / self.width) as i32;
                let step = normalize2([f64::from(bx - cx), f64::from(by - cy)]);
                dir = self.update_dir(&chain, dir, step);
                continue;
            }

            // 3. No straight-ahead continuation: distinguish a T-junction stem from an L-corner.
            if self.is_t_junction(cx, cy, dir, visited) {
                break;
            }

            // 4. L-corner (such as a rectangle corner): take the single perpendicular turn.
            if let Some((next, _, step)) = best_turn {
                visited.insert(next);
                chain.push(next);
                cur = next;
                // On a sharp turn, snap direction to the new leg so the next step continues cleanly.
                dir = step;
                continue;
            }

            break;
        }

        (chain, false)
    }

    /// Checks for a 1-pixel NMS gap straight ahead (common right at a T-junction crossing).
    fn find_straight_bridge(&self, cx: i32, cy: i32, dir: [f64; 2], visited: &HashSet<usize>) -> Option<usize> {
        let mx = cx + dir[0].round() as i32;
        let my = cy + dir[1].round() as i32;
        if mx < 1 || my < 1 || (mx as usize) >= self.width - 1 || (my as usize) >= self.height - 1 {
            return None;
        }
        let mid_idx = my as usize * self.width + mx as usize;
        if self.mag_gate[mid_idx] < self.low_thresh * 0.5 {
            return None;
        }

        let mut best: Option<(usize, f64)> = None;
        for d in 2..=3 {
            let tx = cx + (dir[0] * f64::from(d)).round() as i32;
            let ty = cy + (dir[1] * f64::from(d)).round() as i32;
            for oy in -1..=1 {
                for ox in -1..=1 {
                    let (nx, ny) = (tx + ox, ty + oy);
                    if nx < 1 || ny < 1 || (nx as usize) >= self.width - 1 || (ny as usize) >= self.height - 1 {
                        continue;
                    }
                    let nidx = ny as usize * self.width + nx as usize;
                    if !self.edge[nidx] || visited.contains(&nidx) {
                        continue;
                    }
                    let step = normalize2([f64::from(nx - cx), f64::from(ny - cy)]);
                    let align_dir = dot2(step, dir);
                    let nt = [f64::from(self.tangent[nidx][0]), f64::from(self.tangent[nidx][1])];
                    let align_tan = dot2(dir, nt).abs();
                    if align_dir > 0.85 && align_tan > 0.7 {
                        let score = align_dir + align_tan - 0.1 * f64::from(d);
                        if best.is_none_or(|(_, bs)| score > bs) {
                            best = Some((nidx, score));
                        }
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Returns `true` when `(cx, cy)` moving along `dir` meets a perpendicular crossbar extending
    /// to both the left and right sides (a T-junction), rather than an L-corner turning one way.
    fn is_t_junction(&self, cx: i32, cy: i32, dir: [f64; 2], visited: &HashSet<usize>) -> bool {
        let perp = [-dir[1], dir[0]];
        let mut has_pos = false;
        let mut has_neg = false;

        for fwd in 0..=2 {
            let bx = cx + (dir[0] * f64::from(fwd)).round() as i32;
            let by = cy + (dir[1] * f64::from(fwd)).round() as i32;
            for side in 1..=3 {
                for sign in [-1.0f64, 1.0f64] {
                    let nx = bx + (perp[0] * sign * f64::from(side)).round() as i32;
                    let ny = by + (perp[1] * sign * f64::from(side)).round() as i32;
                    if nx < 1 || ny < 1 || (nx as usize) >= self.width - 1 || (ny as usize) >= self.height - 1 {
                        continue;
                    }
                    let nidx = ny as usize * self.width + nx as usize;
                    if !self.edge[nidx] || visited.contains(&nidx) {
                        continue;
                    }
                    let nt = [f64::from(self.tangent[nidx][0]), f64::from(self.tangent[nidx][1])];
                    if dot2(nt, perp).abs() > 0.65 {
                        if sign > 0.0 {
                            has_pos = true;
                        } else {
                            has_neg = true;
                        }
                    }
                }
            }
        }
        has_pos && has_neg
    }

    fn update_dir(&self, chain: &[usize], prev_dir: [f64; 2], step: [f64; 2]) -> [f64; 2] {
        let lookback = chain.len().min(5);
        let tail = chain[chain.len() - lookback];
        let head = chain[chain.len() - 1];
        let p0 = self.sub_pos[tail];
        let p1 = self.sub_pos[head];
        let chord = normalize2([p1[0] - p0[0], p1[1] - p0[1]]);
        let blended = if chord[0] == 0.0 && chord[1] == 0.0 {
            [prev_dir[0] * 0.5 + step[0] * 0.5, prev_dir[1] * 0.5 + step[1] * 0.5]
        } else {
            [chord[0] * 0.7 + step[0] * 0.3, chord[1] * 0.7 + step[1] * 0.3]
        };
        let n = normalize2(blended);
        if n[0] == 0.0 && n[1] == 0.0 { prev_dir } else { n }
    }
}

/// Detects and traces the connected edge nearest to `point` in `rgba` (`width * height` straight-alpha pixels).
pub fn detect_edge(rgba: &[[f32; 4]], width: u32, height: u32, point: [f64; 2], params: EdgePathParams) -> Option<EdgeTrace> {
    let map = EdgeMap::build(rgba, width, height, params.detail, params.tracing);
    map.trace_at(point, params.tolerance)
}

/// Maps `detail` (`1..=100` %) to a normalized gradient magnitude threshold in `0..1`.
pub fn detail_threshold(detail: f32) -> f32 {
    let d = if detail.is_finite() { detail.clamp(1.0, 100.0) } else { 50.0 };
    for w in DETAIL_CURVE.windows(2) {
        let (d0, s0) = w[0];
        let (d1, s1) = w[1];
        if d <= d1 {
            let t = ((d - d0) / (d1 - d0)).clamp(0.0, 1.0);
            return (s0 + t * (s1 - s0)) / 255.0;
        }
    }
    DETAIL_CURVE[DETAIL_CURVE.len() - 1].1 / 255.0
}

fn gaussian_kernel_1d(sigma: f32) -> Vec<f32> {
    let s = sigma.max(0.1);
    let radius = (s * 3.0).ceil().clamp(1.0, 12.0) as usize;
    let mut k = Vec::with_capacity(radius * 2 + 1);
    let inv2s2 = 0.5 / (s * s);
    let mut sum = 0.0f32;
    for i in 0..=radius * 2 {
        let x = i as f32 - radius as f32;
        let v = (-x * x * inv2s2).exp();
        k.push(v);
        sum += v;
    }
    if sum > 0.0 {
        for v in &mut k {
            *v /= sum;
        }
    }
    k
}

/// Computes the exact peak 1D central-difference response of a unit step convolved with `kernel`.
fn crisp_step_gain(kernel: &[f32]) -> f32 {
    let r = kernel.len() / 2;
    let n = r * 2 + 12;
    let mid = n / 2;
    let mut smoothed = vec![0.0f32; n];
    for (x, out) in smoothed.iter_mut().enumerate() {
        let mut acc = 0.0f32;
        for (ki, &kv) in kernel.iter().enumerate() {
            let sx = (x as isize + ki as isize - r as isize).clamp(0, (n - 1) as isize) as usize;
            if sx >= mid {
                acc += kv;
            }
        }
        *out = acc;
    }
    let mut peak = 0.0f32;
    for x in 1..n - 1 {
        peak = peak.max((smoothed[x + 1] - smoothed[x - 1]).abs());
    }
    peak.max(1e-4)
}

fn separable_blur_rgba(src: &[[f32; 4]], w: usize, h: usize, kernel: &[f32]) -> Vec<[f32; 4]> {
    let r = (kernel.len() / 2) as isize;
    let mut tmp = vec![[0.0f32; 4]; w * h];
    let max_x = (w - 1) as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sx = (x as isize + ki as isize - r).clamp(0, max_x) as usize;
                let p = src[row + sx];
                acc[0] += p[0] * kv;
                acc[1] += p[1] * kv;
                acc[2] += p[2] * kv;
                acc[3] += p[3] * kv;
            }
            tmp[row + x] = acc;
        }
    }

    let mut out = vec![[0.0f32; 4]; w * h];
    let max_y = (h - 1) as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sy = (y as isize + ki as isize - r).clamp(0, max_y) as usize;
                let p = tmp[sy * w + x];
                acc[0] += p[0] * kv;
                acc[1] += p[1] * kv;
                acc[2] += p[2] * kv;
                acc[3] += p[3] * kv;
            }
            out[row + x] = acc;
        }
    }
    out
}

/// Computes the Di Zenzo multi-channel gradient magnitude and canonical unit normal `[nx, ny]`
/// for every interior pixel, normalized so a crisp unit step has peak magnitude `1.0`.
fn compute_gradient(premul: &[[f32; 4]], w: usize, h: usize, sigma: f32) -> (Vec<f32>, Vec<[f32; 2]>) {
    let kernel = gaussian_kernel_1d(sigma);
    let gain = crisp_step_gain(&kernel);
    let inv_scale = 0.25 / gain;
    let smooth = separable_blur_rgba(premul, w, h, &kernel);

    let len = w * h;
    let mut mag = vec![0.0f32; len];
    let mut normal = vec![[0.0f32; 2]; len];

    for y in 1..h - 1 {
        let row_prev = (y - 1) * w;
        let row_curr = y * w;
        let row_next = (y + 1) * w;
        for x in 1..w - 1 {
            let p00 = smooth[row_prev + x - 1];
            let p10 = smooth[row_prev + x];
            let p20 = smooth[row_prev + x + 1];
            let p01 = smooth[row_curr + x - 1];
            let p21 = smooth[row_curr + x + 1];
            let p02 = smooth[row_next + x - 1];
            let p12 = smooth[row_next + x];
            let p22 = smooth[row_next + x + 1];

            let mut gxx = 0.0f32;
            let mut gyy = 0.0f32;
            let mut gxy = 0.0f32;
            for c in 0..4 {
                let gx = ((p20[c] + 2.0 * p21[c] + p22[c]) - (p00[c] + 2.0 * p01[c] + p02[c])) * inv_scale;
                let gy = ((p02[c] + 2.0 * p12[c] + p22[c]) - (p00[c] + 2.0 * p10[c] + p20[c])) * inv_scale;
                let wt = CHANNEL_WEIGHTS[c];
                gxx += wt * gx * gx;
                gyy += wt * gy * gy;
                gxy += wt * gx * gy;
            }

            let diff = gxx - gyy;
            let disc = (diff * diff + 4.0 * gxy * gxy).sqrt();
            let lambda_max = (0.5 * (gxx + gyy + disc)).max(0.0);
            let idx = row_curr + x;
            mag[idx] = lambda_max.sqrt();

            let theta = 0.5 * (2.0 * gxy).atan2(diff);
            let (mut nx, mut ny) = (theta.cos(), theta.sin());
            if nx < -1e-6 || (nx.abs() <= 1e-6 && ny < 0.0) {
                nx = -nx;
                ny = -ny;
            }
            normal[idx] = [nx, ny];
        }
    }

    (mag, normal)
}

fn sample_bilinear(buf: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let v00 = buf[y0 * w + x0];
    let v10 = buf[y0 * w + x1];
    let v01 = buf[y1 * w + x0];
    let v11 = buf[y1 * w + x1];
    let top = v00 + (v10 - v00) * fx;
    let bot = v01 + (v11 - v01) * fx;
    top + (bot - top) * fy
}

#[inline]
fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline]
fn normalize2(v: [f64; 2]) -> [f64; 2] {
    let l = v[0].hypot(v[1]);
    if l > 1e-9 && l.is_finite() { [v[0] / l, v[1] / l] } else { [0.0, 0.0] }
}

/// Minimum squared Euclidean distance from `point` to the segments of `trace`.
fn point_to_trace_dist_sq(point: [f64; 2], trace: &EdgeTrace) -> f64 {
    let pts = &trace.points;
    let mut best = f64::INFINITY;
    for &[x, y] in pts {
        let dx = point[0] - x;
        let dy = point[1] - y;
        best = best.min(dx * dx + dy * dy);
    }
    let seg_count = if trace.closed && pts.len() >= 2 { pts.len() } else { pts.len().saturating_sub(1) };
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let abx = b[0] - a[0];
        let aby = b[1] - a[1];
        let len2 = abx * abx + aby * aby;
        if len2 > 0.0 {
            let t = (((point[0] - a[0]) * abx + (point[1] - a[1]) * aby) / len2).clamp(0.0, 1.0);
            let cx = a[0] + t * abx;
            let cy = a[1] + t * aby;
            let dx = point[0] - cx;
            let dy = point[1] - cy;
            best = best.min(dx * dx + dy * dy);
        }
    }
    best
}
