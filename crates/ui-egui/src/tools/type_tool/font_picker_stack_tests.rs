//! #22374: opening the shared font picker, the Type options bar's or the Character section's, closed the app on
//! Windows with no error, while the floating type bar's plain family list worked. Windows runs the UI on its 1 MiB
//! main-thread stack. The report does not name the interface language or the layer text; right-to-left text is a guess
//! at the cause, since the list's samples and the canvas preview are drawn from the layer's text. So the picker runs
//! here through the full app frame on such a stack, in English over Latin layer text and in Arabic over Arabic
//! text: open the list, walk the rows by key (each lead previews on the canvas), pick one.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// The most passes a harness may take to settle. The list asks for a pass after each one while job threads read the
/// rows' sample faces, so how many it takes depends on the machine: only a list that never settles reaches this.
const SETTLE_STEPS: u64 = 4096;

/// The smallest main-thread stack PhotoCraft ships on (Windows, and the web).
const MAIN_THREAD_STACK: usize = 1 << 20;

/// The family the test layer starts in, which both family fields show before the list opens.
const START_FAMILY: &str = "Inter";

/// The full app frame with one type layer of `text` selected and the Type tool on, in interface language `lang`:
/// the options bar and the Properties panel's Character section both show the family field.
fn harness(lang: &str, text: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let theme = crate::theme::AppTheme::pro();
    let text = text.to_owned();
    // Right-to-left letters fall back to the host's fonts in builds without craft-fonts; a missing glyph is not the
    // failure looked for here.
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).allow_missing_glyphs().build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.ui.theme = theme;
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": text, "font": START_FAMILY, "size": 18})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.sync_views();
        app
    });
    h.run_steps(4);
    h.state_mut().run("prefs.set", json!({"path": "interface.language", "value": lang})).expect("choose language");
    h.run_steps(4);
    // The dock and its sections finish laying out over a few more frames; a click on a field before then lands where the
    // field was.
    h.run_steps(32);
    h
}

/// The `nth` family field's text box (the options bar's, then the Character section's), found by the family it shows,
/// which holds in any interface language. The Character section's combo box node has no extent of its own, so the
/// click goes to the text box inside it.
fn family_field<'h>(h: &'h Harness<'static, Box<PhotocraftApp>>, nth: usize) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::TextInput).filter(|n| n.value().as_deref() == Some(START_FAMILY)).nth(nth).expect("the family field, showing the layer's family")
}

fn layer_font(app: &PhotocraftApp) -> String {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.font_family.clone(),
        _ => panic!("type layer"),
    }
}

/// Runs `f` on a thread with the Windows main-thread stack; a stack overflow aborts the test binary, a panic fails
/// the test.
fn on_main_thread_stack(name: String, f: impl FnOnce() + Send + 'static) {
    let pass = std::thread::Builder::new().name(name.clone()).stack_size(MAIN_THREAD_STACK).spawn(f).expect("spawn the pass");
    assert!(pass.join().is_ok(), "{name}: the font picker pass panicked");
}

/// Scrolls the Properties panel by the wheel until the `nth` family field is above the Layers panel's tabs. The panels
/// are told apart by their tab strips, which stack top to bottom: Color, Properties, Layers (named in any language).
fn scroll_properties_to(h: &mut Harness<'static, Box<PhotocraftApp>>, nth: usize) {
    if nth == 0 {
        return;
    }
    // The panel column is the one the field sits in, on the right or (in a right-to-left interface) the left.
    let field = family_field(h, nth).rect();
    let in_column = move |r: &egui::Rect| (field.left() - 30.0..=field.right() + 30.0).contains(&r.center().x);
    let strips = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let mut tops: Vec<f32> = h.query_all_by_role(Role::Tab).map(|n| n.rect()).filter(in_column).map(|r| r.top()).collect();
        tops.sort_by(f32::total_cmp);
        tops.dedup();
        tops
    };
    // Over the panel's second heading (the first names the layer, above the scrolled sections): a label, so the wheel
    // scrolls the panel and edits no field.
    let (properties_top, layers_top) = (strips(h)[1], *strips(h).last().expect("the Layers panel's tab strip"));
    let mut headings: Vec<egui::Rect> =
        h.query_all_by_role(Role::Heading).map(|n| n.rect()).filter(|r| in_column(r) && r.top() > properties_top && r.bottom() < layers_top).collect();
    headings.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let over = headings.get(1).expect("a section heading in the Properties panel").center();
    h.hover_at(over);
    h.run_steps(1);
    for _ in 0..20 {
        let layers_top = *strips(h).last().expect("the Layers panel's tab strip");
        if family_field(h, nth).rect().bottom() < layers_top {
            return;
        }
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -40.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.run_steps(2);
    }
    panic!("the Character section's family field never scrolled into view");
}

