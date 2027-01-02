//! Distort-filter grid preview (#32297): a small square showing how the filter's mapping bends a uniform grid of
//! lines (`cells` cells across and down, so `cells = 2` draws a single cross through the middle and `cells = 16` draws
//! a 16×16 grid). Twirl uses it now, and the drawing code is intended for future Pinch (#31629) and Spherize (#32044) previews.

use std::sync::{Mutex, PoisonError};

use craft::ui::contract::{Props as _, Show as _};
use craft::ui::display::Picture;
use craft::ui::list::ThumbAspect;
use craft::ui::patterns::form_dialogs::{DialogFields, Param};
use craft::ui::primitives::{ContentPainterCx, StrokeWidth};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::runtime::measure;
use egui::{Pos2, Rect};

/// Segments along each grid line; even so `t = 0.0` falls on a vertex and dense enough to keep tight spirals smooth.
fn line_segments(cells: usize) -> usize {
    if cells <= 4 { 256 } else { 64 }
}

/// Builds a read-only, non-focusable grid with `cells` cells along each axis and accessible name `label`.
/// `preview` provides the description and point mapping over `[-1, 1]^2` from the same fields.
/// Changes to the description are announced through the live region.
pub(super) fn row<M: Fn(f32, f32) -> (f32, f32)>(
    key: &'static str,
    label: Label,
    cells: usize,
    preview: impl Fn(&Env, &DialogFields) -> (String, M) + Send + Sync + 'static,
) -> Param {
    // The form clones this row across frames and builds a new one for each dialog opening.
    let last_description = Mutex::new(None::<String>);
    Param::custom(key, Label::Empty, move |ui, fields, _| {
        let env = Env::of(ui);
        let side = env.tokens.tokens().size.thumb.card;
        let (description, map) = preview(&env, fields);
        let response = ui
            .vertical_centered(|ui| {
                let (_, rect) = ui.allocate_space(egui::Vec2::splat(side));
                Picture::painter(label.clone(), ThumbAspect::SQUARE, |cx, rect| paint(cx, rect, cells, &map))
                    .checker(false)
                    .description(description.clone())
                    .show_at(ui, rect)
            })
            .inner;
        if ui.is_visible() && !ui.is_sizing_pass() && !measure::active(ui.ctx()) {
            let changed = {
                let mut previous = last_description.lock().unwrap_or_else(PoisonError::into_inner);
                previous.as_deref() != Some(description.as_str()) && previous.replace(description.clone()).is_some()
            };
            if changed {
                let name = env.view().resolve(&label);
                let message = crate::i18n::fmt(tl!("{preview}. {description}"), &[("preview", name.as_str()), ("description", &description)]);
                announce(ui.ctx(), message, Politeness::Polite);
            }
        }
        response
    })
    .full_width()
    .not_remembered()
    .on_set(|_, _, _| Err("Distort grid preview is read-only".into()))
}

/// Paints the sunken plot well and the mapped interior lines (`k = 1..cells`) clipped inside it.
fn paint(cx: &ContentPainterCx<'_>, rect: Rect, cells: usize, map: impl Fn(f32, f32) -> (f32, f32)) {
    let inside = cx.plot_frame(rect);
    if cells < 2 || !inside.is_positive() {
        return;
    }
    let segments = line_segments(cells);
    let (center, half_w, half_h) = (inside.center(), inside.width() / 2.0, inside.height() / 2.0);
    let to_screen = |u: f32, v: f32| {
        let (mu, mv) = map(u, v);
        Pos2::new(center.x + mu * half_w, center.y + mv * half_h)
    };
    cx.clipped(inside, |cx| {
        cx.with_draw(|draw| {
            let ink = draw.role(|c| c.text.normal);
            for k in 1..cells {
                let fixed = 2.0 * k as f32 / cells as f32 - 1.0;
                let horizontal: Vec<Pos2> = (0..=segments).map(|i| to_screen(2.0 * i as f32 / segments as f32 - 1.0, fixed)).collect();
                let vertical: Vec<Pos2> = (0..=segments).map(|i| to_screen(fixed, 2.0 * i as f32 / segments as f32 - 1.0)).collect();
                draw.stroke_path(horizontal, StrokeWidth::Thin, ink);
                draw.stroke_path(vertical, StrokeWidth::Thin, ink);
            }
        });
    });
}
