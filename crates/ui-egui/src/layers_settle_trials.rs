//! The Layers panel's fixed parts settle (#17131): a pointer moving over the layer rows runs the panel's body, since
//! the rows show the hover, but replays its filter bar, its blend, Opacity, Fill and lock rows and its footer, each a
//! memoized view in craft-layers. Before, they ran on every frame the pointer spent over the panel, about 1.3-1.7 ms
//! of UI time whatever the layer count. What a part shows still runs it: a click on a Kind filter button edits the
//! filter the app stores and lists only the layers of that kind.

use craft::layers::ui::filter::FilterKind;
use craft::ui::runtime::measure::{MemoRun, last_frame_memo_runs};
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness, name_point, row_drawn};

/// The panel's memoized parts other than its rows, by the type name of their props.
const FIXED_PARTS: [&str; 3] = ["layers::ui::panel::FilterProps<", "layers::ui::panel::BlendProps<", "layers::ui::panel::footer::FooterProps<"];

/// A 200 x 100 document with "A", "B" and "C" over the Background, "C" active.
fn three_layers() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    for name in ["A", "B", "C"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    s
}

/// How the memoized views whose type name holds `name` took part in the last frame: `(ran, replayed)`.
fn views(h: &H, name: &str) -> (usize, usize) {
    let runs = last_frame_memo_runs(&h.ctx);
    let count = |how: MemoRun| runs.iter().filter(|(ty, _, run)| ty.contains(name) && *run == how).count();
    (count(MemoRun::Ran), count(MemoRun::Replayed))
}

/// A pointer moving from row to row runs the Layers panel's body and replays the filter bar, the blend rows and the
/// footer in it: none of them shows the pointer.
#[test]
fn a_pointer_over_the_layer_rows_replays_the_filter_bar_the_blend_rows_and_the_footer() {
    let mut h = harness(three_layers());
    let rows = ["A", "B", "C"].map(|name| name_point(&h, name));
    h.event(Event::PointerMoved(rows[0]));
    h.run_steps(4);
    let _ = crate::panels::region_versions::take_panel_runs();
    let mut panel_ran = 0;
    for step in 1..=6 {
        // Over the next row, and a pixel further along it, so each frame both moves the hover and stays on a row.
        let at = rows[step % rows.len()] + vec2(step as f32, 0.0);
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
        if !crate::panels::region_versions::take_panel_runs().iter().any(|id| id == "layers") {
            continue;
        }
        panel_ran += 1;
        for part in FIXED_PARTS {
            let (ran, replayed) = views(&h, part);
            assert_eq!(ran, 0, "hover step {step}: the panel ran and {part} must replay, not run");
            assert!(replayed >= 1, "hover step {step}: the panel ran and shows {part} by its replay: {:?}", views(&h, part));
        }
    }
    assert!(panel_ran > 0, "a pointer moving over the rows runs the Layers panel's body");
}

/// The filter bar replays until a click reaches it: a click on Filter for type layers stores the Kind filter in the
/// app and hides the pixel layers, and a second click shows them again.
#[test]
fn a_click_on_a_kind_filter_button_filters_the_rows() {
    let mut h = harness(three_layers());
    assert!(row_drawn(&h, "A"), "the panel lists the pixel layer A");
    let button = h.get_by_role_and_label(Role::Button, "Filter for type layers").rect().center();

    click(&mut h, button, Modifiers::NONE);
    assert!(h.state().ui.layer_filter.kinds.contains(&FilterKind::Type), "the click stores the Type kind: {:?}", h.state().ui.layer_filter);
    assert!(!row_drawn(&h, "A"), "the Type filter hides the pixel layer A");

    let button = h.get_by_role_and_label(Role::Button, "Filter for type layers").rect().center();
    click(&mut h, button, Modifiers::NONE);
    assert!(!h.state().ui.layer_filter.kinds.contains(&FilterKind::Type), "a second click takes the Type kind off: {:?}", h.state().ui.layer_filter);
    assert!(row_drawn(&h, "A"), "the panel lists A again");
}
