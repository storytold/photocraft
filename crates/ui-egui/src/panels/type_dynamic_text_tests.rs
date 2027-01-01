//! #31510: the layouts and the Release button of Properties' Dynamic Text section, and the command behind Release.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::text::{DynamicLayout, DynamicText, TextShape};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_text::TextLayout;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const PROSE: &str = "The quick brown fox jumps over the lazy dog and runs away from the big bad wolf";

/// The Dynamic Text section for a document whose active layer is `words` in a box of `size`.
fn harness(words: &str, size: [f32; 2]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("type.create", json!({"text": words, "x": 100, "y": 100, "size": 18, "box": [100, 100, size[0], size[1]]})).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(400.0, 400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::section(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn run(h: &mut H, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(3);
}

fn active(h: &H) -> LayerId {
    h.state().session.active().unwrap().active_layer.unwrap()
}

fn text(h: &H) -> &TextLayer {
    super::target_text(h.state()).unwrap()
}

fn layout(t: &TextLayer) -> TextLayout {
    photocraft_text::shared().lock().unwrap().layout(t, 72.0)
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The layout Block or the button Release.
fn control<'h>(h: &'h H, name: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(if name == "Block" { Role::RadioButton } else { Role::Button }, name)
}

fn click(h: &mut H, name: &str) {
    control(h, name).click();
    h.run_steps(3);
}

fn enabled(h: &H, name: &str) -> bool {
    !control(h, name).accesskit_node().is_disabled()
}

fn block_pressed(h: &H) -> bool {
    control(h, "Block").accesskit_node().toggled() == Some(Toggled::True)
}

/// The glyphs with ink: where they stand, with their baseline shift, and their size (px).
fn drawn(t: &TextLayer) -> Vec<(u32, [f32; 3])> {
    let l = layout(t);
    let inked = |r: &std::ops::Range<usize>| t.text[r.clone()].chars().any(|c| !c.is_whitespace() && !c.is_control());
    let glyphs = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| inked(r));
    glyphs.map(|(g, _)| (g.id, [g.x, g.y - l.styles[g.style as usize].baseline_shift_pt * l.px_per_pt, l.faces[g.face as usize].size_px])).collect()
}

/// `after` draws what `before` does, to within a pixel.
fn assert_same_picture(before: &TextLayer, after: &TextLayer, case: &str) {
    let (a, b) = (drawn(before), drawn(after));
    assert_eq!(a.len(), b.len(), "{case}");
    assert!(a.iter().zip(&b).all(|(a, b)| a.0 == b.0 && a.1.iter().zip(&b.1).all(|(a, b)| (a - b).abs() < 1.0)), "{case}: {a:?} {b:?}");
}

/// The size and leading each line's characters have; `None` where a line mixes them.
fn line_styles(t: &TextLayer) -> Vec<Option<(f32, Option<f32>)>> {
    let line = |l: &photocraft_text::LineInfo| {
        let mut at = 0;
        let runs = t.runs.iter().filter(|r| {
            at += r.len;
            at > l.range.start && at - r.len < l.range.end
        });
        let mut styles: Vec<_> = runs.map(|r| (r.style.size_pt, r.style.leading_pt)).collect();
        styles.dedup();
        (styles.len() == 1).then(|| styles[0])
    };
    layout(t).lines.iter().map(line).collect()
}

#[test]
fn release_keeps_the_picture_as_ordinary_type_in_one_step() {
    let mut h = harness(PROSE, [300.0, 150.0]);
    assert!(!block_pressed(&h) && !enabled(&h, "Release"), "no layout and no Release before the fit is on");
    click(&mut h, "Block");
    assert!(block_pressed(&h) && enabled(&h, "Release"));
    let (fitted, before) = (text(&h).clone(), steps(&h));
    click(&mut h, "Release");
    let released = text(&h).clone();
    assert_eq!((released.dynamic, steps(&h)), (None, before + 1));
    assert_eq!((&released.text, &released.shape), (&fitted.text, &fitted.shape));
    assert_same_picture(&fitted, &released, "prose");
    let styles: Vec<_> = line_styles(&released).into_iter().map(|s| s.expect("one size and leading per line")).collect();
    assert!(styles.len() > 1 && styles.windows(2).any(|w| w[0].0 != w[1].0), "{styles:?}");
    assert!(styles[0].1.is_none() && styles[1..].iter().all(|s| s.1.is_some()), "only the first line's leading is automatic: {styles:?}");
    assert!(!block_pressed(&h) && !enabled(&h, "Release"));
    // Released type is not fitted again by the next edit.
    run(&mut h, "type.setStyle", json!({"tracking": 10}));
    assert_eq!(text(&h).dynamic, None);
    for _ in 0..2 {
        run(&mut h, "edit.undo", json!({}));
    }
    assert_eq!((text(&h).dynamic, &text(&h).runs), (fitted.dynamic, &fitted.runs));
}

#[test]
fn spacing_committed_with_release_or_dynamic_fit_is_saved_first() {
    for (field, percent, action, role) in [("Word spacing", "250", "Release", Role::Button), ("Line spacing", "200", "Dynamic fit", Role::CheckBox)] {
        let mut h = harness(PROSE, [300.0, 250.0]);
        click(&mut h, "Block");
        h.get_by_role_and_label(Role::SpinButton, field).click();
        h.run_steps(3);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(percent.into()));
        h.step();
        let before = text(&h).dynamic.unwrap();
        // Raw input and the queued accessibility click reach the same frame.
        h.input_mut().events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.get_by_role_and_label(role, action).click_accesskit();
        h.step();
        assert!(!h.state().ui.status_error, "{action}: {}", h.state().ui.status);
        let plain = text(&h).clone();
        assert_eq!(plain.dynamic, None, "{action}");
        run(&mut h, "edit.undo", json!({}));
        let fitted = text(&h);
        let changed = fitted.dynamic.unwrap();
        if action == "Release" {
            assert!(changed.word_spacing > before.word_spacing);
            assert_same_picture(fitted, &plain, "spacing committed with Release");
        } else {
            assert!(changed.line_spacing > before.line_spacing);
        }
    }
}

/// The command without the GUI, on text and settings that ordinary type sets differently.
#[test]
fn release_keeps_the_picture_of_other_blocks() {
    type Setup = [(&'static str, Value)];
    let cases: [(&str, &str, [f32; 2], &Setup); 9] = [
        ("a block shrunk to its box", PROSE, [600.0, 20.0], &[]),
        ("paragraphs", "One two\nthree four\n\nfive", [300.0, 400.0], &[("type.setStyle", json!({"spaceBefore": 6, "spaceAfter": 4}))]),
        ("wide word spaces", PROSE, [300.0, 250.0], &[("type.dynamicText.set", json!({"wordSpacing": 250}))]),
        ("no word spaces", PROSE, [300.0, 250.0], &[("type.dynamicText.set", json!({"wordSpacing": 0}))]),
        ("loose lines", PROSE, [300.0, 250.0], &[("type.dynamicText.set", json!({"lineSpacing": 200}))]),
        ("centred", PROSE, [900.0, 20.0], &[("type.setStyle", json!({"align": "center"}))]),
        ("stretched letters", PROSE, [300.0, 250.0], &[("type.setStyle", json!({"verticalScale": 150}))]),
        // The Block layout fits both letters from the smallest size it knows, so it draws them equally large.
        (
            "a size too small to fit",
            "ab",
            [300.0, 250.0],
            &[("type.setStyle", json!({"size": 0.1})), ("type.setStyle", json!({"size": 0.01, "range": [1, 2]}))],
        ),
        ("raised superscript", "E = mc2", [300.0, 250.0], &[("type.setStyle", json!({"baseline": "superscript", "baselineShift": 3, "range": [6, 7]}))]),
    ];
    for (case, words, size, setup) in cases {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 1000, "height": 600})).unwrap();
        s.execute("type.create", json!({"text": words, "x": 40, "y": 40, "size": 18, "box": [40, 40, size[0], size[1]]})).unwrap();
        s.execute("type.dynamicText.block", json!({})).unwrap();
        for (id, params) in setup {
            s.execute(id, params.clone()).unwrap();
        }
        let layer = |s: &photocraft_engine::Session| {
            let d = s.active().unwrap();
            match &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
                LayerContent::Text(t) => t.clone(),
                _ => panic!("the active layer is type"),
            }
        };
        let fitted = layer(&s);
        s.execute("type.dynamicText.release", json!({})).unwrap_or_else(|e| panic!("{case}: {e}"));
        let released = layer(&s);
        assert_eq!(released.dynamic, None, "{case}");
        assert_same_picture(&fitted, &released, case);
    }
}

