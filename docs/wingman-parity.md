# Wingman capability map — PhotoCraft

[Guide](wingman.md) · [Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

**Live references:** `@document`, `@selection`, `@layers`. Type a reference in the composer to include it in the request.

| Editor workflow | What Wingman can do | Relevant tools |
| --- | --- | --- |
| Layers and text | Inspect the active image, add a text layer and edit its contents. | `inspect_context`, `create_text_layer`, `edit_layer_text` |
| Masks and canvas | Create a clipping mask or crop the active canvas. | `create_clipping_mask`, `crop_canvas` |
| Painting and filters | Find the native stroke or filter, inspect its contract and apply it to the intended layer or mask. | `find_photo_command`, `read_photo_command`, `edit_photo_command` |
| Visual review | An image-capable agent can request the approved, scaled composite; other documents and the desktop are outside that preview. | Editor UI |

**Try it:** “Inspect the layer stack, add a text layer above the subject, and apply a clipping mask. Inspect the composite before the next edit.”

## Maintaining the contract

From this checkout, run `cargo test --locked -p photocraft-ui-egui --lib wingman`. The parity fixture compares this editor’s advertised tools with the command index and checks the documented access classifications as well as the native command IDs and their access levels. Update both when deliberately changing the contract. No provider, credentials, or sibling checkout is needed for the fixture.
