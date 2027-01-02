//! The Frame section of Properties: size and position of the container, its stroke, the target and the image
//! commands.

use super::{Target, report, select, stroke, target};
use crate::PhotocraftApp;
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
use photocraft_doc::{Layer, LayerId};
use serde_json::{Value, json};
use std::ops::RangeInclusive;

/// The range of W and H, in pixels.
const SIZE: RangeInclusive<f64> = 1.0..=299_999.0;
/// The range of X and Y, in pixels.
const OFFSET: RangeInclusive<f64> = -299_999.0..=299_999.0;

/// A glyph-labelled pixel field whose scrubbing label edits the value. Returns the landed value and its change. A typed
/// value outside `range` is clamped with the range alert; text that is no number keeps the value with the invalid entry alert (#31345).
fn field(
    app: &mut PhotocraftApp,
    ui: &mut Ui,
    [glyph, name, tip]: [&'static str; 3],
    value: f64,
    range: &RangeInclusive<f64>,
    key: &str,
) -> Option<(f64, stroke::Change)> {
    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(glyph))).scrub(true);
    let (events, out_of_range, invalid) = Field::new(name)
        .side(side)
        .show(ui, |ui, _| {
            let number = NumberField::new(name, Bind::given(Some(value))).range(range.clone()).unit_kind(UnitKind::Pixels).invalid_entries().tooltip(tip);
            let out = number.show(ui);
            (out.edit.events, out.out_of_range, out.invalid_entry)
        })
        .inner
        .unwrap_or_default();
    if let Some(alert) = out_of_range {
        crate::option_cells::range_alert(app, ui, &alert);
    }
    if let Some(alert) = invalid {
        crate::option_cells::invalid_entry_alert(app, ui, &alert);
    }
    let (v, change) = stroke::land(key, &events)?;
    Some((v?, change))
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

    let mut geometry: Option<([f64; 4], stroke::Change)> = None;
    let mut stroke_change = None;
    let mut pick_stroke = false;
    let mut picked_target = None;
    let mut fit: Vec<&'static str> = Vec::new();

    Section::fixed(tl!("Frame")).enabled(!locked).show(ui, |ui, _| {
        FieldGroup::new(tl!("Frame")).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            let mut values = [w, h, x, y];
            let mut edited = None;
            Row::new().fill_width().show(ui, |ui, _| {
                for (i, glyph, name, tip, range, key) in [
                    (0, "W", tl!("Width"), tl!("Set the width of the frame"), &SIZE, "w"),
                    (1, "H", tl!("Height"), tl!("Set the height of the frame"), &SIZE, "h"),
                ] {
                    if let Some((v, ch)) = field(app, ui, [glyph, name, tip], values[i], range, &format!("frame:{}:{key}", id.0)) {
                        values[i] = v;
                        edited = Some(ch);
                    }
                }
            });
            Row::new().fill_width().show(ui, |ui, _| {
                for (i, glyph, tip, key) in
                    [(2, "X", tl!("Set the horizontal position of the frame"), "x"), (3, "Y", tl!("Set the vertical position of the frame"), "y")]
                {
                    if let Some((v, ch)) = field(app, ui, [glyph, glyph, tip], values[i], &OFFSET, &format!("frame:{}:{key}", id.0)) {
                        values[i] = v;
                        edited = Some(ch);
                    }
                }
            });
            if let Some(ch) = edited {
                geometry = Some((values, ch));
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

    if let Some(([nw, nh, nx, ny], ch)) = geometry
        && w > 0.
        && h > 0.
    {
        let r = app.run("layer.frame.set", json!({"layer":id.0,"transform":[a*nw/w,b*nw/w,c*nh/h,d*nh/h,nx,ny],"coalesce":ch.coalesce,"historyName":photocraft_engine::frame_cmds::EDIT_FRAME}));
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
}
