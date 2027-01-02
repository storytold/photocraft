//! #23954: the brush HUD preview tint's alpha follows the brush opacity (faint at 5 %, opaque at
//! 100 %), except on the Color Replacement tool, which paints by Tolerance and keeps the full tint.

use serde_json::json;

use super::TINT_ALPHA;
use crate::PhotocraftApp;
use crate::state::Tool;

fn tint_alpha(app: &PhotocraftApp) -> u8 {
    super::options(app).tint.expect("the resize options carry a tint").0.a()
}

#[test]
fn the_tint_alpha_follows_the_brush_opacity() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = Tool::Brush;
    for (opacity, want) in [(0.5, TINT_ALPHA.div_ceil(2)), (0.05, 13)] {
        app.run("tools.setBrush", json!({"brush": {"opacity": opacity}})).unwrap();
        assert_eq!(tint_alpha(&app), want, "brush opacity {opacity}");
    }
    // No opacity of its own: the Color Replacement preview keeps the full tint.
    app.ui.tool = Tool::ColorReplacement;
    assert_eq!(tint_alpha(&app), TINT_ALPHA, "Color Replacement ignores the stored brush opacity");
}
