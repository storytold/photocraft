//! #26973: Contract steps carry the "Apply effect at canvas bounds" choice (`selectionModifyEffectAtCanvasBounds`) in both
//! directions of the action file mapping.

use super::*;
use crate::actions_cmds::ActionStep;

const CMD: &str = "select.modify.contract";
const KEY: &str = "selectionModifyEffectAtCanvasBounds";

/// An action file with one Contract event of 7 pixels, holding the choice when `at_bounds` is given.
fn recorded(at_bounds: Option<bool>) -> Vec<u8> {
    let mut d = desc("null").with("By  ", px(7.0));
    if let Some(on) = at_bounds {
        d = d.with(KEY, D::Boolean(on));
    }
    let item = AtnItem { event: AtnEvent::Code(*b"Cntc"), dictionary: b"Contract".to_vec(), descriptor: Some(d), ..Default::default() };
    let action = AtnAction { name: UnicodeString::new_nul("A"), items: vec![item], ..Default::default() };
    atn::write(&AtnFile { name: UnicodeString::new_nul("Set"), actions: vec![action], ..Default::default() }).unwrap()
}

fn imported(bytes: &[u8]) -> Vec<ActionStep> {
    import(bytes).unwrap().actions.remove(0).steps
}

fn exported(params: Value) -> Vec<u8> {
    let action = Action { name: "A".into(), steps: vec![ActionStep::new(CMD, params)], ..Default::default() };
    export("Set", &[&action], &[], false).unwrap().0
}

/// What the file's event holds for the choice, and its distance in pixels.
fn event(bytes: &[u8]) -> (Option<bool>, Option<f64>) {
    let d = atn::parse(bytes).unwrap().actions.remove(0).items.remove(0).descriptor.unwrap();
    (get_bool(&d, KEY), get_num(&d, "By  "))
}

#[test]
fn an_imported_contract_step_keeps_the_canvas_bounds_choice() {
    for on in [true, false] {
        assert_eq!(imported(&recorded(Some(on))), vec![ActionStep::new(CMD, json!({"radius": 7, "applyAtCanvasBounds": on}))]);
    }
}

#[test]
fn an_exported_contract_step_writes_the_choice_and_comes_back_with_its_distance() {
    for on in [true, false] {
        let params = json!({"radius": 7, "applyAtCanvasBounds": on});
        let bytes = exported(params.clone());
        assert_eq!(event(&bytes), (Some(on), Some(7.0)));
        assert_eq!(imported(&bytes), vec![ActionStep::new(CMD, params)]);
    }
}

#[test]
fn a_contract_step_without_the_choice_stays_without_it() {
    let plain = json!({"radius": 7});
    assert_eq!(imported(&recorded(None)), vec![ActionStep::new(CMD, plain.clone())]);
    assert_eq!(event(&exported(plain)), (None, Some(7.0)));
}
