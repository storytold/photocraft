//! External file drops onto the Layers panel: bounded recursion in `last_listed_row`, per-document
//! filter on/off switch (#10882/#18186), and floating in-root Layers panels (`Order::Middle`)
//! respecting modal dialogs and higher floating windows.

use craft::layers::ui::filter::LayerFilter;
use craft::layers::ui::tree::{LayerInfo, LayerKind, LayerProperties, LayerSelection, LayerTree, SubRowGroup, SubRows};
use craft::ui::contract::{Entry, PlainData};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerId, MAX_GROUP_DEPTH};
use serde_json::json;

use super::{PhotocraftApp, last_listed_row};
use crate::file_open::{DropDest, DropTo, RowSlot};

/// Synthetic `LayerTree` of open nested groups: either a linear chain of `depth` nodes
/// (`1 -> 2 -> ... -> depth`), or a self-loop (`1 -> 1`) when `cyclic` is true.
#[derive(PlainData)]
struct DeepOpenGroups {
    depth: u64,
    cyclic: bool,
}

impl LayerTree for DeepOpenGroups {
    type Id = LayerId;

    fn children(&self, parent: Option<&Self::Id>) -> Vec<Self::Id> {
        match parent {
            None => vec![LayerId(1)],
            Some(id) if self.cyclic => vec![*id],
            Some(id) if id.0 < self.depth => vec![LayerId(id.0 + 1)],
            Some(_) => Vec::new(),
        }
    }

    fn parent(&self, id: &Self::Id) -> Option<Self::Id> {
        if self.cyclic { Some(*id) } else { id.0.checked_sub(1).filter(|&p| p >= 1).map(LayerId) }
    }

    fn is_open(&self, _id: &Self::Id) -> bool {
        true
    }

    fn sub_rows_open(&self, _id: &Self::Id, _group: SubRowGroup) -> bool {
        false
    }

    fn info(&self, id: &Self::Id) -> LayerInfo {
        LayerInfo::new(format!("Group {}", id.0), LayerKind::Group)
    }

    fn selection(&self) -> LayerSelection<Self::Id> {
        LayerSelection::default()
    }

    fn sub_rows(&self, _id: &Self::Id, _group: SubRowGroup) -> Option<SubRows> {
        None
    }

    fn properties(&self) -> Option<LayerProperties> {
        None
    }

    fn blend_modes(&self, _group: bool, _current: &str) -> Vec<Entry<String>> {
        Vec::new()
    }

    fn listed(&self, _id: &Self::Id, _filter: &LayerFilter) -> bool {
        true
    }
}

fn harness_with_layers() -> (Harness<'static, Box<PhotocraftApp>>, LayerId, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let bottom = s.active().unwrap().doc.layers[0].id;
    let top_id = s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap()["layer"].as_u64().unwrap();
    let top = LayerId(top_id);
    let app = PhotocraftApp::new(s, crate::Services::default());
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    (h, bottom, top)
}

/// `last_listed_row` caps recursion at `MAX_GROUP_DEPTH`, so deeply nested or cyclic open groups
/// terminate cleanly instead of overflowing the stack.
#[test]
fn last_listed_row_bounds_open_group_recursion_at_max_group_depth() {
    let filter = LayerFilter::default();
    let deep = DeepOpenGroups { depth: MAX_GROUP_DEPTH as u64 + 10, cyclic: false };
    assert_eq!(
        last_listed_row(&deep, &filter, None),
        Some(LayerId(MAX_GROUP_DEPTH as u64 + 1)),
        "descent stops at MAX_GROUP_DEPTH instead of recursing unboundedly"
    );
    let cyclic = DeepOpenGroups { depth: 1, cyclic: true };
    assert_eq!(last_listed_row(&cyclic, &filter, None), Some(LayerId(1)), "a cyclic group tree terminates cleanly");
}

