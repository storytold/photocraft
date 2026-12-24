//! Warp Text's Style menu (#3656): an icon beside each style, drawn from the style's own warp, and the styles in the
//! reference application's groups: None ― Arc · Arc Lower · Arc Upper ― Arch · Bulge · Shell Lower · Shell Upper ―
//! Flag · Wave · Fish · Rise ― Fisheye · Inflate · Squeeze · Twist. Transform Warp's menu shares the icons and groups
//! (#29007).

use craft::ui::contract::MemoProps;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamKind};
use craft::ui::primitives::{Glyph, IconSpec};
use craft::ui::runtime::env::Label;
use craft::ui::style::UiTokens;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};
use photocraft_geom::warp::{StyleWarp, WarpStyle};

use crate::PhotocraftApp;

pub(super) const COMMAND: &str = "type.warpText";
pub(super) const KEY: &str = "style";
const UNUSED_BY_CYLINDER: [&str; 4] = ["orientation", "bend", "horizontalDistortion", "verticalDistortion"];

/// Picking None puts the other values back to their defaults, so the next style starts from them; one style to
/// another keeps them (#32426).
fn none_resets_values(fields: &mut DialogFields) {
    if fields.text(KEY) != Some("none") {
        return;
    }
    fields.set("orientation", "horizontal");
    fields.set("bend", 50.0);
    fields.set("horizontalDistortion", 0.0);
    fields.set("verticalDistortion", 0.0);
}

/// The style each group of the menu starts with, after None. Cylinder is listed only for a layer that has one.
const GROUP_STARTS: [WarpStyle; 5] = [WarpStyle::Arc, WarpStyle::Arch, WarpStyle::Flag, WarpStyle::Fisheye, WarpStyle::Cylinder];

/// The icon of one style: a 3 × 3 grid over a unit box, warped by the style at its default Bend (None: the
/// untouched grid). Our own art.
#[derive(MemoProps)]
pub(super) struct StyleGlyph(#[memo_props(hash = "a field-less enum: its derived Hash is its variant")] WarpStyle);

/// One glyph per style the menus list, so an option's icon can borrow it for the whole run. Custom has none.
static GLYPHS: [StyleGlyph; 17] = [
    StyleGlyph(WarpStyle::None),
    StyleGlyph(WarpStyle::Arc),
    StyleGlyph(WarpStyle::ArcLower),
    StyleGlyph(WarpStyle::ArcUpper),
    StyleGlyph(WarpStyle::Arch),
    StyleGlyph(WarpStyle::Bulge),
    StyleGlyph(WarpStyle::ShellLower),
    StyleGlyph(WarpStyle::ShellUpper),
    StyleGlyph(WarpStyle::Flag),
    StyleGlyph(WarpStyle::Wave),
    StyleGlyph(WarpStyle::Fish),
    StyleGlyph(WarpStyle::Rise),
    StyleGlyph(WarpStyle::Fisheye),
    StyleGlyph(WarpStyle::Inflate),
    StyleGlyph(WarpStyle::Squeeze),
    StyleGlyph(WarpStyle::Twist),
    StyleGlyph(WarpStyle::Cylinder),
];

/// The icon of `style`; Custom, whose shape is the user's, has none.
pub(crate) fn style_icon(style: WarpStyle) -> Option<IconSpec<'static>> {
    GLYPHS.iter().find(|g| g.0 == style).map(|glyph| IconSpec::glyph(glyph))
}

/// Whether `style` starts a group of Transform Warp's menu: the groups of Warp Text's, then Cylinder on its own.
pub(crate) fn starts_transform_group(style: WarpStyle) -> bool {
    GROUP_STARTS.contains(&style) || style == WarpStyle::Cylinder
}

/// The Cylinder icon's values over the unit box (left, bottom, right, top, both arcs' depths, wrap): arcs shallow enough
/// to read as a can at icon size, and a wrap that leaves the grid's sides on its silhouettes.
const CYLINDER: [f64; 7] = [0.0, 1.0, 0.8, 0.0, 0.3, 0.3, 0.5];

/// Lines across and down the icon's grid, and the points along each.
const CELLS: usize = 3;
const STEPS: usize = 12;

