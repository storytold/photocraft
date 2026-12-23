//! #17661: while a crop is pending in the Crop tool's default mode, the Layers panel lists a Crop Preview row (and a
//! Background row with a Background and Delete Cropped Pixels on) in place of the layers, with the Kind filter, the
//! locks, Fill, the footer and the panel menu greyed or emptied; Classic Mode, the untouched default frame and the
//! other tools list the layers as before, and the document's layers never change.

use craft::layers::ui::thumbs::{LayerThumb, ThumbContents};
use craft::layers::ui::tree::LayerTree;
use craft::ui::menu::PanelRow;
use craft::ui::primitives::textures::{LoadedPicture, Priority, Revision, TextureState, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use super::{CropRows, CropThumbs};
use crate::PhotocraftApp;
use crate::layers_panel_nodes::row_drawn;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const ORANGE: &str = "#ff8000";
const BLUE: &str = "#0000ff";
const CYAN: &str = "#00ffff";

/// 200 × 100: an orange Background, "Square" (blue at 50, 25, 100 × 50) over it, "Hidden" (cyan, all over) hidden on
/// top. Without `background` the Background is a layer.
fn document(background: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": ORANGE})).unwrap();
    if !background {
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    }
    s.execute("layer.new.layer", json!({"name": "Square"})).unwrap();
    s.execute("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": BLUE})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let hidden = s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": CYAN})).unwrap();
    s.execute("layer.setProps", json!({"layer": hidden, "visible": false})).unwrap();
    s
}

/// The app with `s` open, the Layers panel showing and the Crop tool picked with its default frame.
fn harness(s: Session) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(8);
    h
}

/// Pulls the default frame's bottom right corner in: a pending crop.
fn pend(h: &mut H) {
    let ctx = h.ctx.clone();
    let events = json!([
        {"kind": "move", "x": 200, "y": 100},
        {"kind": "down", "x": 200, "y": 100},
        {"kind": "move", "x": 170, "y": 90},
        {"kind": "move", "x": 150, "y": 80},
        {"kind": "up", "x": 150, "y": 80},
    ]);
    let (r, _) = crate::control::ControlRequest::new("ui.pointer", json!({"tool": "crop", "events": events}));
    let _ = crate::control::handle(h.state_mut(), &ctx, &r);
    h.run_steps(6);
    assert!(crate::crop_ui::pending(h.state()), "the corner drag leaves a pending crop");
}

/// The names of the active document's layers, bottom to top, with their visibility.
fn layers(h: &H) -> Vec<(String, bool)> {
    let st = h.state().session.active().unwrap();
    st.doc.walk().into_iter().map(|(_, _, l)| (l.name.clone(), l.visible)).collect()
}

/// The rows the panel lists at the top level, by name.
fn listed(rows: &CropRows) -> Vec<String> {
    rows.children(None).iter().map(|id| rows.info(id).name).collect()
}

/// Whether the control named `name` is drawn disabled: Fill is the panel's field, not the crop bar's Fill list.
fn disabled(h: &H, name: &str) -> bool {
    let role = match name {
        "Fill" => Role::SpinButton,
        "Kind filter type" => Role::ComboBox,
        _ => Role::Button,
    };
    h.get_by_role_and_label(role, name).accesskit_node().is_disabled()
}

#[test]
fn a_pending_crop_lists_crop_preview_and_background_in_place_of_the_layers() {
    let mut h = harness(document(true));
    let before = layers(&h);
    assert!(row_drawn(&h, "Square") && !row_drawn(&h, "Crop Preview"), "the default frame lists the layers");
    pend(&mut h);
    assert!(row_drawn(&h, "Crop Preview") && row_drawn(&h, "Background"), "the session's rows show");
    for name in ["Square", "Hidden"] {
        assert!(!row_drawn(&h, name), "{name} is not listed during the session");
    }
    let rows = CropRows::of(h.state()).expect("the session's rows");
    assert_eq!(listed(&rows), ["Crop Preview", "Background"]);
    let background = rows.info(&rows.background_row());
    assert!(!background.italic && !background.background && !background.locks.any(), "an upright Background row without a lock");
    assert!(rows.info(&rows.preview()).visible && background.visible, "both eyes on");
    assert_eq!(rows.selection().active, Some(rows.preview()), "Crop Preview is the selected row");
    assert_eq!(layers(&h), before, "the document's layers are unchanged by the session");

    crate::crop_ui::discard(h.state_mut());
    h.run_steps(6);
    assert!(row_drawn(&h, "Square") && !row_drawn(&h, "Crop Preview"), "cancelling brings the layers back");
    assert_eq!(layers(&h), before);
}

