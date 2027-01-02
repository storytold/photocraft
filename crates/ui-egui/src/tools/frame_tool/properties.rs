//! The Frame section of Properties: size and position of the container, its stroke, the target and the image
//! commands.

use super::{Target, report, select, stroke, target};
use crate::PhotocraftApp;
use craft::behavior::EditEvent;
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, GlyphLabel, LabelKind, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, SideLabel, Trigger};
use craft::ui::display::Divider;
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::menu::Menu;
use craft::ui::runtime::env::UnitKind;
use craft::ui::sections::Section;
use craft::ui::text::NumberField;
use egui::Ui;
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use serde_json::{Value, json};
use std::ops::RangeInclusive;

/// The range of W and H, in pixels.
const SIZE: RangeInclusive<f64> = 1.0..=300_000.0;
/// The range of X and Y, in pixels.
const OFFSET: RangeInclusive<f64> = -300_000.0..=300_000.0;

/// A W or H gesture that has changed the frame: what a cancel puts back.
#[derive(Clone)]
struct Resize {
    /// The gesture's history coalesce key, which names the frame, the field and the gesture.
    key: String,
    /// The linear part of the transform before the gesture.
    before: [f64; 4],
    /// The linear part the gesture last wrote. A frame that no longer has it was changed by something else, so
    /// `before` no longer undoes only this gesture.
    written: [f64; 4],
}

/// A glyph-labelled pixel field. Returns the landed value, its change and whether the pass cancelled the gesture.
fn field(
    ui: &mut Ui,
    glyph: &'static str,
    name: &'static str,
    tip: &'static str,
    value: f64,
    range: &RangeInclusive<f64>,
    key: &str,
) -> Option<(f64, stroke::Change, bool)> {
    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(glyph))).scrub(true);
    let events = Field::new(name)
        .side(side)
        .show(ui, |ui, _| NumberField::new(name, Bind::given(Some(value))).range(range.clone()).unit_kind(UnitKind::Pixels).tooltip(tip).show(ui).edit.events)
        .inner
        .unwrap_or_default();
    let (v, change) = stroke::land(key, &events)?;
    Some((v?, change, matches!(events.last(), Some(EditEvent::Cancel { .. }))))
}

/// The lowest and highest factor that, shared by both columns, keeps the lengths `current` inside `SIZE`; `None`
/// when no factor does.
fn shared_scales(current: [f64; 2]) -> Option<(f64, f64)> {
    let (low, high) = (SIZE.start() / current[0].min(current[1]), SIZE.end() / current[0].max(current[1]));
    (low.is_finite() && low <= high).then_some((low, high))
}

/// The factors that scale the two columns of the linear part `m` (the width and the height) for an edit of the
/// column `edited` to `target` pixels. With `linked`, both columns take one shared scale, limited to the interval
/// that keeps both lengths inside `SIZE`, so a subpixel column still has a proportional result when one exists;
/// otherwise only the edited column changes. The scale is then moved inward until the lengths of the transform that
/// results, as the frame check measures them, are inside `SIZE` despite rounding. `None` means there is no edit: the
/// frame has no size, no proportional result exists, or a linked edit would leave the dimensions as they are.
pub(super) fn resize_scales(m: [f64; 6], edited: usize, target: f64, linked: bool) -> Option<[f64; 2]> {
    let [a, b, c, d, ..] = m;
    let current = [a.hypot(b), c.hypot(d)];
    if !(current[0] > 0. && current[1] > 0. && target.is_finite()) {
        return None;
    }
    let checked: &[usize] = if linked { &[0, 1] } else { &[edited] };
    let apply = |s: f64| {
        let mut scales = [1.0; 2];
        for &i in checked {
            scales[i] = s;
        }
        scales
    };
    let measure = |s: [f64; 2]| [(a * s[0]).hypot(b * s[0]), (c * s[1]).hypot(d * s[1])];
    let mut scale = target / current[edited];
    if linked {
        let (low, high) = shared_scales(current)?;
        scale = scale.clamp(low, high);
    }
    for _ in 0..8 {
        let lens = measure(apply(scale));
        let (least, most) = checked.iter().fold((f64::INFINITY, 0.0_f64), |(least, most), &i| (least.min(lens[i]), most.max(lens[i])));
        if most > *SIZE.end() {
            scale *= SIZE.end() / most * (1.0 - 4.0 * f64::EPSILON);
        } else if least < *SIZE.start() {
            scale *= SIZE.start() / least * (1.0 + 4.0 * f64::EPSILON);
        } else {
            break;
        }
    }
    let scales = apply(scale);
    let lens = measure(scales);
    if !checked.iter().all(|&i| SIZE.contains(&lens[i])) || (linked && lens == current) {
        return None;
    }
    Some(scales)
}

