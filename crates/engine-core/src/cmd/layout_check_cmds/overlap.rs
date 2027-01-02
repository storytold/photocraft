//! Text drawn over other text, by the pixels of the letters: leading, word gaps and the blank
//! beside a short line are no overlap.

use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::json;

use super::{Report, Severity, Text, shown, xywh};

/// Coverage from which a pixel counts as part of a letter.
const INK: f32 = 0.25;
/// Letters that only touch share fewer pixels than this.
const MIN_PIXELS: usize = 12;
/// Rows compared at a time.
const ROWS: i32 = 256;
/// Overlaps reported and pixels compared before the rest is listed as unchecked.
const MAX_FINDINGS: usize = 200;
const MAX_PIXELS: u64 = 1 << 30;

/// Where both of two sets of letters are within `area`, and on how many pixels. `inked` gives them
/// for a band of rows.
fn shared(area: Rect, inked: impl Fn(Rect) -> [Vec<bool>; 2]) -> (Rect, usize) {
    let (mut found, mut pixels) = (Rect::EMPTY, 0);
    for top in (area.y0..area.y1).step_by(ROWS as usize) {
        let band = Rect::new(area.x0, top, area.x1, top.saturating_add(ROWS).min(area.y1));
        let [a, b] = inked(band);
        let width = band.width() as usize;
        for (y, (a, b)) in (band.y0..).zip(a.chunks_exact(width).zip(b.chunks_exact(width))) {
            for (x, _) in (band.x0..).zip(a.iter().zip(b)).filter(|(_, (a, b))| **a && **b) {
                pixels += 1;
                found = found.union(&Rect::new(x, y, x + 1, y + 1));
            }
        }
    }
    (found, pixels)
}

fn inked(text: &Text, band: Rect) -> Vec<bool> {
    let letters = text.text.cache.as_ref().map(|s| photocraft_compose::surface_to_buffer(s, band));
    letters.map_or_else(Vec::new, |letters| letters.px.iter().map(|p| p[3] >= INK).collect())
}

/// `texts` are topmost first; an overlap is reported on the upper layer when `layers` asked for it,
/// otherwise on the lower one.
pub(super) fn check(doc: &Document, texts: &[Text], out: &mut Report) {
    let parts: Vec<Rect> = texts.iter().map(|t| t.ink.intersect(&t.seen.frame.rect)).collect();
    let (mut found, mut compared) = (0, 0u64);
    for (i, upper) in texts.iter().enumerate().filter(|(_, t)| !t.decorative) {
        for (k, lower) in texts.iter().enumerate().skip(i + 1).filter(|(_, t)| !t.decorative) {
            let both = parts[i].intersect(&parts[k]);
            let (over, under) = (upper.seen, lower.seen);
            // The same words twice are a hand-made shadow or outline.
            let shadow = upper.text.text.trim() == lower.text.text.trim();
            if both.is_empty() || shadow || !(over.asked || under.asked) || over.frame.board != under.frame.board {
                continue;
            }
            let (on, other) = if over.asked { (over.layer, under.layer) } else { (under.layer, over.layer) };
            if found >= MAX_FINDINGS || compared >= MAX_PIXELS {
                out.skip("layout.text-overlap", on, "too many overlapping text layers; the rest was not compared");
                return;
            }
            compared += u64::from(both.width()) * u64::from(both.height());
            let (area, pixels) = shared(both, |band| [inked(upper, band), inked(lower, band)]);
            if pixels < MIN_PIXELS {
                continue;
            }
            // Only letters that show collide: not with a card between the two, or under a layer.
            let (area, pixels) = shared(area, |band| [shown::letters(doc, upper, None, band, INK), shown::letters(doc, lower, Some(over.layer.id), band, INK)]);
            if pixels < MIN_PIXELS {
                continue;
            }
            found += 1;
            out.find(
                Severity::High,
                "layout.text-overlap",
                on,
                format!("Overlaps the text {:?} by {}×{}px", other.name, area.width(), area.height()),
                json!({"other": other.id.0, "otherName": other.name, "overlap": xywh(area)}),
            );
        }
    }
}