#[test]
fn no_background_or_delete_cropped_pixels_off_lists_crop_preview_alone() {
    let mut h = harness(document(false));
    pend(&mut h);
    assert_eq!(listed(&CropRows::of(h.state()).unwrap()), ["Crop Preview"], "no Background");

    let mut h = harness(document(true));
    h.state_mut().ui.tool_options.crop.delete_pixels = false;
    pend(&mut h);
    assert_eq!(listed(&CropRows::of(h.state()).unwrap()), ["Crop Preview"], "Delete Cropped Pixels off");
}

#[test]
fn classic_mode_the_default_frame_and_other_tools_list_the_layers() {
    let mut h = harness(document(true));
    assert_eq!(CropRows::of(h.state()), None, "the untouched default frame");
    pend(&mut h);
    h.state_mut().ui.tool_options.crop.shield.classic_mode = true;
    h.run_steps(4);
    assert!(crate::crop_ui::pending(h.state()) && CropRows::of(h.state()).is_none(), "Classic Mode");
    assert!(row_drawn(&h, "Square"), "Classic Mode lists the layers");

    let mut h = harness(document(true));
    pend(&mut h);
    h.state_mut().ui.tool = Tool::Move;
    assert_eq!(CropRows::of(h.state()), None, "another tool");
}

#[test]
fn the_kind_filter_locks_fill_and_footer_are_greyed_and_the_panel_menu_is_tab_group() {
    let mut h = harness(document(true));
    h.state_mut().ui.layers_settings.show_filters = true;
    h.run_steps(4);
    let names = ["Fill", "Lock all", "Create a new layer", "Create a new group", "Add a layer style", "Create new fill or adjustment layer"];
    for name in names {
        assert!(!disabled(&h, name), "{name} is live before the session");
    }
    assert!(crate::layers_panel_ui::panel_rows(h.state()).len() > 1, "the full panel menu before the session");
    pend(&mut h);
    for name in names {
        assert!(disabled(&h, name), "{name} is greyed during the session");
    }
    assert!(disabled(&h, "Kind filter type"), "the filter bar is greyed");
    let rows = crate::layers_panel_ui::panel_rows(h.state());
    assert!(matches!(rows.as_slice(), [PanelRow::Submenu(name, _)] if name.as_str() == "Tab Group"), "only Tab Group");
}

/// The thumbnail of the session row `pick` chooses, as the session's rows render it.
fn thumbnail(h: &H, pick: fn(&CropRows) -> LayerId) -> egui::ColorImage {
    let app = h.state();
    let st = app.session.active_tracked().unwrap();
    let rows = CropRows::of(app).expect("the session's rows");
    let layer = pick(&rows);
    let source = CropThumbs::new(&st.doc, rows.keys, st.revision(), app.session.tools.background);
    let key = LayerThumb::pixels(layer, ThumbContents::EntireDocument);
    match source.render(&key, &ThumbRequest::for_cell(32.0, 2.0)) {
        ThumbRender::Ready(image) => image,
        ThumbRender::Later(job) => match job(&craft::host::queue::Cancel::new()) {
            Ok(LoadedPicture::Image(image)) => image,
            _ => panic!("the job made no picture"),
        },
        ThumbRender::Blank => panic!("no thumbnail"),
        _ => panic!("an unknown answer"),
    }
}

/// Whether `image` has a pixel close to `hex`.
fn shows(image: &egui::ColorImage, hex: &str) -> bool {
    let want = egui::Color32::from_hex(hex).unwrap();
    image.pixels.iter().any(|p| (0..3).all(|i| p.to_array()[i].abs_diff(want.to_array()[i]) <= 8))
}

#[test]
fn crop_preview_shows_the_visible_layers_and_the_background_row_the_background_colour() {
    let mut h = harness(document(true));
    h.state_mut().run("tools.setColors", json!({"background": "#00c800"})).unwrap();
    pend(&mut h);
    let preview = thumbnail(&h, CropRows::preview);
    assert!(shows(&preview, ORANGE) && shows(&preview, BLUE), "the Background's pixels and the square");
    assert!(!shows(&preview, CYAN), "a hidden layer is not in the composite");
    let background = thumbnail(&h, CropRows::background_row);
    assert!(shows(&background, "#00c800") && !shows(&background, ORANGE), "the background colour, not the Background's pixels");
}