/// When the Layers panel filter switch is off (#10882/#18186), `drop_layers.last` uses the
/// unfiltered listing (every layer), not the inactive filter criteria.
#[test]
fn empty_space_layers_drop_uses_unfiltered_last_row_when_filter_switch_is_off() {
    let (mut h, bottom_pixel, top_adjust) = harness_with_layers();
    // Filter for adjustment layers only (hiding the bottom pixel layer).
    h.get_by_label("Filter for adjustment layers").click();
    h.run_steps(6);
    assert_eq!(
        h.state().drop_layers.as_ref().and_then(|d| d.last),
        Some(top_adjust),
        "with the filter switch on, only the matching adjustment layer is listed"
    );
    // Switching the filter off keeps the filter criteria but lists every layer again.
    h.get_by_label("Turn layer filtering on or off").click();
    h.run_steps(6);
    assert!(h.state().ui.layer_filter_off, "filter switch is now off");
    assert_eq!(
        h.state().drop_layers.as_ref().and_then(|d| d.last),
        Some(bottom_pixel),
        "with the filter switch off, the bottom-most listed row is the unfiltered bottom pixel layer"
    );
}

/// A floating in-root Layers panel (`Order::Middle`) accepts external file drops when unobstructed,
/// and yields to modal dialogs or a higher floating panel covering the pointer.
#[test]
fn floating_layers_panel_takes_external_drops_when_uncovered_and_yields_to_modals_and_higher_windows() {
    let (mut h, _bottom, _top) = harness_with_layers();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "layers", "x": 160.0, "y": 100.0, "width": 280.0, "height": 420.0}))
        .unwrap();
    h.run_steps(6);

    let (layer, list) = {
        let dl = h.state().drop_layers.as_ref().expect("floating Layers panel records drop_layers");
        (dl.layer.expect("floating panel records its egui layer"), dl.list)
    };
    assert_eq!(layer.order, egui::Order::Middle, "floating in-root Layers panel renders at Order::Middle");
    let at = list.center();
    let got = h.state().drop_to(&ctx, Some(at));
    assert!(
        matches!(got, DropTo::Layers(Some(RowSlot::Above(_) | RowSlot::Below(_)))),
        "got={got:?}, layer_at={:?}, dl_layer={layer:?}, frame={}/{:?}",
        ctx.layer_id_at(at),
        ctx.cumulative_frame_nr(),
        h.state().drop_layers.as_ref().map(|d| d.frame)
    );
    h.state_mut().services.cursor_pos = Some(Box::new(move |_: &egui::Context| Some(at)));
    let dests = h.state_mut().dropped_destinations(&ctx, &["photo.png".to_string()]);
    assert!(matches!(dests.as_slice(), [DropDest::Row(_)]), "uncovered floating Layers panel routes to Row: {dests:?}");

    // A modal alert blocks drops onto the floating Layers panel behind it.
    crate::dialogs::alerts::alert(h.state_mut(), "Blocking modal");
    h.run_steps(4);
    assert_eq!(h.state().drop_to(&ctx, Some(at)), DropTo::Window, "modal dialog blocks floating Layers drop");
    assert_eq!(h.state_mut().dropped_destinations(&ctx, &["photo.png".to_string()]), [DropDest::Open]);
    for d in h.state().framework.dialogs.open_dialogs() {
        h.state_mut().framework.dialogs.cancel_by_id(&ctx, d.id);
    }
    h.run_steps(4);

    // Another floating panel placed on top of the exact same rect also blocks drops onto Layers.
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "color", "x": 160.0, "y": 100.0, "width": 280.0, "height": 420.0}))
        .unwrap();
    h.run_steps(6);
    assert_eq!(h.state().drop_to(&ctx, Some(at)), DropTo::Window, "higher floating panel covering Layers blocks Layers drop");
    assert_eq!(h.state_mut().dropped_destinations(&ctx, &["photo.png".to_string()]), [DropDest::Open]);
}
