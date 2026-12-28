# Average filter: transparency reference

The Average filter replaces colour while retaining each pixel's transparency.
Two synthetic cases were executed in Photoshop **26.6.1 on Windows x64** on
2026-10-23. These are observations of RGB8 raster layers, without a selection or
transparency lock; they are not a claim of parity in other colour modes or at
other bit depths.

Each input is a 16 × 16 RGBA PNG. Its left eight columns are red and its right
eight columns are blue. Open it in Photoshop, run Filter › Blur › Average, and
save a PNG copy. Inspect the file's RGBA values, including invisible colours.

| Input left / right RGBA | Output left / right RGBA |
|---|---|
| `(255,0,0,255)` / `(0,0,255,0)` | `(128,0,128,255)` / `(128,0,128,0)` |
| `(255,0,0,64)` / `(0,0,255,192)` | `(128,0,128,64)` / `(128,0,128,192)` |

An opaque control produces `(128,0,128,255)` throughout. Thus transparency is
neither a weight in this colour average nor a channel to replace with its mean.

PhotoCraft previously alpha-weighted the RGB mean and replaced alpha with its
mean. On the first case that predicts translucent red throughout, rather than
purple pixels with their original transparency. The fix uses selection coverage
for the existing mean and leaves each pixel's alpha alone. Selection mixing is
unchanged. RGB and Grayscale still convert through RGB, which is their own
channels. On a layer's own pixels, CMYK and Lab average their own stored channels
with no conversion to RGB. A CMYK pixel keeps its stored inks. Measured in
Photoshop on an 8-bit 40 x 20 document, black with 202 of 800 pixels white: Lab
gives L 25.10 with a and b at 0, and CMYK gives every ink times 598/800 (C 68.2,
M 58.8, Y 46.3, K 72.9). CMYK and Lab at 16 bits, with transparency and with
feathered selections were not measured; they follow the same rule here.

On a layer's own pixels with transparency, a pixel with alpha 0 that stores
nothing but the layer's zero default is empty: in every colour mode it counts as
white in the mean and stays empty (#30041). That holds inside the layer's
rectangle and on the rest of the canvas, or of the selection. In Lab this also
avoids a tint, as a stored 0 in a or b is -128, not neutral. A transparent pixel
that stores a colour counts with that colour. A single targeted colour channel
was not measured: it keeps the layer's own rectangle, and only in Lab does an
empty pixel there count as white. A Smart Object's render was not measured
either: it keeps the object's own rectangle, counts its pixels as stored, and
keeps the mean of the RGB conversion in CMYK and Lab.

The engine tests construct their own pixels; no Photoshop binary, proprietary
code, or reference image is included. They cover transparent and partially
transparent pixels, selection boundaries, one history step, undo and redo at
8/16/32-bit storage. The higher-depth tests establish PhotoCraft invariants;
the external reference measurements of transparency above are RGB8 only; the
CMYK and Lab measurements are 8-bit, without transparency or a selection.

Run the focused regressions with:

```sh
cargo test -p photocraft-engine --lib average_preserves
```

## Smart filters

The PSD importer already recognizes the optionless `Avrg` descriptor (see
[#6297](https://github.com/storytold/photocraft/pull/6297)). Recognition alone did
not execute it: the shared renderer returned `None`, leaving the source pixels
unchanged, and the raster-only command was disabled on Smart Objects.

Average now uses the shared filter command and algorithm. It can be added to a
Smart Object, toggled, undone and redone, or re-rendered from an imported record.
The raster path retains its canvas limit, selection weighting and alpha behavior.
Like other core filters, new invocations validate parameters before editing.

The integration tests create their own red/blue Smart Objects at RGB8/16/32f.
They check the dispatcher, command enablement, one history step, visibility,
undo/redo, and re-rendering after clearing both the layer and stage caches:

```sh
cargo test -p photocraft-engine --test it average_smart
```

An additional, explicitly ignored test accepts a local Photoshop oracle. To
reproduce it in Photoshop, create an opaque 16 × 16 RGB8 image with eight red
columns followed by eight blue columns, convert the layer to a Smart Object,
apply Average and save a PSD. Photoshop 26.6.1 on Windows produces purple
`(128,0,128,255)` throughout. Then run, in PowerShell:

```powershell
$env:PHOTOCRAFT_AVERAGE_PSD = 'C:\path\to\average-smart.psd'
cargo test -p photocraft-engine --test it average_photoshop_psd_rerenders_from_source -- --ignored --nocapture
```

This test discards the imported layer cache and the smart-filter stage cache,
then rebuilds from the embedded source. Merely importing or flattening the PSD
would reuse Photoshop's saved pixels and would not prove execution. The local
PSD is not committed and the opt-in test does not raise a corpus floor.
