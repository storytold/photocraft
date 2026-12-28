//! The Frame section of Properties: size and position of the container, its stroke, the target and the image
//! commands.

use super::{Target, report, select, stroke, target};
use crate::PhotocraftApp;
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, GlyphLabel, LabelKind, LabelScheme, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft::ui::display::Divider;
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::runtime::env::UnitKind;
use craft::ui::sections::Section;
use craft::ui::text::NumberField;
use egui::Ui;
use photocraft_doc::Layer;
use serde_json::json;
use std::ops::RangeInclusive;

/// The range of W and H, in pixels.
const SIZE: RangeInclusive<f64> = 1.0..=300_000.0;
/// The range of X and Y, in pixels.
const OFFSET: RangeInclusive<f64> = -300_000.0..=300_000.0;

/// A glyph-labelled pixel field whose scrubbing label edits the value. Returns the landed value and its change.
fn field(
    ui: &mut Ui,
    glyph: &'static str,
    name: &'static str,
    tip: &'static str,
    value: f64,
    range: &RangeInclusive<f64>,
    key: &str,
) -> Option<(f64, stroke::Change)> {
    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text(glyph))).scrub(true);
    let events = Field::new(name)
        .side(side)
        .show(ui, |ui, _| NumberField::new(name, Bind::given(Some(value))).range(range.clone()).unit_kind(UnitKind::Pixels).tooltip(tip).show(ui).edit.events)
        .inner
        .unwrap_or_default();
    let (v, change) = stroke::land(key, &events)?;
    Some((v?, change))
}

/// Limit the shared scale first. A product can still round just past either endpoint.
pub(super) fn linked_size(w: f64, h: f64, scale: f64) -> [f64; 2] {
    let scale = scale.clamp(SIZE.start() / w.min(h), SIZE.end() / w.max(h));
    [w, h].map(|side| (side * scale).clamp(*SIZE.start(), *SIZE.end()))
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
    let mut import = false;
    let mut fit: Vec<&'static str> = Vec::new();

    Section::fixed(tl!("Frame")).enabled(!locked).show(ui, |ui, _| {
        FieldGroup::new(tl!("Frame")).labels(LabelScheme::Inspector).show(ui, |ui, _| {
            let mut values = [w, h, x, y];
            let mut edited = None;
            Row::new().fill_width().show(ui, |ui, _| {
                let link = egui::Id::unique("frame.properties.link_dimensions");
                let mut linked = ui.ctx().data(|data| data.get_temp(link)).unwrap_or(false);
                for (i, glyph, name, tip, range, key) in [
                    (0, "W", tl!("Width"), tl!("Set the width of the frame"), &SIZE, "w"),
                    (1, "H", tl!("Height"), tl!("Set the height of the frame"), &SIZE, "h"),
                ] {
                    if i == 1 {
                        let label = tl!("Constrain proportions");
                        craft::ui::buttons::ToggleButton::new(label.to_owned(), Bind::bound(&mut linked))
                            .icon(craft::behavior::IconId::new("link"))
                            .icon_only()
                            .tooltip(label)
                            .show(ui);
                        ui.ctx().data_mut(|data| data.insert_temp(link, linked));
                    }
                    if let Some((v, ch)) = field(ui, glyph, name, tip, values[i], range, &format!("frame:{}:{key}", id.0)) {
                        if linked && SIZE.contains(&w) && SIZE.contains(&h) {
                            let [width, height] = linked_size(w, h, v / values[i]);
                            values[0] = width;
                            values[1] = height;
                        } else {
                            values[i] = v;
                        }
                        edited = Some(ch);
                    }
                }
            });
            Row::new().fill_width().show(ui, |ui, _| {
                for (i, glyph, tip, key) in
                    [(2, "X", tl!("Set the horizontal position of the frame"), "x"), (3, "Y", tl!("Set the vertical position of the frame"), "y")]
                {
                    if let Some((v, ch)) = field(ui, glyph, glyph, tip, values[i], &OFFSET, &format!("frame:{}:{key}", id.0)) {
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
            import |= Button::new(if filled { tl!("Replace Image…") } else { tl!("Import Image…") }).show(ui).clicks > 0;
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
        let r = app.run("layer.frame.set", json!({"layer":id.0,"transform":[a*nw/w,b*nw/w,c*nh/h,d*nh/h,nx,ny],"coalesce":ch.coalesce}));
        report(app, r);
    }
    if let Some(ch) = stroke_change {
        let r = app.run("layer.frame.set", json!({"layer":id.0,"stroke":stroke::param(&stroke_value),"coalesce":ch.coalesce}));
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
    if import {
        select(app, id, Target::Frame);
        let ctx = ui.ctx().clone();
        let r = crate::menus::invoke(app, &ctx, "file.placeEmbedded", json!({}));
        report(app, r);
    }
    for mode in fit {
        let r = app.run("layer.frame.fit", json!({"layer":id.0,"mode":mode}));
        report(app, r);
    }
}
