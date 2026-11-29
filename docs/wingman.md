# Wingman

Enable **Show Wingman pane** in **Preferences → Interface**, then select **Wingman** in the desktop app’s top bar. Drag the pane’s left edge to resize it.

Use `@document`, `@layers` or `@selection` to attach live context. Wingman can inspect nested groups, select by layer ID, add text or solid fills, move layers, create masks, and adjust selected pixels. Layer lists run bottom to top. Rectangles use image pixels (`x, y, width, height`); layer opacity runs from 0 to 1, and type sizes are in points.

For example: “Find the ‘Labels’ group, create a type layer reading ‘Draft’ at (48, 72), set its opacity to 60%, and tell me its layer ID.”

Read-only access inspects the open document. In edit mode, changes use the same undo history as manual edits. With an image-capable model, an approved preview renders the composited image up to 1024 pixels on its longest edge; it never captures the desktop.

Open the configuration from the pane to choose an endpoint and model. `wingman.json` lives in this app’s settings directory, separate from other editors and Nightly profiles. See the [shared Wingman guide](../vendor/craft-wingman/README.md) for configuration, access modes and approvals.

In **Photo tools**, search for a menu command (for example `layer.layerMask`, `paint.stroke`, `curves`, or `gaussianBlur`). Wingman reads its native arguments before editing. It can build a layer stack, paint a pressure-sensitive stroke onto a mask, edit a vector path, add an adjustment layer and change blending and effects. Pixel and mask targets stay distinct; the normal editor handles undo and job completion. Other open documents, the system clipboard, external files and plugins are outside this command catalog.
