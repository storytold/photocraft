//! Rich Tooltips (#17389): resting on a toolbar tool shows a card with the tool's name, its shortcut as a key badge and
//! one line about what it does, in place of the text-only "<Tool> Tool (<key>)" label. Preferences › Notifications ›
//! Rich Tooltips turns the card on and off, and Enable quiet mode turns it off ([`Notifications::rich_tooltips_on`]).
//! With the card off the rail shows the plain label as before. Only the toolbar's buttons and their flyout rows show
//! the card; every other control keeps its plain tooltip. The card follows Rich Tooltips alone: it shows with
//! Tooltips off too (#17390).
//!
//! [`Notifications::rich_tooltips_on`]: photocraft_engine::prefs::Notifications::rich_tooltips_on

use std::hash::{Hash, Hasher};

use craft::ui::contract::{Gap, Pad, Show as _, ShowContainer as _};
use craft::ui::display::{Kbd, Text};
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::rails::ToolTips;
use craft::ui::style::{SurfaceKind, TypeRole};

use super::super::tool_commands::command_of;
use super::{PhotocraftApp, Tool};

/// Seconds the pointer rests on a tool before its card shows: longer than a plain tooltip waits, so no card shows while
/// the pointer only passes over the slots (#28434).
const DELAY: f64 = 1.2;

/// The toolbar's tool cards for one pass.
pub(super) struct ToolCards {
    /// Rich Tooltips is on and quiet mode is off.
    on: bool,
    /// Moves with the interface language and the keys, which a card shows.
    revision: u64,
}

impl ToolCards {
    /// The cards as `app`'s preferences ask for them.
    pub(super) fn new(app: &PhotocraftApp) -> Self {
        let on = app.session.prefs().notifications.rich_tooltips_on();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (crate::i18n::current().code(), app.session.prefs.catalog_rev()).hash(&mut hasher);
        ToolCards { on, revision: hasher.finish() }
    }
}

impl ToolTips<Tool> for ToolCards {
    fn has(&self, tool: &Tool) -> bool {
        self.on && card(*tool).is_some()
    }

    fn show(&self, tool: &Tool, ui: &mut egui::Ui) {
        let Some((name, about)) = card(*tool) else { return };
        Stack::new().surface(SurfaceKind::Popup).pad(Pad::Control).gap(Gap::Tight).show(ui, |ui, _| {
            Row::new().gap(Gap::Inline).align(RowAlign::Center).show(ui, |ui, _| {
                Text::new(name.to_owned()).role(TypeRole::BodyStrong).show(ui);
                // The key that selects the tool now, as the plain label shows it; a tool with no key shows none.
                Kbd::command(command_of(*tool)).keycap(true).show(ui);
            });
            Text::new(about.to_owned()).show(ui);
        });
    }

    fn independent_of_plain_tooltips(&self) -> bool {
        true
    }