/// The linear part `[a, b, c, d]` of `m` after an edit of the column `edited` to `target` pixels, as `resize_scales`
/// limits it. An unlinked edit that needed no correction takes the requested length from `(column × target) /
/// current`, which is exact for an axis-aligned column, where `column × (target / current)` can be a rounding step
/// off and push the frame's pixel bounds a pixel wider. That result must pass the same size check.
pub(super) fn resized_linear(m: [f64; 6], edited: usize, target: f64, linked: bool) -> Option<[f64; 4]> {
    let scales = resize_scales(m, edited, target, linked)?;
    let [a, b, c, d, ..] = m;
    let mut linear = [a * scales[0], b * scales[0], c * scales[1], d * scales[1]];
    if !linked {
        let (column, current) = if edited == 0 { ([a, b], a.hypot(b)) } else { ([c, d], c.hypot(d)) };
        if scales[edited] == target / current {
            let exact = column.map(|n| n * target / current);
            if SIZE.contains(&exact[0].hypot(exact[1])) {
                linear[2 * edited..2 * edited + 2].copy_from_slice(&exact);
            }
        }
    }
    Some(linear)
}

/// The lowest and highest length the column `edited` of `m` can take in a linked edit, as `resize_scales` writes
/// them: the shared scale limits, moved inward by the same correction, so the field's proposal at an end is the
/// value the frame ends up with. An end the edit would leave as it is stays at the current length. `None` when no
/// shared scale keeps both lengths inside `SIZE`.
pub(super) fn linked_range(m: [f64; 6], edited: usize) -> Option<RangeInclusive<f64>> {
    let [a, b, c, d, ..] = m;
    let current = [a.hypot(b), c.hypot(d)];
    shared_scales(current)?;
    let end = |target: f64| {
        resize_scales(m, edited, target, true).map_or(current[edited], |s| if edited == 0 { (a * s[0]).hypot(b * s[0]) } else { (c * s[1]).hypot(d * s[1]) })
    };
    let (low, high) = (end(0.0), end(f64::MAX));
    Some(low.min(high)..=low.max(high))
}

/// Where the Inset Image menu keeps which entry was used last, for every frame: the linked one or the embedded one.
fn last_linked_id() -> egui::Id {
    egui::Id::unique("photocraft.frame.inset_image.linked")
}

/// The Inset Image section (#31355): a menu that places a file from disk into the frame. It shows the entry used last and
/// returns the one picked, `true` for the linked one, which is greyed for the reason `no_link`: on the web a file has no
/// place on a disk to link to.
fn inset_image(ui: &mut Ui, open: bool, no_link: Option<String>) -> Option<bool> {
    let label = |linked: bool| if linked { tl!("Place from Local Disk - Linked") } else { tl!("Place from Local Disk - Embedded") };
    let last = ui.ctx().data(|data| data.get_temp(last_linked_id())).unwrap_or(false);
    let linked = Entry::new(true, label(true));
    let entries = [
        Entry::new(false, label(false)),
        match no_link {
            Some(reason) => linked.disabled_reason(crate::i18n::t(&reason).to_owned()),
            None => linked,
        },
    ];
    Section::new(tl!("Inset Image"))
        .show(ui, |ui, _| {
            let button = Button::new(label(last)).popup(PopupKind::Menu).enabled(open).show(ui);
            Menu::new(tl!("Inset Image")).opened_by(&button, Trigger::Press).pick(ui, &entries).picked
        })
        .inner
        .flatten()
}

/// Why the menu places nothing now, as File › Place Embedded and Place Linked say it.
fn held_back(app: &PhotocraftApp, linked: bool) -> Option<String> {
    let command = if linked { "file.placeLinked" } else { "file.placeEmbedded" };
    crate::menus::held_by_mode(app, command).or_else(|| crate::enable_rules::refusal(app, command, &json!({})))
}

/// Asks for a file and places it into `frame`, whose rectangle stays. The step is named as a place also when the frame had
/// content.
fn place_into(app: &mut PhotocraftApp, frame: LayerId, linked: bool) -> Result<Value, String> {
    if let Some(why) = held_back(app, linked).or_else(|| app.refuse_place()) {
        return Err(why);
    }
    if app.ui.transform.is_some() {
        return Err("Commit or cancel the transform first".into());
    }
    let document = app.active_doc_id()?;
    app.pick_file_bytes(move |app, name, bytes| {
        if app.ui.transform.is_some() {
            return Err("Commit or cancel the transform first".into());
        }
        app.refocus(document)?;
        // One of them can have begun while the file was chosen.
        if let Some(why) = held_back(app, linked) {
            return Err(why);
        }
        let link = linked.then(|| name.clone());
        let result = app.place_bytes_with(&name, bytes, link, &json!({"frame": frame.0, "placeStep": true}))?;
        crate::jobs_ui::track_place(app, &name, &result);
        app.ctx().data_mut(|data| data.insert_temp(last_linked_id(), linked));
        Ok(result)
    })
}