#[test]
fn a_layout_or_release_chosen_while_typing_is_a_step_of_its_own() {
    for button in ["Block", "Release"] {
        let mut h = harness(PROSE, [300.0, 250.0]);
        if button == "Release" {
            click(&mut h, "Block");
        }
        let was = text(&h).dynamic;
        let ctx = h.ctx.clone();
        crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
        super::super::host::type_text(h.state_mut(), "Typed ");
        h.run_steps(3);
        click(&mut h, button);
        assert!(h.state().ui.text_edit.is_none(), "{button} commits the edit");
        assert_ne!(text(&h).dynamic, was);
        let typed = text(&h).text.clone();
        assert!(typed.contains("Typed "));
        run(&mut h, "edit.undo", json!({}));
        assert_eq!((text(&h).dynamic, &text(&h).text), (was, &typed), "{button}: undo keeps the typing");
    }
}

#[test]
fn the_section_is_greyed_with_several_type_layers() {
    let mut h = harness(PROSE, [300.0, 250.0]);
    click(&mut h, "Block");
    let first = active(&h);
    run(&mut h, "type.create", json!({"text": "Two", "x": 10, "y": 30}));
    let second = active(&h);
    run(&mut h, "layer.select", json!({"layers": [second.0, first.0]}));
    let several = h.state().session.active().unwrap().selected_layers().len();
    assert_eq!((several, enabled(&h, "Block"), enabled(&h, "Release")), (2, false, false));
}

