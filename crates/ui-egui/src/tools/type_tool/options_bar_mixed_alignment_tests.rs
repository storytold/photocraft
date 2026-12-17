//! #25366: the Type bar shows the bottommost selected type layer's alignment.

use egui::accesskit::Toggled;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{
    LayerId,
    text::{CharStyle, TextAlign},
};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

pub(crate) fn fixture() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = super::super::vertical_align_buttons_tests::new_app(Tool::Type);
    let ids = std::array::from_fn(|i| {
        let orientation = if i == 2 { "vertical" } else { "horizontal" };
        let made = app.run("type.create", json!({"text": "Abc", "font": "Inter", "size": 24, "x": 40 + i * 90, "y": 80, "orientation": orientation})).unwrap();
        let id = LayerId(made["layer"].as_u64().unwrap());
        let (align, caps, on, aa) = match i {
            0 => ("left", "normal", false, "strong"),
            1 => ("center", "allCaps", true, "crisp"),
            _ => ("right", "normal", false, "strong"),
        };
        app.run("type.setStyle", json!({"layer": id.0, "align": align, "caps": caps, "fauxBold": on, "fauxItalic": on, "underline": on})).unwrap();
        app.run(&format!("type.antiAlias.{aa}"), json!({"layer": id.0})).unwrap();
        id
    });
    (app, ids)
}

pub(crate) fn select(app: &mut PhotocraftApp, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

pub(crate) fn character(app: &PhotocraftApp, id: LayerId) -> CharStyle {
    let st = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("type layer") };
    t.char_runs()[0].style.clone()
}

fn assert_lit(h: &egui_kittest::Harness<'static, Box<PhotocraftApp>>, label: &str) {
    assert_eq!(h.get_by_label(label).accesskit_node().toggled(), Some(Toggled::True));
}

#[test]
fn alignment_uses_stack_order_and_applies_one_paragraph_step() {
    for (order, label) in [(vec![1, 2], "Center text"), (vec![2, 1], "Center text"), (vec![2, 1, 0], "Left align text"), (vec![0, 2, 1], "Left align text")] {
        let (mut app, ids) = fixture();
        select(&mut app, &order.iter().map(|&i| ids[i]).collect::<Vec<_>>());
        let before = app.session.active().unwrap().history.past_len();
        let mut h = super::super::vertical_align_buttons_tests::bar(app);
        // The active layer can be vertical; choose the button for the shown orientation.
        let vertical = h.query_by_label("Center text vertically").is_some();
        let shown = if vertical { if label == "Center text" { "Center text vertically" } else { "Align text to the top" } } else { label };
        assert_lit(&h, shown);
        let click = if vertical { "Align text to the bottom" } else { "Right align text" };
        h.get_by_label(click).click();
        h.run_steps(3);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.history.past_len(), before + 1);
        assert_eq!(st.history.entries().last().map(String::as_str), Some("Set Paragraph Style"));
        for &i in &order {
            let align = super::super::vertical_align_buttons_tests::align_of(h.state(), ids[i]);
            assert_eq!(align, TextAlign::Right);
        }
    }
}

#[test]
fn horizontal_paragraphs_show_the_bottommost_alignment() {
    for order in [vec![2, 1], vec![1, 2], vec![2, 1, 0], vec![0, 2, 1], vec![2]] {
        let mut app = super::super::vertical_align_buttons_tests::new_app(Tool::Type);
        let ids: [LayerId; 3] = std::array::from_fn(|i| {
            let params = if i == 2 {
                json!({"text": "Paragraph", "box": [40 + i * 180, 80, 160, 100]})
            } else {
                json!({"text": "Paragraph", "x": 40 + i * 180, "y": 80})
            };
            let made = app.run("type.create", params).unwrap();
            let id = LayerId(made["layer"].as_u64().unwrap());
            let align = ["left", "center", "right"][i];
            app.run("type.setStyle", json!({"layer": id.0, "align": align})).unwrap();
            id
        });
        select(&mut app, &order.iter().map(|&i| ids[i]).collect::<Vec<_>>());
        let before = app.session.active().unwrap().history.past_len();
        let mut h = super::super::vertical_align_buttons_tests::bar(app);
        let bottom = *order.iter().min().unwrap();
        assert_lit(&h, ["Left align text", "Center text", "Right align text"][bottom]);
        let click = if bottom == 2 { "Center text" } else { "Right align text" };
        h.get_by_label(click).click();
        h.run_steps(3);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.history.past_len(), before + 1);
        assert_eq!(st.history.entries().last().map(String::as_str), Some("Set Paragraph Style"));
        for &i in &order {
            let expected = if bottom == 2 { TextAlign::Center } else { TextAlign::Right };
            assert_eq!(super::super::vertical_align_buttons_tests::align_of(h.state(), ids[i]), expected);
        }
    }
}
