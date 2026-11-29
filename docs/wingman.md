# Wingman

[Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

Enable **Show Wingman pane** in **Preferences → Interface**, then select the labeled **Wingman** tile at the right of the top bar. Drag the pane’s left edge to resize it. On Home, chat and provider setup remain available; document tools and previews require a visible image.

Use `@document`, `@layers` or `@selection` to attach live context. Wingman can inspect nested groups, select by layer ID, add text or solid fills, move layers, create masks, and adjust selected pixels. Layer lists run bottom to top. Rectangles use image pixels (`x, y, width, height`); layer opacity runs from 0 to 1, and type sizes are in points.

For example: “Find the ‘Labels’ group, create a type layer reading ‘Draft’ at (48, 72), set its opacity to 60%, and tell me its layer ID.”

Read-only access inspects the open document. In edit mode, changes use the same undo history as manual edits. With an image-capable model, an approved preview renders the composited image up to 1024 pixels on its longest edge; it never captures the desktop.

Open the configuration from the pane to choose an endpoint and model. `wingman.json` lives in this app’s settings directory, separate from other editors and Nightly profiles.

In **Photo tools**, search for a menu command (for example `layer.layerMask`, `paint.stroke`, `curves`, or `gaussianBlur`). Wingman reads its native arguments before editing. It can build a layer stack, paint a pressure-sensitive stroke onto a mask, edit a vector path, add an adjustment layer and change blending and effects. Pixel and mask targets stay distinct; the normal editor handles undo and job completion. Other open documents, the system clipboard, external files and plugins are outside this command catalog.

## Connection and access

**Open JSON** opens this profile’s `wingman.json`. Configure a chat-completions endpoint, then reload the models or choose **Find models**. Chat only sends no tools. Read only allows inspections; Read / write adds document edits. Read / write / MCP also makes explicitly connected external tools available. **Ask every time** is the initial approval policy. External actions do not become document Undo steps.

Type `@` for this editor’s context choices or `/help` for references. Use the arrow keys to select a suggestion, Tab to accept it, or Escape to dismiss it. In the composer, Ctrl+O toggles tool detail and Ctrl+T toggles reasoning. Use `/compact` to summarize earlier exchanges. **New chat** archives the current conversation for this session.