/// What the Command section's buttons work on (#31361): the frame's smart object, and whether it links to a file outside the
/// document. `None` for an empty frame, for content that is no smart object, and with Lock All on the frame or its content.
fn command_target(doc: &Document, frame: &Layer) -> Option<(LayerId, bool)> {
    let content = frame.children()?.first()?;
    let LayerContent::Smart(smart) = &content.content else { return None };
    let linked = !photocraft_io::linked::is_embedded(&doc.metadata, &smart.source);
    (!doc.effective_locks(content.id).all).then_some((content.id, linked))
}

/// The Command section: Edit Contents, and Convert to Linked for embedded content or Embed for linked content. It returns the
/// command picked and the layer it runs on.
fn commands(ui: &mut Ui, target: Option<(LayerId, bool)>) -> Option<(&'static str, LayerId)> {
    // An empty or locked frame shows Embed, as measured for an empty one.
    let second = match target {
        Some((_, false)) => (tl!("Convert to Linked…"), "layer.smartObjects.convertToLinked"),
        _ => (tl!("Embed"), "layer.smartObjects.convertToEmbedded"),
    };
    let mut picked = None;
    Section::new(tl!("Command")).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            for (label, command) in [(tl!("Edit Contents"), "layer.smartObjects.editContents"), second] {
                if Button::new(label).enabled(target.is_some()).show(ui).clicks > 0 {
                    picked = target.map(|(layer, _)| (command, layer));
                }
            }
        });
    });
    picked
}

