//! The contextual task bar of View › Compare with Original (#28255), centred under the canvas like the image bar. Left
//! to right: the grip (the bar's), the "Compare" label, the dropdown with the three views, the ⋯ menu (More
//! Properties, then the bar's Hide bar, Reset bar position and Pin bar position) and Done, which ends the comparison.
//!
//! The dropdown shows and sets what the options bar's View dropdown does (`compare_split`), so the two always agree.
//! It is the only bar while the mode is on: the other forms' buttons edit, which waits for the comparison's end.

use craft::behavior::kurbo::Point;
use craft::ui::buttons::Button;
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Show as _};
use craft::ui::display::Text;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::compare_split;
use crate::state::TaskBarContext;

fn wanted(app: &PhotocraftApp, chrome_hiding: bool) -> bool {
    app.ui.panels.context_task_bar && compare_split::on(app) && !app.dialog_open() && !chrome_hiding
}

/// Whether the bar can show now. `ui.inspect` checks it, so a bar that just went no longer reports its last rect.
pub(crate) fn eligible(app: &PhotocraftApp) -> bool {
    wanted(app, crate::view_cmds::chrome_hiding(app))
}

/// Shows the bar under the compared document, inside `area` (the canvas body's rect).
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) {
    if !wanted(app, crate::view_cmds::chrome_hiding_in(app, ui)) {
        return;
    }
    let Some(view) = compare_split::view(app) else { return };
    let Some(st) = app.session.active() else { return };
    let doc = st.doc.id.0;
    let b = st.doc.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let corners = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    // The comparison is a context of its own: an unpinned bar goes back to automatic placement.
    app.ui.enter_task_bar_context(TaskBarContext::Compare { doc });
    let ctx = ui.ctx().clone();
    let mut place = app.ui.panels.task_bar;
    let (mut picked, mut done) = (view, false);
    let splits = compare_split::splits(app);
    let shown =
        TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).leading_more_action(tl!("More Properties")).show(ui, area, |ui, cx| {
            Text::new(tl!("Compare").to_owned()).show(ui);
            compare_split::view_select(ui, tl!("Compare"), &mut picked, splits);
            cx.more_menu(ui);
            done |= Button::new(tl!("Done")).show(ui).clicked();
        });
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
        return;
    }
    let r = shown.output.rect;
    app.ui.task_bar_shown = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
    compare_split::show_as(app, picked);
    // More Properties brings the panel forward and never toggles it off, so its command carries `show`.
    if shown.output.leading_action
        && let Err(e) = crate::menus::invoke(app, &ctx, "window.panel.properties", json!({"show": true}))
    {
        crate::notices::error(app, e);
    }
    if done {
        compare_split::end(app);
    }
}