impl StyleGlyph {
    /// The warped grid's lines in unit coordinates.
    fn lines(&self) -> Vec<Vec<(f64, f64)>> {
        let unit = [0.0, 0.0, 1.0, 1.0];
        // Prepared once for the whole icon; None (no preset) leaves every point where it is.
        let warp = StyleWarp::new(self.0, 50.0, 0.0, 0.0, false, unit);
        let cylinder = (self.0 == WarpStyle::Cylinder).then(|| photocraft_geom::warp::Warp::cylinder(&CYLINDER, unit)).flatten();
        let map = |x: f64, y: f64| match (&cylinder, &warp) {
            (Some(cylinder), _) => cylinder.map(x, y),
            (None, Some(warp)) => warp.apply(x, y),
            (None, None) => (x, y),
        };
        let line = |fixed: f64, across: bool| -> Vec<(f64, f64)> {
            (0..=STEPS)
                .map(|k| {
                    let t = k as f64 / STEPS as f64;
                    if across { map(t, fixed) } else { map(fixed, t) }
                })
                .filter(|(x, y)| x.is_finite() && y.is_finite())
                .collect()
        };
        let mut lines: Vec<_> = (0..=CELLS).flat_map(|i| [line(i as f64 / CELLS as f64, true), line(i as f64 / CELLS as f64, false)]).collect();
        if cylinder.is_some() {
            // The far half of the top's rim, the near half mirrored over the top's axis at y 0.
            lines.push(line(0.0, true).into_iter().map(|(x, y)| (x, -y)).collect());
        }
        lines
    }
}

/// A warp's shape has no reading direction: the icons never mirror.
impl Glyph for StyleGlyph {
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let lines = self.lines();
        let (x0, y0, x1, y1) =
            lines.iter().flatten().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, &(x, y)| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)));
        if !(x1 > x0 && y1 > y0) {
            return;
        }
        // Fitted into the icon's box with the warp's aspect kept, centred.
        let scale = (f64::from(rect.width()) / (x1 - x0)).min(f64::from(rect.height()) / (y1 - y0));
        let (cx, cy) = (f64::from(rect.center().x), f64::from(rect.center().y));
        let at = |(x, y): (f64, f64)| Pos2::new((cx + scale * (x - (x0 + x1) / 2.0)) as f32, (cy + scale * (y - (y0 + y1) / 2.0)) as f32);
        let thin = tokens.stroke.thin;
        let stroke = Stroke::new(if thin.is_finite() { thin.max(0.0) } else { 1.0 }, color);
        for line in lines.into_iter().filter(|l| l.len() >= 2) {
            painter.add(Shape::line(line.into_iter().map(at).collect(), stroke));
        }
    }
}

/// Greys the rows a Cylinder doesn't use while it is the picked style: Warp Text only keeps the layer's own (#28577).
pub(super) fn cylinder_greying(params: Vec<Param>, fields: &DialogFields) -> Vec<Param> {
    if fields.text(KEY) != Some("cylinder") {
        return params;
    }
    params.into_iter().map(|p| if UNUSED_BY_CYLINDER.contains(&p.key.as_str()) { p.disabled() } else { p }).collect()
}

/// The Style row with an icon beside each option, a separator before each group and [`none_resets_values`]. Cylinder
/// is an option only for a layer that has one (#28577).
pub(super) fn style_row(app: &PhotocraftApp, mut p: Param) -> Param {
    let ParamKind::Choice { options, .. } = &mut p.kind else { return p };
    if crate::type_tool::target_text(app).and_then(|t| t.warp.as_ref()).is_some_and(photocraft_text::warp::is_cylinder) {
        options.push(("cylinder".to_owned(), Label::from(tl!("Cylinder").to_owned())));
    }
    let ids: Vec<String> = options.iter().map(|(id, _)| id.clone()).collect();
    for (index, id) in ids.iter().enumerate() {
        let Some(style) = WarpStyle::parse(id) else { continue };
        if let Some(icon) = style_icon(style) {
            p = p.option_icon(id.clone(), icon);
        }
        if GROUP_STARTS.contains(&style) {
            p = p.separated_at(index);
        }
    }
    p.on_change(none_resets_values)
}