/// Frame-aware Properties: W/H/X/Y edit the container; the content can be selected, fitted or replaced.
pub(crate) fn properties(app: &mut PhotocraftApp, ui: &mut Ui, l: &Layer) {
    let Some(f) = &l.frame else { return };
    let locked = app.session.active().is_some_and(|st| {
        let locks = st.doc.effective_locks(l.id);
        locks.all || locks.position
    });
    let id = l.id;
    let [a, b, c, d, x, y] = f.transform.m;
    let (w, h) = (a.hypot(b), c.hypot(d));
    let filled = l.children().is_some_and(|c| !c.is_empty());
    let current = target(app, l);
    let mut stroke_value = f.stroke.clone();
    let targets: Vec<Entry<Target>> = if filled {
        vec![Entry::new(Target::Frame, tl!("Frame")), Entry::new(Target::Content, tl!("Image")), Entry::new(Target::Both, tl!("Both"))]
    } else {
        vec![Entry::new(Target::Frame, tl!("Frame"))]
    };

    let mut geometry: Option<([f64; 6], stroke::Change)> = None;
    let mut stroke_change = None;
    let mut pick_stroke = false;
    let mut picked_target = None;
    let mut fit: Vec<&'static str> = Vec::new();
    let resize_id = egui::Id::unique("frame.properties.resize_gesture");
    let resize: Option<Resize> = ui.ctx().data(|data| data.get_temp(resize_id));
    // What a cancelled W or H gesture puts back.
    let mut restored = None;

    Section::fixed(tl!("Frame")).enabled(!locked).show(ui, |ui, _| {
        FieldGroup::new(tl!("Frame")).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            let mut values = [w, h, x, y];
            let mut edited = None;
            let mut linear = [a, b, c, d];
            Row::new().fill_width().show(ui, |ui, _| {
                let link = egui::Id::unique("frame.properties.link_dimensions");
                let mut linked = ui.ctx().data(|data| data.get_temp(link)).unwrap_or(false);
                for (i, glyph, name, tip, key) in
                    [(0, "W", tl!("Width"), tl!("Set the width of the frame"), "w"), (1, "H", tl!("Height"), tl!("Set the height of the frame"), "h")]
                {
                    if i == 1 {
                        let label = tl!("Constrain proportions");
                        craft::ui::buttons::ToggleButton::new(label.to_owned(), Bind::bound(&mut linked))
                            .icon(craft::behavior::IconId::new("link"))
                            .icon_only()
                            .tooltip(label)
                            .show(ui);
                        ui.ctx().data_mut(|data| data.insert_temp(link, linked));
                    }
                    // A linked field holds its value where the other side stays inside the limits too. A scrub the frame
                    // could not follow would end the field's gesture, and Escape would have nothing to cancel.
                    let range = linked.then(|| linked_range([a, b, c, d, x, y], i)).flatten().unwrap_or(SIZE);
                    let Some((v, ch, cancelled)) = field(ui, glyph, name, tip, values[i], &range, &format!("frame:{}:{key}", id.0)) else {
                        continue;
                    };
                    if cancelled {
                        // The limits and the link bind an edit, not the restore.
                        if let Some(r) = resize.as_ref().filter(|r| ch.coalesce.as_ref() == Some(&r.key) && r.written == [a, b, c, d]) {
                            restored = Some(r.before);
                            edited = Some(ch);
                        }
                    } else if let Some(next) = resized_linear([a, b, c, d, x, y], i, v, linked) {
                        if linked {
                            linear = next;
                        } else {
                            linear[2 * i..2 * i + 2].copy_from_slice(&next[2 * i..2 * i + 2]);
                        }
                        edited = Some(ch);
                    }
                }
            });
            Row::new().fill_width().show(ui, |ui, _| {
                for (i, glyph, tip, key) in
                    [(2, "X", tl!("Set the horizontal position of the frame"), "x"), (3, "Y", tl!("Set the vertical position of the frame"), "y")]
                {
                    if let Some((v, ch, _)) = field(ui, glyph, glyph, tip, values[i], &OFFSET, &format!("frame:{}:{key}", id.0)) {
                        values[i] = v;
                        edited = Some(ch);
                    }
                }
            });
            if let Some(ch) = edited {
                let [na, nb, nc, nd] = restored.unwrap_or(linear);
                geometry = Some(([na, nb, nc, nd, values[2], values[3]], ch));
            }
            let (ch, pick) = stroke::cells(app, ui, &mut stroke_value, &format!("frame:{}:stroke", id.0));
            stroke_change = ch;
            pick_stroke = pick;
            Divider::horizontal().show(ui);
            let pick = Segmented::new(tl!("Target"), Bind::given(current), &targets).show(ui).events;
            if let Some(t) = pick.landed() {
                picked_target = Some(*t);
            }
            if filled {
                for (mode, label) in [("contentToFrame", tl!("Fit Content to Frame")), ("frameToContent", tl!("Fit Frame to Content"))] {
                    if Button::new(label).show(ui).clicks > 0 {
                        fit.push(mode);
                    }
                }
            }
        });
    });

    if let Some((m, ch)) = geometry {
        let r = app.run("layer.frame.set", json!({"layer":id.0,"transform":m,"coalesce":ch.coalesce,"historyName":photocraft_engine::frame_cmds::EDIT_FRAME}));
        let written = [m[0], m[1], m[2], m[3]];
        if r.is_ok()
            && written != [a, b, c, d]
            && let Some(key) = ch.coalesce
        {
            // The gesture's first write reads the frame as it was; so does the first one after another writer's change.
            let before = resize.filter(|r| r.key == key && r.written == [a, b, c, d]).map_or([a, b, c, d], |r| r.before);
            ui.ctx().data_mut(|data| data.insert_temp(resize_id, Resize { key, before, written }));
        }
        report(app, r);
    }
    if let Some(ch) = stroke_change {
        let r = app.run(
            "layer.frame.set",
            json!({"layer":id.0,"stroke":stroke::param(&stroke_value),"coalesce":ch.coalesce,"historyName":photocraft_engine::frame_cmds::SET_FRAME_STROKE}),
        );
        report(app, r);
    }
    // The well opens the app's Color Picker, as every other colour well does (#2144).
    if pick_stroke && let (Some(document), Some(s)) = (app.session.active().map(|st| st.doc.id), stroke_value.as_ref()) {
        let title = crate::color_picker_ui::title_for(tl!("Stroke Color"));
        crate::color_picker_ui::open_for(app, &title, stroke::color_of(s), None, crate::color_picker_ui::PickTarget::FrameStroke { document, layer: id });
    }
    if let Some(t) = picked_target {
        select(app, id, t);
    }
    // Lock All greys this menu, as measured. So does Lock Position, under which the engine places nothing into the frame, and
    // a mode that holds the File menu's place commands.
    let open = crate::menus::held_by_mode(app, "file.placeEmbedded").is_none()
        && app.session.active().is_some_and(|st| {
            let locks = st.doc.effective_locks(id);
            !locks.all && !locks.position
        });
    let no_link = app.session.disabled_reason("file.placeLinked");
    if let Some(linked) = inset_image(ui, open, no_link) {
        let r = place_into(app, id, linked);
        report(app, r);
    }
    for mode in fit {
        let r = app.run("layer.frame.fit", json!({"layer":id.0,"mode":mode}));
        report(app, r);
    }
    let content = app.session.active().and_then(|st| command_target(&st.doc, l));
    if let Some((command, layer)) = commands(ui, content) {
        let ctx = ui.ctx().clone();
        let r = crate::menus::invoke(app, &ctx, command, json!({"layer":layer.0}));
        report(app, r);
    }
}