/// Opens the `nth` family field, walks the list by key and picks the lead, on the Windows main-thread stack.
fn open_walk_and_pick(lang: &'static str, text: &'static str, nth: usize) {
    on_main_thread_stack(format!("{lang}-{nth}"), move || {
        // Only a build with no catalogs at all is English only: there the Arabic layer text still runs, under the English
        // interface. With catalogs embedded, a missing language is a failure.
        let lang = if lang != "en" && !crate::i18n::needs_catalogs() { "en" } else { lang };
        assert!(crate::i18n::Lang::from_code(lang).is_some(), "{lang}: the language's catalog is embedded in this build");
        let mut h = harness(lang, text);
        assert_eq!(crate::i18n::current().code(), lang, "the frame draws in {lang}");
        // The Properties panel is shorter than its sections: the Character section's field starts below the panel's
        // edge, where a click would land on the Layers panel's tabs, so the wheel scrolls the panel first.
        scroll_properties_to(&mut h, nth);
        // The Layers panel's rows are tree items too: the list opened when more rows show than before the click.
        let layer_rows = h.query_all_by_role(Role::TreeItem).count();
        family_field(&h, nth).click();
        h.run();
        assert!(h.query_all_by_role(Role::TreeItem).count() > layer_rows, "{lang}, field {nth}, text {text:?}: the list opened with its rows");
        assert_eq!(layer_font(h.state()), START_FAMILY, "{lang}, field {nth}: opening the list changes no family");
        // Each lead the walk reaches previews on the canvas: the preview's key names the family shown.
        let mut previews = Vec::new();
        for _ in 0..8 {
            h.key_press(egui::Key::ArrowDown);
            h.run();
            previews.extend(crate::type_font_preview::canvas_key(h.state()));
        }
        previews.dedup();
        assert!(previews.len() > 1, "{lang}, field {nth}, text {text:?}: walking the rows previewed {} families on the canvas", previews.len());
        assert_eq!(layer_font(h.state()), START_FAMILY, "{lang}, field {nth}: a preview changes no family");
        h.key_press(egui::Key::Enter);
        h.run();
        let picked = layer_font(h.state());
        assert_ne!(picked, START_FAMILY, "{lang}, field {nth}, text {text:?}: the walk picked another family");
        assert!(super::families().contains(&picked), "{lang}, field {nth}, text {text:?}: the pick {picked:?} is a listed family");
    });
}

/// Interface language and layer text: the layer's text feeds the list's samples and the canvas preview. In a build
/// without catalogs the Arabic case runs under the English interface.
const CASES: [(&str, &str); 2] = [("en", "Sample"), ("ar", "\u{645}\u{631}\u{62D}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}")];

#[test]
fn the_options_bar_font_list_opens_and_picks_on_the_windows_main_thread_stack() {
    for (lang, text) in CASES {
        open_walk_and_pick(lang, text, 0);
    }
}

#[test]
fn the_character_section_font_list_opens_and_picks_on_the_windows_main_thread_stack() {
    for (lang, text) in CASES {
        open_walk_and_pick(lang, text, 1);
    }
}
