//! Text drawn over other text, by the pixels of the letters: leading, word gaps and the blank
//! beside a short line are no overlap.

use std::cell::OnceCell;

use photocraft_geom::Rect;
use serde_json::json;

use super::{Report, Severity, Text, xywh};

/// Side of the squares letters are compared in, in px.
const CELL: i32 = 2;
/// Coverage from which a pixel counts as part of a letter.
const INK: f32 = 0.25;
/// Letters that only touch share fewer squares than this.
const MIN_CELLS: usize = 4;
/// Overlaps reported and pairs compared before the rest is listed as unchecked.
const MAX_FINDINGS: usize = 200;
const MAX_TESTS: usize = 20_000;

/// The squares of a text's visible part that hold ink.
struct Ink {
    /// In squares.
    area: Rect,
    cells: Vec<bool>,
}

impl Ink {
    fn of(text: &Text, shown: Rect) -> Self {
        let area = Rect::new(shown.x0.div_euclid(CELL), shown.y0.div_euclid(CELL), (shown.x1 - 1).div_euclid(CELL) + 1, (shown.y1 - 1).div_euclid(CELL) + 1);
        let width = area.width() as usize;
        let mut cells = vec![false; width * area.height() as usize];
        if let Some(surface) = &text.text.cache {
            for y in (shown.y0..shown.y1).step_by(256) {
                let band = photocraft_compose::surface_to_buffer(surface, Rect::new(shown.x0, y, shown.x1, y.saturating_add(256).min(shown.y1)));
                for (py, row) in (y..).zip(band.px.chunks_exact(shown.width() as usize)) {
                    let start = (py.div_euclid(CELL) - area.y0) as usize * width;
                    for (px, pixel) in (shown.x0..).zip(row) {
                        if pixel[3] >= INK {
                            cells[start + (px.div_euclid(CELL) - area.x0) as usize] = true;
                        }
                    }
                }
            }
        }
        Self { area, cells }
    }

    fn has(&self, x: i32, y: i32) -> bool {
        self.area.contains(x, y) && self.cells[(y - self.area.y0) as usize * self.area.width() as usize + (x - self.area.x0) as usize]
    }

    /// Where the letters of both are, in px, and how many squares that is.
    fn shared(&self, other: &Self) -> (Rect, usize) {
        let both = self.area.intersect(&other.area);
        let (mut found, mut cells) = (Rect::EMPTY, 0);
        for y in both.y0..both.y1 {
            for x in both.x0..both.x1 {
                if self.has(x, y) && other.has(x, y) {
                    cells += 1;
                    found = found.union(&Rect::new(x * CELL, y * CELL, (x + 1) * CELL, (y + 1) * CELL));
                }
            }
        }
        (found, cells)
    }
}

/// `texts` are topmost first; an overlap is reported on the upper layer.
pub(super) fn check(texts: &[Text], out: &mut Report) {
    let shown: Vec<Rect> = texts.iter().map(|t| t.ink.intersect(&t.seen.frame.rect)).collect();
    let inks: Vec<OnceCell<Ink>> = texts.iter().map(|_| OnceCell::new()).collect();
    let (mut found, mut tested) = (0, 0);
    for (i, upper) in texts.iter().enumerate().filter(|(_, t)| !t.decorative) {
        for (k, lower) in texts.iter().enumerate().skip(i + 1).filter(|(_, t)| !t.decorative) {
            let apart = shown[i].intersect(&shown[k]).is_empty();
            // The same words twice are a hand-made shadow or outline.
            if apart
                || !(upper.seen.asked || lower.seen.asked)
                || upper.seen.frame.board != lower.seen.frame.board
                || upper.text.text.trim() == lower.text.text.trim()
            {
                continue;
            }
            if found >= MAX_FINDINGS || tested >= MAX_TESTS {
                out.skip("layout.text-overlap", upper.seen.layer, "too many overlapping text layers; the rest was not compared");
                return;
            }
            tested += 1;
            let ink = |n: usize| inks[n].get_or_init(|| Ink::of(&texts[n], shown[n]));
            let (area, cells) = ink(i).shared(ink(k));
            if cells < MIN_CELLS {
                continue;
            }
            found += 1;
            let other = lower.seen.layer;
            out.find(
                Severity::High,
                "layout.text-overlap",
                upper.seen.layer,
                format!("Overlaps the text {:?} by {}×{}px", other.name, area.width(), area.height()),
                json!({"other": other.id.0, "otherName": other.name, "overlap": xywh(area)}),
            );
        }
    }
}
