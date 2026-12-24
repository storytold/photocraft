//! #19566: with a selection, the marquee and lasso tools' right-click menu has no Distort or
//! Perspective row and lists Delete and Fill Selection right after the fills, inside the
//! selection and outside it.

use serde_json::json;

use super::tests::{app, open_here};
use super::{Tool, rows};

const MARQUEES_AND_LASSOS: [Tool; 7] =
    [Tool::RectMarquee, Tool::EllipseMarquee, Tool::SingleRowMarquee, Tool::SingleColumnMarquee, Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso];

#[test]
fn marquee_and_lasso_menus_drop_distort_and_list_delete_and_fill_after_the_fills() {
    for tool in MARQUEES_AND_LASSOS {
        for (place, at) in [("inside", [6.0, 6.0]), ("outside", [24.0, 24.0])] {
            let mut app = app();
            app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
            app.ui.tool = tool;
            assert!(open_here(&mut app, tool, at), "{tool:?} {place}: a menu opens");
            let ids: Vec<&str> = rows(app.ui.canvas_tool_menu.as_ref().unwrap()).iter().flatten().map(|(_, id)| *id).collect();
            let index = |id: &str| ids.iter().position(|row| *row == id).unwrap_or_else(|| panic!("{tool:?} {place}: no {id} in {ids:?}"));
            for id in ["edit.transform.distort", "edit.transform.perspective"] {
                assert!(!ids.contains(&id), "{tool:?} {place}: {id} is not in the menu");
            }
            let delete_and_fill = index("edit.deleteAndFillSelection");
            for fill in ["edit.fill", "edit.stroke", "edit.contentAwareFill"] {
                assert!(index(fill) < delete_and_fill, "{tool:?} {place}: Delete and Fill Selection comes after {fill}");
            }
            let ai_fill = index("edit.generativeFill");
            assert_eq!(ai_fill, index("edit.contentAwareFill") + 1, "{tool:?} {place}: AI Fill directly after Content-Aware Fill");
            assert_eq!(delete_and_fill, ai_fill + 1, "{tool:?} {place}: Delete and Fill Selection directly after AI Fill");
            assert!(index("select.transformSelection") < index("edit.fill"), "{tool:?} {place}: the fills follow Transform Selection");
        }
    }
}
