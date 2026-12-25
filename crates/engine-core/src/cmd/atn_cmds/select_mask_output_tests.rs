use super::*;

#[test]
fn select_and_mask_imports_new_outputs_but_exports_the_original_ids() {
    let event = EVENTS.iter().find(|e| e.name == "smartBrushWorkspace").unwrap();
    let read = |id| (event.from)(&desc("null").with("refineEdgeOutput", enm("refineEdgeOutput", id)));
    for (alias, canonical, output) in [
        ("selectionOutputToUserMask", "refineEdgeOutputUserMask", "layerMask"),
        ("selectionOutputToNewDocument", "refineEdgeOutputNewDocument", "newDocument"),
        ("selectionOutputToSelection", "refineEdgeOutputSelection", "selection"),
    ] {
        for id in [alias, canonical] {
            let Mapped::Steps(steps) = read(id) else { panic!("unsupported output {id}") };
            let [(command, params)] = steps.as_slice() else { panic!("expected one step for {id}") };
            assert_eq!(command, "select.refineEdge");
            assert_eq!(params["output"], output);
            let (_, saved) = event_and_descriptor(command, params).unwrap();
            assert_eq!(get_enum(&saved, "refineEdgeOutput").as_deref(), Some(canonical));
        }
    }
    assert!(matches!(read("unknownOutput"), Mapped::Unsupported { harmless: false }));
}
