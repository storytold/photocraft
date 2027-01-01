# Editing selected colour channels

Shift-click colour rows in the Channels panel to add or remove them from the editing
set. While the Background is the active layer of an RGB or Lab document, Shift-click also
adds one alpha channel to the composite or to the selected colour channels, in either
order. On any other layer, and in other colour modes, the last clicked row is the target.
Selecting every colour channel returns to the composite. Selecting a channel shows it alone; Shift-clicking another
shows exactly the selected set. The eye controls can then change visibility without
changing the editing target. A subsequent row selection resets visibility to its set.

Partial sets work with the existing raster drawing tools (Brush, Pencil, erasers,
stamps, Mixer Brush, retouching tools, Bucket, Gradient and raster Fill/Stroke Path),
destructive adjustments, and the supported native raster filters. Erasing paints
the toolbox background colour into the selected components, preserving transparency.
Copy, Cut, Paste, Paste Into and Paste Outside carry the selected component planes.
With an alpha channel in the set, a Brush, Pencil or Eraser stroke also paints that
channel, in the same undo step. The alpha channel does not take the colours the swatches
show, nor a `color` the command names: it takes the pair kept for several targeted
channels, black over white. The live preview shows the colour channels; the alpha channel
follows on release. Every other command, and a `paint.stroke` with `fill`, edits the
colour channels only.
Each committed operation records one undo step. Live drawing previews protect the
same components as the committed edit.

Levels and Curves show a neutral combined entry (for example **RB**) followed by the
selected individual components. Colour adjustments that mix components and filters
retain the original native layer context,
including transparency textures, depth inputs and colour-valued settings, and restore
unselected encoded samples. The combined tone operation is applied to each selected
native plane; individual settings can refine those planes. Histograms use
the selected layer's native component values. CMYK channels display tone (the inverse
of stored ink); Lab chroma uses the native neutral encoding at each depth.

RGB, CMYK and Lab are exercised at 8-bit, 16-bit and 32-bit float depths. Unselected
encoded samples, including transparency and float NaN payloads, are preserved byte
for byte. Active pixel selections, including feathering, still constrain editing.

Move, Free Transform, rotate/flip presets and Warp also edit the selected set. One
box applies the same geometry to every selected native component, including partial
and feathered selections; the selection outline moves once and the edit has one Undo
step. Other encoded samples and layer transparency remain unchanged. Starting Free
Transform preserves all eyes and requires every selected component to be visible.
On 32-bit RGB and Grayscale documents, Free Transform uses Bilinear for all smooth
methods on a Quick Mask, just as it does on a saved channel or raster mask. The
transform box and `edit.transform` both honour Nearest Neighbor when selected.
An unlinked raster mask transforms independently. A targeted linked mask moves with its
layer and linked vector mask unless a pixel selection limits the edit to the mask. Multiple
selected layers keep their linked masks together. An isolated mask can start in the ordinary
composite or in its own gray or overlay view. In the composite, Free Transform shows
the moving mask in gray if an unlinked mask is disabled or its layer or group is hidden.
The same applies to a linked mask on a fill or adjustment layer. Enabling the mask or
showing the layer restores the live preview in the same box. Layer eyes and mask
enablement keep their usual history behavior while that box is open.
Warp on editable type changes the Warp Text style without baking it into linked masks.
A pixel selection or an unlinked mask still allows a mask-only Warp.
The complete target set stays locked until commit/cancel; every eye remains usable,
including hiding and revealing the selected components. Channel eye changes survive commit,
cancel and Undo. Eligible RGB previews cache one source and combine the selected
components in one GPU pass; different scalar sampling outlines retain the CPU oracle.
Move drags with a several-component pixel selection use the native CPU preview.
Their repaint bounds include the stationary transparency extent, so successive offsets
refresh colour changes there as well as the translated area. Their marching ants follow
the preview, snapping uses the selection frame without
snapping back to its starting outline, and Shift constrains movement to axes or 45° diagonals.
Full-resolution CPU transform previews use the canvas's crisp magnification; reduced
sources and renderer-limited uploads retain filtered magnification.
Move and Cmd/Ctrl-drag edit the selected samples in native colour components, saved alpha or
spot channels, Quick Mask, and raster layer masks, including linked masks. Alt/Option at the
start of the drag copies the patch into the same channel without cutting the source. The copy
can overlap the source and still samples the original patch. The selection outline follows the
destination and one Undo restores both the samples and the outline. Colour-channel copy drags
require a selection. Saved channels and Quick Mask can also move or copy their stored extent
without a separate selection. A shown Smart Filter mask keeps Move aimed at the whole object.
Crossing another document's tab does not turn a channel drag into a layer transfer.
For automation, `select.float` moves or copies the current selection on the targeted channels.
Repeated offsets use the same source. `select.drop` commits the accumulated move as one
history step, and Undo before drop cancels it. `layer.translate` applies a move immediately.
To copy samples in a saved channel or Quick Mask, use Alt/Option-drag or `select.float` with
`copy: true`. Free Transform a Copy is disabled while those samples float because it would copy layer pixels.
Show Transform Controls uses the same native channel frame as Free Transform, including
on Background samples, and other selected layers do not enlarge that frame. Implicit engine
Move commands honour viewed raster masks just as the UI does; explicit targets or an explicit
layer retain their precedence.
The engine and live Move preview share viewed-mask priority. The drag keeps its starting
receiver and cancels if the document, selection, or edit target changes before release.
Free Transform a Copy of an isolated raster mask duplicates its full host, even with a
pixel selection. Cancelling restores the original mask view and keeps current eyes.
A pixel selection permits native-set movement within Background samples while preserving
Background identity; pixel/all locks and whole-Background position locking still apply.
Transform → Again uses the active native colour frame even if other layer rows are
selected behind the Channels panel target, including an active Background.