/// Release covers horizontal Block type in a box; elsewhere the layer stays as it is.
#[test]
fn release_is_refused_where_it_is_not_defined() {
    let mut h = harness(PROSE, [300.0, 250.0]);
    let id = active(&h);
    let set = |h: &mut H, change: &dyn Fn(&mut TextLayer)| {
        let edited = h.state_mut().session.edit("import", |doc, _| {
            if let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content {
                change(t);
            }
            Ok(())
        });
        edited.unwrap();
        h.run_steps(3);
        let before = text(h).clone();
        assert!(!enabled(h, "Release"));
        assert!(h.state_mut().run("type.dynamicText.release", json!({"layer": id.0})).is_err());
        assert_eq!((&before.runs, before.dynamic), (&text(h).runs, text(h).dynamic));
    };
    set(&mut h, &|t| t.dynamic = Some(DynamicText::new(DynamicLayout::Circle)));
    set(&mut h, &|t| {
        t.dynamic = Some(DynamicText::new(DynamicLayout::Block));
        t.orientation = photocraft_doc::text::Orientation::Vertical;
    });
    set(&mut h, &|t| {
        t.orientation = photocraft_doc::text::Orientation::Horizontal;
        t.shape = TextShape::Path { path: Default::default(), start: 0.0, end: None, flip: false, lower_half: false };
    });
    set(&mut h, &|t| t.shape = TextShape::Point);
    run(&mut h, "type.dynamicText.off", json!({"layer": id.0}));
    assert_eq!(text(&h).dynamic, None);
}

/// Ordinary list items hang from their markers, a Block layout's lines do not: Release says so and changes nothing.
#[test]
fn release_is_refused_when_ordinary_type_would_look_different() {
    let mut h = harness(PROSE, [300.0, 250.0]);
    run(&mut h, "type.setStyle", json!({"list": "bullet"}));
    click(&mut h, "Block");
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(3);
    let (before, was) = (text(&h).clone(), steps(&h));
    assert!(h.state_mut().session.precheck("type.dynamicText.release", &json!({})).is_err(), "refused before a floating selection drops");
    click(&mut h, "Release");
    assert!(h.state().ui.status_error, "the status bar says why");
    assert!(h.state().ui.text_edit.is_some(), "the text edit goes on");
    assert_eq!((text(&h).dynamic, &text(&h).runs, steps(&h)), (before.dynamic, &before.runs, was));
}