    fn delay(&self) -> Option<f64> {
        Some(DELAY)
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}

/// The card of `tool`: its name in sentence case and one line about what it does, in the interface language. `None` for
/// the Edit Toolbar pseudo-tool, which keeps its plain label.
fn card(tool: Tool) -> Option<(&'static str, &'static str)> {
    Some(match tool {
        Tool::Move => (tl!("Move tool"), tl!("Drags layers and selected pixels to a new place.")),
        Tool::Artboard => (tl!("Artboard tool"), tl!("Adds, moves and resizes artboards.")),
        Tool::RectMarquee => (tl!("Rectangular Marquee tool"), tl!("Selects a rectangle; hold Shift for a square.")),
        Tool::EllipseMarquee => (tl!("Elliptical Marquee tool"), tl!("Selects an ellipse; hold Shift for a circle.")),
        Tool::SingleRowMarquee => (tl!("Single Row Marquee tool"), tl!("Selects one row of pixels across the image.")),
        Tool::SingleColumnMarquee => (tl!("Single Column Marquee tool"), tl!("Selects one column of pixels down the image.")),
        Tool::SelectionBrush => (tl!("Selection Brush tool"), tl!("Paints a selection on or off with a brush.")),
        Tool::Lasso => (tl!("Lasso tool"), tl!("Selects a freehand shape you draw.")),
        Tool::PolygonLasso => (tl!("Polygonal Lasso tool"), tl!("Selects a shape made of straight edges, one click per corner.")),
        Tool::MagneticLasso => (tl!("Magnetic Lasso tool"), tl!("Selects along the edges the pointer follows.")),
        Tool::ObjectSelection => (tl!("Object Selection tool"), tl!("Selects the object inside a box or lasso you draw.")),
        Tool::QuickSelection => (tl!("Quick Selection tool"), tl!("Grows a selection over similar areas as you paint.")),
        Tool::MagicWand => (tl!("Magic Wand tool"), tl!("Selects pixels of a similar color with one click.")),
        Tool::Crop => (tl!("Crop tool"), tl!("Trims or extends the canvas and can straighten it.")),
        Tool::PerspectiveCrop => (tl!("Perspective Crop tool"), tl!("Crops a four-cornered area and straightens its perspective.")),
        Tool::Slice => (tl!("Slice tool"), tl!("Cuts the image into slices for export.")),
        Tool::SliceSelect => (tl!("Slice Select tool"), tl!("Picks, moves and resizes slices.")),
        Tool::Frame => (tl!("Frame tool"), tl!("Draws a frame that holds and masks an image.")),
        Tool::Eyedropper => (tl!("Eyedropper tool"), tl!("Picks a color from the image as the foreground color.")),
        Tool::ColorSampler => (tl!("Color Sampler tool"), tl!("Places points whose color values the Info panel shows.")),
        Tool::Ruler => (tl!("Ruler tool"), tl!("Measures distances and angles in the image.")),
        Tool::Note => (tl!("Note tool"), tl!("Pins a text note to the image.")),
        Tool::Count => (tl!("Count tool"), tl!("Numbers the things you click on, to count them.")),
        Tool::SpotHealing => (tl!("Spot Healing Brush tool"), tl!("Paints out spots and blemishes from the area around them.")),
        Tool::Remove => (tl!("Remove tool"), tl!("Paints over an object to remove it and fill in what was behind.")),
        Tool::Healing => (tl!("Healing Brush tool"), tl!("Repairs an area with pixels from a source point you pick.")),
        Tool::Patch => (tl!("Patch tool"), tl!("Replaces a selected area with pixels from another area.")),
        Tool::ContentAwareMove => (tl!("Content-Aware Move tool"), tl!("Moves a selection and fills the hole it leaves.")),
        Tool::RedEye => (tl!("Red Eye tool"), tl!("Removes red eye from flash photos with a click.")),
        Tool::Brush => (tl!("Brush tool"), tl!("Paints strokes in the foreground color with the current brush.")),
        Tool::Pencil => (tl!("Pencil tool"), tl!("Paints hard-edged strokes with no smoothing.")),
        Tool::ColorReplacement => (tl!("Color Replacement tool"), tl!("Paints a new color over the colors under the brush.")),
        Tool::MixerBrush => (tl!("Mixer Brush tool"), tl!("Paints with wet color that blends with the image.")),
        Tool::CloneStamp => (tl!("Clone Stamp tool"), tl!("Paints a copy of the image from a source point you pick.")),
        Tool::PatternStamp => (tl!("Pattern Stamp tool"), tl!("Paints with a pattern.")),
        Tool::HistoryBrush => (tl!("History Brush tool"), tl!("Paints an earlier state of the image back in.")),
        Tool::ArtHistoryBrush => (tl!("Art History Brush tool"), tl!("Paints an earlier state back in with stylized strokes.")),
        Tool::Eraser => (tl!("Eraser tool"), tl!("Erases pixels to transparency or the background color.")),
        Tool::BackgroundEraser => (tl!("Background Eraser tool"), tl!("Erases the color under the brush center and keeps edges.")),
        Tool::MagicEraser => (tl!("Magic Eraser tool"), tl!("Erases pixels of a similar color with one click.")),
        Tool::Gradient => (tl!("Gradient tool"), tl!("Fills with a blend between colors along a line you drag.")),
        Tool::PaintBucket => (tl!("Paint Bucket tool"), tl!("Fills pixels of a similar color with the foreground color.")),
        Tool::OutlineFill => (tl!("Outline Fill tool"), tl!("Fills or strokes an outline you draw.")),
        Tool::Blur => (tl!("Blur tool"), tl!("Softens the area you paint over.")),
        Tool::Sharpen => (tl!("Sharpen tool"), tl!("Adds crispness to the area you paint over.")),
        Tool::Smudge => (tl!("Smudge tool"), tl!("Pushes color around like a finger in wet paint.")),
        Tool::AdjustmentBrush => (tl!("Adjustment Brush tool"), tl!("Paints an adjustment onto part of the image.")),
        Tool::Dodge => (tl!("Dodge tool"), tl!("Lightens the area you paint over.")),
        Tool::Burn => (tl!("Burn tool"), tl!("Darkens the area you paint over.")),
        Tool::Sponge => (tl!("Sponge tool"), tl!("Adds or removes color saturation where you paint.")),
        Tool::Pen => (tl!("Pen tool"), tl!("Draws paths and shapes from anchor points and curves.")),
        Tool::FreeformPen => (tl!("Freeform Pen tool"), tl!("Draws a path that follows the pointer.")),
        Tool::CurvaturePen => (tl!("Curvature Pen tool"), tl!("Draws smooth paths from the points you click.")),
        Tool::AddAnchorPoint => (tl!("Add Anchor Point tool"), tl!("Adds an anchor point to a path.")),
        Tool::DeleteAnchorPoint => (tl!("Delete Anchor Point tool"), tl!("Removes an anchor point from a path.")),
        Tool::ConvertPoint => (tl!("Convert Point tool"), tl!("Switches an anchor point between a corner and a curve.")),
        Tool::Type => (tl!("Horizontal Type tool"), tl!("Adds text that runs across the page.")),
        Tool::VerticalType => (tl!("Vertical Type tool"), tl!("Adds text that runs down the page.")),
        Tool::VerticalTypeMask => (tl!("Vertical Type Mask tool"), tl!("Makes a selection in the shape of vertical text.")),
        Tool::HorizontalTypeMask => (tl!("Horizontal Type Mask tool"), tl!("Makes a selection in the shape of horizontal text.")),
        Tool::PathSelection => (tl!("Path Selection tool"), tl!("Picks and moves whole paths and shapes.")),
        Tool::DirectSelection => (tl!("Direct Selection tool"), tl!("Picks and moves single anchor points and segments.")),
        Tool::Rectangle => (tl!("Rectangle tool"), tl!("Draws rectangles and rounded rectangles.")),
        Tool::EllipseShape => (tl!("Ellipse tool"), tl!("Draws ellipses and circles.")),
        Tool::Triangle => (tl!("Triangle tool"), tl!("Draws triangles.")),
        Tool::Polygon => (tl!("Polygon tool"), tl!("Draws shapes with as many sides as you set.")),
        Tool::Star => (tl!("Star tool"), tl!("Draws stars with as many points as you set.")),
        Tool::Line => (tl!("Line tool"), tl!("Draws straight lines and arrows.")),
        Tool::CustomShape => (tl!("Custom Shape tool"), tl!("Draws a shape from the shape library.")),
        Tool::Hand => (tl!("Hand tool"), tl!("Scrolls the view by dragging.")),
        Tool::RotateView => (tl!("Rotate View tool"), tl!("Turns the view without changing the image.")),
        Tool::Zoom => (tl!("Zoom tool"), tl!("Zooms the view in or out where you click.")),
        Tool::EditToolbar => return None,
    })
}