Content-Aware Scale, Puppet/Perspective Warp, Free Transform
a Copy, and Transform Again on a Copy remain unavailable for partial sets. Camera Raw
requires the composite or one colour channel. HDR Toning requires the composite because it flattens
the document. Filters that generate transparency cannot edit
colour-only targets. Options that create a new layer, including Remove’s Create a new layer option, also
require the composite.
Rasterize a non-raster layer before editing its colour planes.
Vector path transforms and moving guides remain available. Channel-set geometry extends [#4648](https://github.com/storytold/photocraft/pull/4648).
The remaining scalar-target tone-dialog changes are tracked separately in
[#6864](https://github.com/storytold/photocraft/pull/6864).

## Automation

The UI uses the existing engine commands. Native component indices follow the
document colour mode: RGB 0–2, CMYK 0–3 and Lab 0–2.

```json
{"command":"channel.target","params":{"colors":[0,2]}}
{"command":"channel.target","params":{"channel":{"color":1},"extend":true}}
{"command":"image.adjustments.curves","params":{"target":{"colors":[0,2]},"points":[[0,0],[128,170],[255,255]]}}
```

`extend` toggles a colour row; from the composite it toggles that row out of the full
set. On the Background of an RGB or Lab document it also toggles one alpha channel, or the
composite while an alpha channel is targeted; the reply names that alpha channel as
`jointAlpha`. Spot channels, masks and Quick Mask cannot join a colour set. An explicit
`target` overrides the panel selection. Without it, applicable pixel commands follow
the selected set. The channels reply exposes `selectedColors` in addition to the
legacy primary `target`. Dialogs capture their target when opened; changing the panel
while a dialog is open does not redirect its operation.

## Validation and performance

`crates/engine/tests/multi_channel_editing.rs` covers the native mode/depth matrix,
selected-plane math, byte preservation, live/committed drawing, selections, clipboard,
explicit layer targets, HDR Curves, selected-default masks, missing destinations,
errors, undo and redo. UI tests cover the selected tone
choices, captured drawing targets and guide/path interaction. A real pointer regression
checks normal clicks, Shift-clicks and independent eye overrides across RGB, CMYK and Lab,
including visibility persistence through an edit and the return to composite selection.

The 2026-10-26 main refresh integrates egui 0.37, the rebuilt Histogram panel,
live Mixer Brush and smart-filter mask painting. Additional regressions cover
selected-component Mixer previews, captured targets, exact commit/replay and undo
across RGB/CMYK/Lab at all three depths, plus filter-mask Cut/Clear and dialog
capture. The Art History Brush joins the drawing preservation matrix. The fused
tone kernel is unchanged; the measurements below retain their original date.

The 2026-10-27 main refresh carries the same implementation and regressions into
the upstream command, dialog, canvas and tool modules. Public engine/UI facades
and control-protocol commands retain their existing names.

The release benchmark is `crates/engine/examples/multi_channel_bench.rs`. It uses a
6000 × 4000 synthetic RGB16 raster, one warmup and six measured repetitions per case,
with target modes interleaved. Document setup is outside the timed interval; command
execution, pixel edits and history commit are inside. Eraser is the ordinary Brush
eraser. Live-update cases time one 50-pixel extension after stroke creation. Timings
exclude display refresh and do not claim end-to-end stylus latency.
The observed maximum of six samples is reported as p95 in the raw output.

Run with `RAYON_NUM_THREADS=8 cargo +1.99.0 run --release -p photocraft-engine
--example multi_channel_bench -- --subset`. For the unchanged base, use the same
fixture, parameters and timing loop and omit
`--subset`. The base cannot execute the new partial-set target. Add `--region` for the
five imaging cases through a 16 × 16 pixel selection; selection setup stays outside
the timer. Use `--clipboard` for a separate one-pixel paste case: copy and selection
setup stay outside the timer, while pasting edits the existing target layer.

Measured on 2026-10-25 on an AMD Ryzen 7 9700X (8 cores / 16 threads), Rust 1.99.0,
release profile with thin LTO and eight Rayon workers. The three target modes are
interleaved within each run. Retained runs had no concurrent Rust compilation or
engine/UI tests; a process watcher discarded any interrupted measurement.

The previous implementation at `15bf0873ba03622e54189e668df20a1403e41d56` was rerun
using its retained release binary (verified by SHA-256), with the same fixture,
parameters and timing loop. The original pre-feature baseline at
`6719f1813e84e96129fc31676cc945d51be0e736` is also retained in the raw data.

| Case (milliseconds) | All channels | Red only | Red + Blue | RB before fusion | RB maximum |
|---|---:|---:|---:|---:|---:|
| Invert | 75.23 | 21.78 | 26.37 | 126.81 | 28.98 |
| Threshold | 94.93 | 24.07 | 29.77 | 174.85 | 31.03 |
| Levels (gamma 1.4) | 102.88 | 23.44 | 29.06 | 218.91 | 29.52 |
| Curves (one midpoint) | 91.62 | 22.68 | 28.81 | 173.50 | 32.86 |
| Gaussian Blur (radius 8) | 184.71 | 320.05 | 288.82 | 298.25 | 293.23 |
| Brush commit (120 px) | 4.61 | 7.04 | 6.55 | 6.59 | 6.64 |
| Eraser commit (120 px) | 4.36 | 7.05 | 6.49 | 6.63 | 6.58 |
| Live brush (50 px extension) | 0.33 | 1.69 | 1.41 | 1.50 | 1.44 |
| Live eraser (50 px extension) | 0.30 | 1.70 | 1.41 | 1.49 | 1.42 |

Timings are p50 except the final column, which is the observed maximum of six samples
(the legacy raw field is named `p95_ms`). R+B tone edits take 1.21–1.27× Red-only
and are 4.8–7.5× faster than the rerun before fusion. The composite uses its existing
generic full-colour adjustment path and is an interleaved control.

Scalar adjustments visit native tiles once for the complete selected set, cloning each
destination tile once and writing only the selected components. Large integer edits prepare
exact sample-code tables through the existing adjustment math once per distinct channel
record; fully selected pixels use encoded lookups. Float and small-selection edits use bounded
tile buffers to retain HDR formulas and avoid full-image channel extraction. A test-only copy
of the previous scalar path checks the mode/depth/selection/default matrix byte for byte.
Filters retain the original native context and restore unselected encoded samples
after filtering. These runs establish no new performance budget or readiness percentage.

| Case, 16 × 16 selection | RB p50 (ms) | RB maximum (ms) |
|---|---:|---:|
| Invert | 0.98 | 1.08 |
| Threshold | 0.98 | 1.08 |
| Levels (gamma 1.4) | 1.61 | 2.08 |
| Curves (one midpoint) | 1.15 | 1.19 |
| Gaussian Blur (radius 8) | 0.92 | 0.99 |

The small-selection cases use the same 24 MP layer. They measure bounded region work,
including the filter halo, with selection creation outside the timer.

The separate one-pixel Paste case measured **0.46 ms** for one channel
and **1.00 ms** for RB. Copy and selection setup are outside the timer;
the paste edits the existing 24 MP layer. Destination extraction is bounded to the paste.

The complete harness peak RSS was 650.0 MiB after fusion and 674.3 MiB
before fusion. These are process peaks across all three target modes, not per-operation
allocation measurements.

Raw samples: [original pre-feature base](benchmarks/multi-channel-editing/baseline.json),
[before-fusion rerun](benchmarks/multi-channel-editing/before-fused-rerun.json),
[candidate](benchmarks/multi-channel-editing/candidate.json),
[small selection](benchmarks/multi-channel-editing/candidate-region.json),
[one-pixel paste](benchmarks/multi-channel-editing/candidate-clipboard.json),
[environment and binary hashes](benchmarks/multi-channel-editing/environment.json).
The three `candidate*-before-fused-original.json` files preserve the original feature run.

Validation after the main merge and review fixes: 6,542 engine and UI tests passed
(38 ignored), including 58 focused engine regressions. Strict all-target Clippy,
formatting, layering, wasm, parity generation and the adversarial command panic hunt passed.
The complete `cargo xtask perf --quick` runner now finishes successfully after the main
merge; its report still lists unrelated, non-enforced budget overruns. Six further local
review/fix rounds followed the latest CodeRabbit review; the last found no actionable issues.
All visual captures were rendered offscreen and inspected.

The additional 24 MP RGB16 Liquify benchmark uses
`crates/ui-egui/examples/multi_channel_preview_bench.rs`, with eight Rayon workers and
no concurrent builds, tests or performance scenarios. It measures field deformation plus
the dirty CPU proxy render; GPU uploads/presentation are excluded. One warmup and six
measured updates use interleaved target modes. The field's nonzero displacement is checked.

| Liquify, 120 px brush | All channels | Red only | Red + Blue |
|---|---:|---:|---:|
| Preview update p50 | 0.111 ms | 0.345 ms | 0.447 ms |
| Maximum of six updates | 0.120 ms | 0.360 ms | 0.461 ms |
| Open workspace, one setup measurement | 22.6 ms | 246.6 ms | 317.7 ms |

Opening a component workspace builds its native proxy once. Open timings are sequential
single observations, not medians; setup is excluded from update timings. The whole process,
including all three workspaces, peaked at 380.5 MiB RSS. [Raw samples](benchmarks/multi-channel-editing/liquify-preview.json)
and [source/binary hashes](benchmarks/multi-channel-editing/environment.json) are retained.


## Visual evidence

The images below use an original synthetic gradient, rendered offscreen without
opening a window. Their JSON scripts are adjacent to the images. Reproduce them with
`cargo run -p photocraft-ui-egui --example snapshot -- --safe-gpu --size 1440x900
--scale 1 --out <image.png> --script "$(cat <script.json>)"`; add `--click-at 720,242`
for the Curves dropdown capture.

![Red and Blue selected; neutral combined Curves entry](images/multi-channel-editing/curves.png)

![Combined and individual Curves choices](images/multi-channel-editing/curves-choices.png)

![Combined Levels entry and native subset histogram](images/multi-channel-editing/levels.png)

![Drawing changes Red and Blue; Green stays untouched, and Remove keeps colour-only edits on the current layer](images/multi-channel-editing/drawing.png)

### Public-domain image captures

These captures use Hokusai’s *The Great Wave off Kanagawa*, c. 1830–1832, a public-domain
work reproduced by the Metropolitan Museum and distributed through
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Tsunami_by_hokusai_19th_century.jpg).
The unchanged source image, public-domain notice and scripts are adjacent to the captures.
These captures show the default visibility: only the selected R+B, CMY or a+b
components are visible. The remaining component eyes are off. The open Curves dropdown
shows the neutral combined entry and only its selected component choices.

Reproduce with the snapshot command above, adding `--open docs/images/multi-channel-editing/great-wave.jpg`
and using `rgb-script.json`, `cmyk-script.json` or `lab-script.json`. For the dropdown, add
`--click-at 700,243` for RGB or `--click-at 695,226` for CMYK/Lab.

![RGB: Red and Blue selected, Green protected](images/multi-channel-editing/rgb.png)

![CMYK: Cyan, Magenta and Yellow selected, Black protected](images/multi-channel-editing/cmyk.png)

![Lab: a and b selected, Lightness protected](images/multi-channel-editing/lab.png)

### CodeRabbit findings

The initial review’s Last Filter non-object parameter panic and first single-channel live
retouch-preview restriction issues are fixed, with regression tests. The proposed extra CMYK
clipboard inversion is unnecessary: destination extraction and scatter already convert
between tone and ink. Tests cover implicit/explicit singleton copying into explicit targets
and normal/Paste Into/Paste Outside paths at 8/16/32-bit depths without adding an inversion.

The post-merge review identified missing Copy/Cut parameter documentation; both commands
now describe explicit colour targets and layer ids/names. Auditing that contract also found
that Copy ignored an explicit layer with an implicit single-component target. Copy now
resolves that layer just as Cut does, with a regression that failed before the correction.

The proposed Lab histogram index change is unnecessary: `HistSource::Colors` reserves
slot 0 for the combined selection and stores native components at `k + 1`, including Lab.
Ordinary Lab histograms instead use slots 0–2 for L/a/b. The histogram accessor returns
empty bins for an unavailable slot, rather than panicking. New tests use actual native
subset histograms for components `[0, 2]`, render every choice in both editors, and check
Levels Auto against those bins in RGB/CMYK/Lab at 8/16/32-bit depths.

The next local review found that viewing a layer mask after selecting colour channels
could still send canvas strokes to those colours. Mask view now takes priority in canvas
painting, implicit engine commands and captured tone-dialog targets. Regressions cover
live previews and commits plus adjustments/filters at all depths, while explicit native
targets can still override the viewed mask. Selecting colour rows again leaves mask view
and restores their editing target and visibility.

A further review caught mask Cut/Clear falling back to layer pixels, dialog capture retaining
the old colour set over a viewed mask, and Desaturate dropping explicit target parameters.
Cut/Clear now copy/fill only the selected mask samples, respecting locks and feathering.
Adjustment/filter dialogs preserve their captured mask through preview, confirmation and
Curves Reset, and Desaturate forwards its target and layer parameters. Tests cover pixel and
clipboard preservation, undo/redo, refused edits and changed panel selections.
Move/Free Transform still work on the viewed unlinked mask when colour rows remain selected
behind it; native colour subsets retain their geometry restriction. Curves canvas-point
gestures also honour the captured scalar target after the panel selection changes.

The named-destination visibility guard now resolves layer names just as painting does.
Filter Gallery, Liquify and Adaptive Wide Angle capture the native colour target, preserve
unselected components and alpha in their specialized previews, and retain the target for OK.
Liquify samples only the dirty proxy or detail viewport, with a native proxy built once.
These full-window workspaces require layer pixels or native colour channels; masks, saved
channels and Quick Mask remain available through ordinary filter commands/dialogs.
Geometric writeback retains the original alpha layout, copying selected native bytes even
when the warp produces an alpha-bearing surface. Changed defaults materialize only within
the supplied document/preview extent, under the same bounded-pixel limit.

The public-domain Filter Gallery comparison uses R+B with Green manually made visible.
The original preview filters Green too; the corrected preview retains its original detail.
The [capture script](images/multi-channel-editing/gallery-channel-preview-script.json)
records that explicit visibility override.

![Before: Cutout also changes Green](images/multi-channel-editing/gallery-channel-preview-before.png)

![After: Cutout preserves unselected Green](images/multi-channel-editing/gallery-channel-preview-after.png)

The same synthetic gradient and [pointer script](images/multi-channel-editing/mask-view-script.json)
show the correction: before, the mask stays white while the stroke changes the layer;
after, the stroke paints the mask while the layer's gradient stays intact.

![Before: the displayed mask stays white](images/multi-channel-editing/mask-view-before.png)

![After: the displayed mask receives the stroke](images/multi-channel-editing/mask-view-after.png)

## 2026-11-01: channel-set geometry

The transform branch extends #9274's colour sets to Move, Free Transform, rotate/flip
and Warp. Native component planes share one geometry and the original selection;
the selection outline and history are committed once. Aggregate captured colour
source buffers are capped at 512 MiB including tile padding, in addition to the
100 MP logical / 128 Mi-pixel padded working-area limits. Extreme aspect ratios
are rejected before materialization. Eligible RGB previews sample all selected components in one cached GPU pass.
Different scalar source outlines and other unsupported GPU cases retain CPU sampling.
The regression matrix compares a set operation with independent single-component
oracles across modes, depths, selections and geometry, and covers late allocation
rollback, target/visibility capture, preview/commit and undo. The earlier performance
measurements above describe drawing/tone/filter work, not this geometry extension.

Synthetic R+B transform captures, with all channels visible initially and a black
background colour for vacated samples. The target rows stay selected; Green stays
in place. Hiding R+B keeps Warp controls active and shows the unchanged Green plane.

![Before transforming R+B](images/multi-channel-editing/set-before.png)

![R+B move together; Green remains fixed](images/multi-channel-editing/set-transform.png)

![R+B hidden; Warp controls remain active](images/multi-channel-editing/set-hidden-warp.png)

## Channel-set geometry performance

The RGB set shader uses the existing source/selection/moved/output textures and
resampling passes, replacing the selected components with a bitmask. The uniform
grows from 128 to 144 bytes; no extra full-image texture or per-component draw pass
is added. Both variants share the interpolation source: scalar previews retain their
original `vec2` sampler and sets use `vec4`. Pipelines compile lazily for the required
variant. CPU Move retains tile-local native copies with fixed sample widths. CPU
transform commits retain native scalar resampling per selected component, so
editing two components naturally does more commit work than editing one. Unsupported
GPU source outlines, other colour modes and selected-set Move drags retain the CPU
oracle. All untargeted samples and transparency remain protected.

Current results, environment and reproduction commands are in the
[compact benchmark report](benchmarks/channel-transforms.md). Historical results
and every raw run are retained in its linked checksum-verified archive.

## 2026-11-02: transform review follow-ups

Native colour geometry includes off-canvas samples and preserves other encoded components,
including transparency. Default frames include the canvas and stored native extent; source
and writeback allocations remain bounded. Isolated Warp commits run through cancellable jobs.
A refused interactive commit keeps its box and captured target available for retry. Its last
valid pixel preview continues to follow channel eyes and display-profile changes.
Both Warp command IDs keep explicit scalar targets locked while their eyes remain editable;
Smart Objects Warp keeps its default whole-object behavior.
Whole-layer rotate/flip presets use the same selected-layer frame as Free Transform, including
the selection outline and Background exclusion for implicit layer selections. Use `layer`
or `layers` to explicitly limit the preset to specific whole layers.

GPU previews retain pending WebGPU validation until both scopes settle, reject the same
perspective horizons as commit, and apply display encoding to partial linear-RGB views.
Unsupported sources use the CPU preview. Display-profile and background-colour changes
invalidate the corresponding view caches. Deferred native and web canvas drops retain their
original destination document. Inactive destinations keep their queue until the document
is active again; closing the destination discards those drops. Eligible active-document
drops are processed without reordering another document's queue.

Affine channel extraction runs inside the cancellable worker. Scalar affine resampling,
selected lifting/compositing and the selection outline share its interruption flag. Isolated
Warp prices its destination grid against Preferences › Performance › Memory Usage before
extracting native planes. Frame queries use the compositor's tile-identity bounds cache.
Ordinary layer transforms and tiny selected scalar edits retain their existing sparse extent
semantics. Queued drops also wait for command-started isolated jobs that have no interactive box.

A recovered CPU preview clears only the error it owns. After a CPU refusal, the canvas
keeps the last valid CPU pixels until the geometry passes the oracle, even if the GPU can
draw the refused quad. The main GPU Move canvas retains the CPU document preview used by
secondary displays and Navigator, and a GPU drag commit refreshes the main compositor.

Reduced RGB Move previews retain compact native byte planes (one RGBA8 integer texture-array
layer per byte of an 8/16/32-bit sample). Each output pixel reads the native integer source
coordinate for the current drag offset, including offsets between reduced-preview samples.
The shared display shader still protects stationary transparency and unselected components;
warm drags change uniforms and draw once. Capture is bounded by the GPU memory budget and
texture limits. Unsupported adapters, selections, stacks, profiles or native sources use the
CPU oracle. The reduced path uses the same float-render capability requirement as other
channel GPU previews; OpenGL adapters without it retain CPU rendering.

Regression coverage includes native sample phases at all depths, HDR values, scalar/set
targets and eye combinations; unsupported-renderer fallback; deferred pipeline readiness;
live target changes during Move; per-display cache reuse; uploaded profile-converted pixels;
worker capture, cancellation and output pricing. Fallback is also forced on capable test
adapters, and shader specialization is checked with both LF and Windows CRLF checkouts.
The Move benchmark accepts `--step 21` to
measure offsets that are not multiples of the preview reduction factor.

### Review follow-ups (2026-11-03)

Windows' legacy HLSL compiler rejects dynamically indexed vector stores in the channel
shader. Scalar and colour-set shader variants now use fixed component stores, including
the native Move shader. A Naga IR regression checks every generated variant for this
portability constraint.

Reduced channel, mask and Quick Mask previews price native geometry before returning a
GPU texture, using the same reach, output-memory and writeback-area limits as commit.
Affine preflight normally uses enclosing source bounds. When those overestimate a sparse
colour component, exact encoded-component bounds are captured once and reused for later
geometry changes. Custom Warp normally prices its control hull without traversing the
full native mesh grid. Refused geometry retains the previous pixels and editable handles;
visibility and display changes still refresh that preview.

Unselected colour Move writes the union of the original and shifted native content,
preserving shifted samples beyond the previous bounds while keeping other components
and transparency stationary. Its GPU preview checks the same native work-area limits.
The explicit `layer.translate` selection flag carries the outline for a single component;
selected colour-set moves always carry their selected samples and outline together once.


### Scratch-storage integration (main `655295b2a`)

Channel captures and bounds use main's scratch generation and document-health checks.
Unreadable placeholders cannot become a reduced proxy, GPU source, exact component
bounds, CPU texture memo or Move damage frame. Capture errors remain retryable. An active
transform retries at most eight failed tiles per batch, with a 250 ms repaint/backoff gate,
including tiles owned by its native source, reduced proxy and last shown document. Repairing
the backing file can recover the open transform without changing its geometry or target.
The regression restores the file without manually reloading tiles and exercises all native
sample depths, an interior scalar proxy tile, off-canvas RGB samples and subsequent Move
damage rectangles. The test runs in an isolated process because scratch configuration is
process-wide.


### Selected sparse scalar targets and source admission

A selected mask, saved channel or Quick Mask is framed and checked using its selected
region. Unselected distant samples remain stationary. Scalar transform targets must
contain one component without alpha; malformed layouts are refused before capture.

All retained native colour planes are priced together, including tile padding and
their actual sample depth, against Memory Usage and the existing 512 MiB source cap.
Each resampled output retains its separate Memory Usage check, since outputs are
written one at a time. These limits do not describe the entire process's peak memory.
Affine previews cache immutable source-byte estimates and recheck the current limit;
Warp preview and commit use the same admission.

When reducing a sparse source would traverse an excessive bounding rectangle, the
preview keeps its sparse native snapshot and resamples only the selected region.
The displayed image is sampled separately in bounded bands, including partial-colour
views after eye changes. This fallback admits canvases up to 100 MP and bands up to
64 MiB; oversized canvases are refused before allocation. With Low Resolution
Previews disabled, its native display also has a 512 MiB working limit. Normal
captures retain their existing reduced-source path.

### Transform and Move measurements

See the [compact current report](benchmarks/channel-transforms.md) for the
measured revisions, results, limitations and reproduction commands. Its linked
archive preserves the full historical and intermediate data, including the
unresolved two-channel software Warp slowdown and earlier CPU Warp observations.

### Shared canvas integration (2026-11-17)

Native channel and colour-set transforms use the shared Craft transform session for
handles, Warp controls and box history. The captured native samples and target remain
fixed while channel eyes recompose the preview. The shared selection overlay carries
the outline, including wrapped Move selections and selections with an implicit full
canvas default. Target locks also cover Layers-row side effects and deferred file drops.

The interactive channel benchmark examples now drive the production eframe host, which
delivers the shared canvas's command state and injected pointer events. Their output
identifies this driver as `production_eframe_shared_host`. Compare these frame timings
only with measurements made using the same driver; the historical canvas-only samples
in the linked report measure a different amount of UI work. Move measurements verify
the committed offset against the engine oracle, and transform measurements check that
Warp stays active and previewing leaves the source document unchanged.
