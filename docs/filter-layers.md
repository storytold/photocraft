# Filter layers

A filter layer (Layer › New Filter Layer › <filter>, #11408) applies a filter to everything beneath
it in its stack without changing those layers' pixels, as an adjustment layer applies an
adjustment. It is an ordinary row in the Layers panel: it has its own visibility, opacity, blend
mode, layer mask, label and locks, and it can be reordered, grouped and deleted like any layer.

## Making and editing one

- **Layer › New Filter Layer › <family> › <filter>** asks for the filter's parameters in the
  filter's own dialog, with the live preview, and adds the layer above the active one. A selection
  becomes the new layer's mask, as for a new adjustment layer. Filters without parameters (Blur,
  Sharpen, Find Edges, …) are added at once. Each item reads as the filter's name followed by
  "Layer" (Gaussian Blur Layer…): shortcut sets name a command by its label alone, so a key a set
  gives the filter still reaches the filter.
- Double-click the layer's thumbnail, or choose Layer › Layer Content Options… (the keyboard's way
  there), to reopen its filter's dialog on the layer's parameters. OK records one history step
  (`Modify <filter> Layer`); Cancel leaves the layer as it was. The dialog's preview renders at
  full resolution while the document holds a filter layer: a filter's sizes are in document pixels.
- A filter layer is never clipped: added or moved under a clipped layer, it goes above that
  clipping group instead, which keeps its base. The exception is Arrange with several layers
  selected, which keeps their order: a selected clipped layer above a selected filter layer is
  released, unless the selected layer right below it is of its clip group.
- Commands: `layer.newFilterLayer.<family>.<filter>` (the filter's `filter.*` id without
  `filter.`, with that filter's parameters, and `"path"` to mask it with a path as a new adjustment
  layer takes it) and `layer.setFilterLayer`
  (`{"layer": id, "params": {…}}`, which replaces the layer's parameters). `document.inspect`
  reports a filter layer's `filterLayer` (`command` and `params`). Each works from the CLI, the
  control channel and MCP.

## What it filters

The filter runs on the composite of the layers beneath the filter layer in its stack: inside a
group, the group's layers beneath it (a pass-through group that holds a filter layer renders
isolated, as a pass-through group below 100% Fill does); at the top level, the
document's layers beneath it. The result is mixed back by the layer's opacity, blend mode and mask, and held back by its channel
restrictions and Blend If (judged by the filter's result, as an adjustment layer's is). Where the
backdrop is transparent, a blend mode other than Normal shows the filter's result as it is, as a
pixel layer does over nothing.
Unlike an adjustment, the filter changes coverage as well as colour: inside a group, a blur
softens the edges of the group's layers against what lies beneath the group.

The filters offered are those whose reach is a bounded margin around each pixel: Blur, Blur More,
Gaussian Blur, Box Blur, Motion Blur, Surface Blur, Sharpen, Sharpen More, Sharpen Edges, Unsharp
Mask, Smart Sharpen, Add Noise, Despeckle, Median, Dust & Scratches, Mosaic, Emboss, Find Edges,
Solarize, High Pass, Minimum and Maximum. Filters that read the whole canvas (distortions, Radial
Blur, Average) or other files (Displace) are not offered yet.

## Rendering

The CPU compositor renders filter layers at 8, 16 and 32 bits per channel. A render tile
recomposites the layers beneath the filter layer over the tile grown by the filter's reach, so a
tiled render matches a whole-canvas one, up to four filter layers inside one another's input
(see the limits). A document with a visible filter layer composites on the
CPU (the GPU compositor reports it as unsupported and the CPU path takes over), and any edit of its
pixels redraws the whole canvas, since a filter spreads a change beneath it.

## Files

- `.pcraft` stores the filter layer with its filter and parameters. Builds from before filter
  layers can't open a file that holds one.
- PSD has no filter layer (a filter there belongs to one Smart Object), so a PSD or PSB save leaves
  filter layers out and lists a warning for each, the policy `docs/smart-filters.md` describes for
  live filters without a PSD mapping. Layers clipped to a filter layer are saved unclipped, with a
  warning. With Maximize Compatibility on, the file's composite image still shows the filtered
  result; with it off, PSD's placeholder composite is written instead, as for any document.
- OpenRaster has no filter layer either: the save leaves it out with a warning.
- Layer › Copy SVG leaves filter layers out too (SVG has none) and lists a warning for each; a
  group's size in the SVG is measured without them.

## Current limits

- A filter layer can't be clipped to the layer below it: Create Clipping Mask refuses it,
  and so does `layer.setProps` with `"clipped": true`.
- Layer effects and knockout on a filter layer are not applied.
- Each filter layer inside another's input composites the layers beneath it again for every
  tile, so the work doubles with each level. Past four levels (five or more filter layers stacked
  above one another's content) the deepest filters read only the stack's starting backdrop beyond
  a tile, and pixels within their reach of a tile edge can differ from a whole-canvas render.
- A filter layer's filter runs to the end once started: cancelling a render or export waits for
  it. A filter that fails makes a flat or Indexed Color export, a `.pcraft` full-composite save and
  the merged image of a PSD save (Maximize Compatibility on) fail with an error; other renders
  (the canvas, thumbnails) leave the backdrop unchanged without a message.
- Thumbnails and proxies of a document with a filter layer are rendered at full size, then reduced.
