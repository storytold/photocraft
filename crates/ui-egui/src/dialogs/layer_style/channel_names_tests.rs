//! #14858: the Blending Options page names the Channels check boxes and the Blend If entries as the reference
//! application does in RGB, CMYK, Lab and Grayscale documents. Lab lists no Gray and opens on Lightness, and its Gray
//! range survives OK; Grayscale shows the "Channels:" label without a check box, unless a script excluded its channel.
use craft::imaging::layer_style::BlendIfRange;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendRange;
use serde_json::json;

use super::tests::{DialogId, cancel, draft, edit, ok};
use super::{BLENDING, open};
use crate::PhotocraftApp;

/// Every name a Channels check box could carry in any mode, old or new.
const CHANNEL_LABELS: [&str; 13] = ["R", "G", "B", "C", "M", "Y", "K", "L", "a", "b", "A", "Gray", "Grey"];

/// The app on a new 8-bit `mode` document whose active layer is a pixel layer.
fn harness(mode: &'static str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1600.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 32, "height": 32, "depth": 8, "mode": mode})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

/// What the open Blending Options page shows.
struct Page {
    id: DialogId,
    /// The Channels check boxes, left to right.
    channels: Vec<String>,
    /// The entry the "Blend If:" field shows.
    shown: Option<String>,
    /// The Blend If list's entries, top to bottom.
    entries: Vec<String>,
}

/// Opens Layer Style on Blending Options and reads its Channels check boxes and its Blend If list.
fn open_page(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Page {
    let id = open(h.state_mut(), Some(BLENDING)).expect("the Layer Style dialog opens");
    h.run_steps(6);
    let mut checks: Vec<_> = h
        .query_all_by_role(Role::CheckBox)
        .filter_map(|n| n.accesskit_node().label().filter(|l| CHANNEL_LABELS.contains(&l.as_str())).map(|l| (n.rect().left(), l)))
        .collect();
    checks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let field = h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Blend If:")).expect("the Blend If field");
    let shown = field.value();
    field.click();
    h.run_steps(6);
    let mut options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    Page { id, channels: checks.into_iter().map(|(_, l)| l).collect(), shown, entries: options.into_iter().map(|(_, l)| l).collect() }
}

/// The one check of the RGB Channels labels and of the whole RGB Blend If list, each entry with the range it edits
/// (the page reads them from `channel_names` and `blend_if_entries`).
#[test]
fn rgb_names_its_channels_r_g_b() {
    let mode = photocraft_color::ColorMode::Rgb;
    assert_eq!(super::channel_names(mode), ["R", "G", "B"]);
    let entry = |range: usize, name: &str| craft::ui::contract::Entry::new(range, name.to_string());
    let entries = vec![entry(0, tl!("Gray")), entry(1, tl!("Red")), entry(2, tl!("Green")), entry(3, tl!("Blue"))];
    assert_eq!(super::blend_if_entries(mode), Some(entries));
}

#[test]
fn cmyk_lists_the_long_channel_names_after_gray() {
    let mut h = harness("cmyk");
    let page = open_page(&mut h);
    assert_eq!(page.entries, ["Gray", "Cyan", "Magenta", "Yellow", "Black"]);
    assert_eq!(page.shown.as_deref(), Some("Gray"));
    assert_eq!(page.channels, ["C", "M", "Y", "K"]);
}

#[test]
fn lab_opens_on_lightness_edits_its_range_and_keeps_gray() {
    let mut h = harness("lab");
    // A Gray range a script set: the Lab page does not list it, and OK must keep it.
    h.state_mut().run("layer.layerStyle.blendingOptions", json!({"blendIf": {"channel": "gray", "thisLayer": [20, 230]}})).unwrap();
    let gray_before = {
        let st = h.state().session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().blend_if.get(0)
    };
    assert_ne!(gray_before[0], BlendRange::FULL, "the script set the Gray range");
    let page = open_page(&mut h);
    assert_eq!(page.entries, ["Lightness", "a", "b"], "no Gray in the list");
    assert_eq!(page.shown.as_deref(), Some("Lightness"));
    assert_eq!(page.channels, ["L", "A", "B"]);
    // The bars the page opens on edit the shown entry's range.
    edit(h.state_mut(), page.id, |d| {
        let shown = d.blend_if_channel;
        d.style.blending.blend_if[shown].this_layer = BlendIfRange([40, 40, 200, 200]);
    });
    assert_eq!(draft(h.state(), page.id).style.blending.blend_if.len(), 4, "the style keeps the Gray entry");
    ok(h.state_mut(), page.id);
    h.run_steps(4);
    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.blend_if.get(1)[0], BlendRange { black: [40, 40], white: [200, 200] }, "Lightness is range 1");
    assert_eq!(layer.blend_if.get(0), gray_before, "the Gray range is kept");
}

#[test]
fn grayscale_shows_a_check_box_only_for_an_excluded_channel_and_it_turns_the_channel_back_on() {
    let mut h = harness("grayscale");
    let page = open_page(&mut h);
    assert!(page.channels.is_empty(), "no check box while the channel blends: {:?}", page.channels);
    assert!(h.query_all_by_label("Channels:").next().is_some(), "the Channels label stays");
    assert_eq!(page.entries, ["Gray"]);
    assert_eq!(page.shown.as_deref(), Some("Gray"));
    cancel(h.state_mut(), page.id);
    h.run_steps(2);

    // A script excluded the one channel: the page must still offer a control to clear that.
    h.state_mut().run("layer.layerStyle.blendingOptions", json!({"channels": [false]})).unwrap();
    let excluded = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let st = h.state().session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().excluded_channels & 1 != 0
    };
    assert!(excluded(&h), "the script excluded the channel");
    let page = open_page(&mut h);
    assert_eq!(page.channels, ["Gray"]);
    h.query_all_by_role(Role::CheckBox).find(|n| n.accesskit_node().label().as_deref() == Some("Gray")).expect("the Gray check box").click();
    h.run_steps(4);
    assert_eq!(draft(h.state(), page.id).style.blending.channels, [true], "ticking the box includes the channel");
    ok(h.state_mut(), page.id);
    h.run_steps(4);
    assert!(!excluded(&h), "OK writes the channel back as included");
}