/// [`CropThumbs`]' revisions with no picture behind them: asking the store shows what it already holds.
struct Held<'a>(CropThumbs<'a>);

impl ThumbSource<LayerThumb<LayerId>> for Held<'_> {
    fn revision(&self, key: &LayerThumb<LayerId>, request: &ThumbRequest) -> Revision {
        self.0.revision(key, request)
    }

    fn render(&self, _key: &LayerThumb<LayerId>, _request: &ThumbRequest) -> ThumbRender {
        ThumbRender::Blank
    }
}

/// Steps until the panel's own request for `key` lands, with no input to run the panel for it.
fn wait_for_picture(h: &mut H, key: &LayerThumb<LayerId>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let waiting = |h: &H| {
        let thumbs = Thumbnails::<LayerThumb<LayerId>>::in_context(&h.ctx, super::CROP_THUMBS, ThumbnailOptions::new());
        thumbs.waited(&h.ctx, key).is_some()
    };
    while waiting(h) {
        assert!(std::time::Instant::now() < deadline, "the job never landed");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
}

/// #5418: the composite of a large layered document takes hundreds of milliseconds, so the pass that starts the crop
/// only queues it, and the panel's changes between the crop's rows and the layers, which share keys, keep it.
#[test]
fn the_crop_preview_picture_is_a_job_and_survives_the_layers_coming_back() {
    let mut h = harness(document(true));
    pend(&mut h);
    let rows = CropRows::of(h.state()).expect("the session's rows");
    let key = LayerThumb::pixels(rows.preview(), ThumbContents::EntireDocument);
    let request = ThumbRequest::for_cell(16.0, 1.0);
    {
        let app = h.state();
        let st = app.session.active_tracked().unwrap();
        let source = CropThumbs::new(&st.doc, rows.keys, st.revision(), app.session.tools.background);
        assert!(matches!(source.render(&key, &request), ThumbRender::Later(_)), "the pass does not composite the document");
    }
    wait_for_picture(&mut h, &key);
    crate::crop_ui::discard(h.state_mut());
    h.run_steps(6);
    assert!(row_drawn(&h, "Square"), "the layers are listed again");
    let app = h.state();
    let st = app.session.active_tracked().unwrap();
    let source = Held(CropThumbs::new(&st.doc, rows.keys, st.revision(), app.session.tools.background));
    let thumbs = Thumbnails::<LayerThumb<LayerId>>::in_context(&h.ctx, super::CROP_THUMBS, ThumbnailOptions::new());
    let held = thumbs.state(&h.ctx, &source, &key, &request, Priority::VISIBLE);
    assert!(matches!(held, TextureState::Ready(_)), "the next crop shows the picture without making it again");
}

/// A tile that failed to read when the picture was made, and reads again while the crop is still open, runs the panel,
/// which asks for the picture anew: neither changes the document.
#[test]
fn a_tile_that_reads_again_runs_the_panel_during_the_crop() {
    let mut h = harness(document(true));
    pend(&mut h);
    let rows = CropRows::of(h.state()).expect("the session's rows");
    wait_for_picture(&mut h, &LayerThumb::pixels(rows.preview(), ThumbContents::EntireDocument));
    h.run_steps(8);
    let ran = |h: &mut H| {
        let _ = crate::panels::region_versions::take_panel_runs();
        h.step();
        crate::panels::region_versions::take_panel_runs().iter().any(|id| id == "layers")
    };
    assert!(!ran(&mut h), "the panel is at rest");
    crate::scratch_reads::tests::simulate_read_error_transition();
    assert!(ran(&mut h), "the panel looks at its picture again");
}

/// An Indexed document crops with Delete Cropped Pixels forced on (#17676), so its Background row is listed with the
/// stored option off too.
#[test]
fn a_forced_delete_cropped_pixels_lists_the_background_row() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("image.mode.indexedColor", json!({})).unwrap();
    let mut h = harness(s);
    h.state_mut().ui.tool_options.crop.delete_pixels = false;
    pend(&mut h);
    assert_eq!(listed(&CropRows::of(h.state()).unwrap()), ["Crop Preview", "Background"]);
}
