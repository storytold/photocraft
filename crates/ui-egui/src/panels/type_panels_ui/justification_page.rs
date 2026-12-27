//! The Justification page of Paragraph Style Options (#29173): the least, wanted and most word spacing, letter spacing
//! and glyph scaling of the style's paragraphs, and their auto leading, in whole percent.
//!
//! [`show`] draws the fields over a resolved paragraph style and answers what a pass changed, so the Justification
//! dialog of a layer's paragraphs (#29164) can stand on the same rows.

use craft::behavior::{ColumnWidth, NumberCodec};
use craft::ui::contract::{Bind, FieldLabelRole, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft::ui::display::{Divider, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::Grid;
use craft::ui::runtime::env::{Env, Label, with_env};
use craft::ui::text::{NumberEnter, NumberField, RangeAlert};
use photocraft_doc::text::{ParagraphStyle, SpacingRange};
use serde_json::{Map, Value, json};

const AUTO_LEADING_LIMITS: [f64; 2] = [0.0, 500.0];

/// One spacing of the grid.
struct Spacing {
    /// The key of the style commands it sets.
    key: &'static str,
    label: fn() -> &'static str,
    /// The tooltips of the minimum, desired and maximum.
    tips: [fn() -> &'static str; 3],
    limits: (f32, f32),
    get: fn(&ParagraphStyle) -> SpacingRange,
}

const SPACINGS: [Spacing; 3] = [
    Spacing {
        key: "wordSpacing",
        label: || tl!("Word Spacing:"),
        tips: [
            || tl!("Narrowest space between words, in percent of the font's own space"),
            || tl!("Preferred space between words, in percent of the font's own space"),
            || tl!("Widest space between words, in percent of the font's own space"),
        ],
        limits: SpacingRange::WORD_LIMITS,
        get: |p| p.word_spacing,
    },
    Spacing {
        key: "letterSpacing",
        label: || tl!("Letter Spacing:"),
        tips: [
            || tl!("Least extra space between letters, in percent of the font's own space"),
            || tl!("Preferred extra space between letters, in percent of the font's own space"),
            || tl!("Most extra space between letters, in percent of the font's own space"),
        ],
        limits: SpacingRange::LETTER_LIMITS,
        get: |p| p.letter_spacing,
    },
    Spacing {
        key: "glyphScaling",
        label: || tl!("Glyph Scaling:"),
        tips: [
            || tl!("Narrowest letters may be drawn, in percent of their own width"),
            || tl!("Preferred width of letters, in percent of their own width"),
            || tl!("Widest letters may be drawn, in percent of their own width"),
        ],
        limits: SpacingRange::GLYPH_LIMITS,
        get: |p| p.glyph_scaling,
    },
];

/// A share of 1 in whole percent, as the fields show it: a fraction a file holds stays in the style until its row or
/// field changes.
fn percent(share: f32) -> f64 {
    if share.is_finite() { (f64::from(share) * 100.0).round() } else { 0.0 }
}

impl Spacing {
    /// The limits in percent.
    fn limits(&self) -> [f64; 2] {
        [f64::from(self.limits.0) * 100.0, f64::from(self.limits.1) * 100.0]
    }

    /// The minimum, desired and maximum of `style` in percent, in order and inside the limits whatever a file says.
    fn percents(&self, style: &ParagraphStyle) -> [f64; 3] {
        let (range, [lo, hi]) = ((self.get)(style), self.limits());
        let minimum = percent(range.minimum).clamp(lo, hi);
        let maximum = percent(range.maximum).clamp(minimum, hi);
        [minimum, percent(range.desired).clamp(minimum, maximum), maximum]
    }

    /// The range the field in `column` takes now: the row's other fields narrow it.
    fn range(&self, [minimum, _, maximum]: [f64; 3], column: usize) -> [f64; 2] {
        let [lo, hi] = self.limits();
        match column {
            0 => [lo, maximum],
            1 => [minimum, maximum],
            _ => [minimum, hi],
        }
    }
}

/// `row` with `value` in `column`. Desired follows a minimum or maximum that passes it.
fn entered(mut row: [f64; 3], column: usize, value: f64) -> [f64; 3] {
    row[column] = value;
    row[1] = row[1].max(row[0]).min(row[2]);
    row
}

/// What a pass of the fields asks for.
#[derive(Default)]
pub(super) struct Output {
    /// The changed attributes, under the keys of `type.paragraphStyle.set`.
    pub(super) attrs: Map<String, Value>,
    /// A typed number the field held to its range.
    pub(super) out_of_range: Option<RangeAlert>,
    /// An emptied field, or a lone minus: the field keeps the value from before.
    pub(super) emptied: Option<RangeAlert>,
}

/// The whole number typed text stands for: the longest start of it that reads as a number or a sum, up to a unit
/// (`60px` is 60, `30+20` is 50). Text with no number in it is `current`, so the field keeps its value; a lone `-` is no
/// value.
fn read_typed(text: &str, current: f64, read: impl Fn(&str) -> Option<f64>) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() || text == "-" {
        return None;
    }
    let text: String = text.chars().take_while(|c| *c != '%' && !c.is_alphabetic()).take(64).collect();
    let ends = text.char_indices().map(|(at, c)| at + c.len_utf8()).rev();
    ends.filter_map(|end| read(text[..end].trim_end())).find(|v| v.is_finite()).map(f64::round).or(Some(current))
}

/// A pass of a [`percent_field`].
struct Typed {
    /// The whole percent it was changed to. An emptied field changes nothing.
    value: Option<f64>,
    /// A drag of its label began.
    began: bool,
    /// The change is a step of that drag, or its end.
    dragged: bool,
}

/// The percent field `name` over `value`.
fn percent_field(ui: &mut egui::Ui, out: &mut Output, name: String, tip: &'static str, value: f64, [lo, hi]: [f64; 2], scrubs: bool) -> Typed {
    let reader = Env::of(ui).units().reader(None);
    let codec = NumberCodec::new(reader.clone(), 0).parse_with(move |text| read_typed(text, value, |part| reader.read(part, Some(value)).ok()));
    let mut field = NumberField::new(name.clone(), Bind::given(Some(value)))
        .id_salt(name)
        .range(lo..=hi)
        .step(1.0)
        .codec(codec)
        .commit_decimals(0)
        .unit("%")
        .bar_steps()
        .applies_on_commit()
        .invalid_entries()
        .tooltip(tip);
    if scrubs {
        field = field.scrub_by_label();
    }
    let shown = field.show(ui);
    let whole = |mut alert: RangeAlert| {
        alert.whole = true;
        alert.decimals = 0..=0;
        alert
    };
    out.out_of_range = out.out_of_range.take().or(shown.out_of_range.clone().map(whole));
    out.emptied = out.emptied.take().or(shown.emptied.clone().or(shown.invalid_entry.clone()).map(whole));
    let events = &shown.edit.events;
    // A cancelled drag lands on the value it began with.
    let next = events.landed().copied().flatten().filter(|v| v.is_finite()).map(|v| v.round().clamp(lo, hi));
    Typed { value: next.filter(|next| *next != value), began: events.began(), dragged: events.last().is_some_and(|event| event.id().is_some()) }
}

/// The label column with Minimum, then Desired and Maximum.
const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content, ColumnWidth::Content];

/// The grid of spacings, a line, and auto leading under the Minimum column, all as `style` has them.
pub(super) fn show(ui: &mut egui::Ui, style: &ParagraphStyle) -> Output {
    // The Enter that ends an edit stays in its field, as on the pages of craft-libs' style options: it does not press OK.
    let enter = match Env::of(ui).get::<NumberEnter>() {
        NumberEnter::DefaultAction => NumberEnter::EndsEdit,
        apps => apps,
    };
    with_env(
        ui,
        |env| {
            env.values.set(enter);
        },
        |ui| rows(ui, style),
    )
}

fn rows(ui: &mut egui::Ui, style: &ParagraphStyle) -> Output {
    let mut out = Output::default();
    let columns = [tl!("Minimum"), tl!("Desired"), tl!("Maximum")];
    // A row's label belongs to its first field, which it scrubs; the field's own name adds the column.
    let labelled = |label: &'static str| Field::new(label).side(SideLabel::new().scrub(true).role(FieldLabelRole::Describes)).id_salt(label);
    FieldGroup::new(tl!("Justification")).show(ui, |ui, _| {
        Grid::new(COLUMNS).fit(GridFit::Fixed).id_salt("spacing").show(ui, |ui, _| {
            Field::new(Label::Empty).id_salt("columns").show(ui, |ui, _| Text::new(columns[0]).show(ui));
            Text::new(columns[1]).show(ui);
            Text::new(columns[2]).show(ui);
            for spacing in &SPACINGS {
                let label = (spacing.label)();
                let row = spacing.percents(style);
                let mut next = row;
                for column in 0..3 {
                    let name = format!("{label} {}", columns[column]);
                    let (tip, range) = ((spacing.tips[column])(), spacing.range(next, column));
                    let mut field = |ui: &mut egui::Ui| percent_field(ui, &mut out, name.clone(), tip, next[column], range, column == 0);
                    let typed = if column == 0 { labelled(label).show(ui, |ui, _| field(ui)).inner } else { Some(field(ui)) };
                    let Some(typed) = typed else { continue };
                    // A drag that comes back takes Desired back with it: every step starts from the Desired it began with.
                    let desired = egui::Id::new(("justification page: desired before the drag", spacing.key));
                    if typed.began {
                        ui.data_mut(|data| data.insert_temp(desired, next[1]));
                    }
                    if let Some(value) = typed.value {
                        if typed.dragged {
                            next[1] = ui.data(|data| data.get_temp(desired)).unwrap_or(next[1]);
                        }
                        next = entered(next, column, value);
                    }
                }
                if next != row {
                    let [minimum, desired, maximum] = next;
                    out.attrs.insert(spacing.key.to_owned(), json!({ "minimum": minimum, "desired": desired, "maximum": maximum }));
                }
            }
        });
        Divider::horizontal().show(ui);
        Grid::new(COLUMNS).fit(GridFit::Fixed).id_salt("leading").show(ui, |ui, _| {
            let label = tl!("Auto Leading:");
            let tip = tl!("Line spacing of text with automatic leading, in percent of the type size");
            // Not held to the limits: a file can hold more, and the field then shows that until a number is typed.
            let value = percent(style.auto_leading);
            let typed = labelled(label).show(ui, |ui, _| percent_field(ui, &mut out, label.to_owned(), tip, value, AUTO_LEADING_LIMITS, true));
            if let Some(value) = typed.inner.and_then(|typed| typed.value) {
                out.attrs.insert("autoLeading".to_owned(), json!(value));
            }
        });
    });
    out
}