#[test]
fn a_refused_release_keeps_the_floating_selection() {
    let mut h = harness(PROSE, [300.0, 250.0]);
    let id = active(&h);
    run(&mut h, "type.setStyle", json!({"list": "bullet"}));
    click(&mut h, "Block");
    run(&mut h, "layer.new.layer", json!({}));
    run(&mut h, "select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20}));
    run(&mut h, "edit.fill", json!({"color": "#ff0000"}));
    run(&mut h, "select.float", json!({"dx": 15, "dy": 0}));
    let before = steps(&h);
    let s = &mut h.state_mut().session;
    assert!(photocraft_engine::float_cmds::floating(s.active().unwrap()).is_some());
    let err = s.execute("type.dynamicText.release", json!({"layer": id.0})).unwrap_err();
    assert!(err.to_string().contains("ordinary type cannot keep the look"));
    assert!(photocraft_engine::float_cmds::floating(s.active().unwrap()).is_some());
    assert_eq!(steps(&h), before);
}

#[test]
fn a_locked_layer_is_refused_before_comparing_the_picture() {
    let mut h = harness(PROSE, [300.0, 250.0]);
    run(&mut h, "type.setStyle", json!({"list": "bullet"}));
    click(&mut h, "Block");
    run(&mut h, "layer.lockLayers", json!({"all": true}));
    let s = &mut h.state_mut().session;
    let params = json!({});
    let checked = s.precheck("type.dynamicText.release", &params);
    let dispatched = s.execute("type.dynamicText.release", params);
    for result in [checked.map(|()| Value::Null), dispatched] {
        assert!(result.unwrap_err().to_string().contains("the layer is locked"));
    }
}

/// Justification stretches letters to fill the box where the fitted line is narrower. After a tiny first letter the
/// large one hardly moves, it only gets wider.
#[test]
fn release_is_refused_when_justification_would_stretch_a_letter() {
    let fit = |width: f32| {
        let mut h = harness("a W", [width, 40.0]);
        let spacing = |max: i32| json!({"minimum": 100, "desired": 100, "maximum": max});
        run(&mut h, "type.setStyle", json!({"align": "justifyAll", "wordSpacing": spacing(100), "glyphScaling": spacing(200)}));
        run(&mut h, "type.setStyle", json!({"size": 1, "range": [0, 2]}));
        click(&mut h, "Block");
        h
    };
    let line = layout(text(&fit(600.0))).lines[0].clone();
    let mut h = fit(line.x1 - line.x0 + 5.0);
    let (before, was) = (text(&h).clone(), steps(&h));
    click(&mut h, "Release");
    assert!(h.state().ui.status_error, "the status bar says why");
    assert_eq!((text(&h).dynamic, &text(&h).runs, steps(&h)), (before.dynamic, &before.runs, was));
}

/// Text with too many lines for the Block layout is drawn as ordinary type without the limits of justification; Release
/// compares it with the text once the limits apply, and refuses when justification would stretch a letter.
#[test]
fn release_is_refused_when_long_type_drawn_as_ordinary_would_be_justified() {
    let words = format!("a W{}", "\n".repeat(1100));
    let mut h = harness(&words, [600.0, 400.0]);
    let spacing = |max: i32| json!({"minimum": 100, "desired": 100, "maximum": max});
    run(&mut h, "type.setStyle", json!({"align": "justifyAll", "wordSpacing": spacing(100), "glyphScaling": spacing(200)}));
    click(&mut h, "Block");
    assert!(text(&h).dynamic.is_some());
    assert!(!photocraft_text::TextEngine::fits_block(text(&h)), "more lines than the Block layout lays out");
    let (before, was) = (text(&h).clone(), steps(&h));
    click(&mut h, "Release");
    assert!(h.state().ui.status_error, "the status bar says why");
    assert_eq!((text(&h).dynamic, &text(&h).runs, steps(&h)), (before.dynamic, &before.runs, was));
}
