# ABR implementation notes

This guide describes the brush file layouts PhotoCraft reads and writes, how the records become brush presets, and where to investigate an import or export failure. It follows the implementation in PhotoCraft and the shared `craft-psd` crate pinned in [Cargo.toml](../Cargo.toml). The shared codec's [ABR module](https://github.com/storytold/craft-libs/blob/49a8278fe134fba1d09f5a4a7507b4b693d526a4/crates/psd/src/abr.rs) contains its format notes and provenance.

## File layout

ABR uses big-endian integers. The first `u16` selects the layout. `craft_psd::abr::parse` reads versions 1 and 2 as legacy records and versions 6 through 10 as sectioned files, with subversion 1 or 2. Other version values return an unsupported-format error.

### Legacy versions 1 and 2

The version is followed by a `u16` brush count. Each brush starts with a `u16` type and a `u32` byte length for its body.

| Type | Records read by `parse_v12` |
| --- | --- |
| 1 (computed) | `u32` miscellaneous field, `u16` spacing, diameter and roundness, `i16` angle, `u16` hardness. |
| 2 (sampled) | `u32` miscellaneous field, `u16` spacing, v2 name (`u32` length followed by UTF-16 units including the terminator), `u8` anti-alias flag, four `i16` short bounds, then the sample body described below. |

A computed tip becomes an elliptical brush. Legacy sampled tips use their largest dimension as the brush size, and the anti-alias flag controls the aliased-tip option. Spacing is a percentage of tip diameter, with 25% used for a zero spacing record. The mapper supplies names for unnamed records and sets the preset's tool-settings capture to false.

### Sectioned versions

After the version and subversion, each section begins with the four bytes `8BIM`, a four-byte identifier and a `u32` payload length. The reader accepts four-byte-aligned sections and writers that omit section padding.

| Identifier | Payload and relationships |
| --- | --- |
| `samp` | Length-prefixed sample entries with four-byte padding. Each begins with a Pascal-string sample ID and a header of 10 bytes (subversion 1) or 264 bytes (subversion 2), followed by the sample body. |
| `patt` | Embedded texture patterns encoded with the shared PSD pattern reader. |
| `desc` | A versioned Action Descriptor (version 16). Its `Brsh` list contains preset descriptors in file order. A sampled brush refers to the corresponding `samp` ID through its `sampledData` key. |
| `phry` | A versioned descriptor with a `hierarchy` list. A `Grup` object opens a named folder, each `preset` token consumes the next preset in `desc`, and `groupEnd` closes the folder. |
| `lPdc` | Tool-preset section, ignored by the brush reader. |

The sample body in both layouts starts with four signed 32-bit bounds in top, left, bottom, right order. The width and height are the differences between the matching bounds. A 16-bit depth field allows 8 or 16 bits per sample. The compression byte is 0 for raw samples or 1 for PackBits with a `u16` compressed-length table for the rows. The result is a single row-major grayscale plane, with zero meaning no paint and the maximum value meaning full paint. `AbrSample::to_unit` converts that plane into values from 0 to 1.

`AbrFile` contains the parsed legacy brushes, samples, patterns, descriptors, folder paths and parser warnings. The folder paths run parallel to the presets. The parser resolves the hierarchy after reading the sections, so `phry` can precede `desc`. If a hierarchy cannot be reconciled, affected presets land at the top level and warnings describe the problem. A sectioned file containing samples but no preset descriptors provides one default preset per sample.

## Mapping into PhotoCraft

The shared codec handles byte layout and compression. [abr_map.rs](../crates/io/src/abr_map.rs) maps its `AbrFile` and descriptors into PhotoCraft's [`BrushPreset` and `BrushSettings`](../crates/paint/src/brush.rs). Sampled tips and texture tiles use [`GrayTile`](../crates/paint/src/tile.rs), which holds shared 16-bit grayscale samples; the mapper reuses a converted tip when several presets reference the same sample.

| Preset data | Representative descriptor keys (see `Mapper::preset` for the conversions) |
| --- | --- |
| Tip shape | `Brsh`, `sampledData`, `Dmtr`, `Hrdn`, `Angl`, `Rndn`, `Spcn`, `Intr` and the flip flags. |
| Shape dynamics and scattering | `useTipDynamics`, `szVr`, `angleDynamics`, `roundnessDynamics`, `useScatter`, `scatterDynamics`, `countDynamics`. |
| Texture and dual brush | `useTexture`, `Txtr`, `textureScale`, `textureDepth`, `dualBrush`. A pattern is located by its ID or name. |
| Color dynamics and transfer | `useColorDynamics`, `clVr`, `usePaintDynamics`, `prVr`, `opVr`, `wtVr`, `mxVr`. |
| Brush pose, wet edges, noise and build-up | `useBrushPose` and its pressure, angle and independent tilt overrides, `Wtdg`, `Nose`, `Rpt `. |
| Captured size and tool options | `useBrushSize` and `toolOptions`, including opacity, flow, pressure overrides, smoothing and supported Mixer Brush fields. |

The mapper normalizes percentages and clamps fields to supported brush ranges. `PresetCaptures` records whether picking the preset brings its size and tool options. A preset with no `toolOptions` object keeps the existing tool settings when picked. So does one whose `toolOptions` hold only a Flow below 100 % beside a flow dynamic that is off (without jitter) or follows pen pressure, as the export writes for a faint preset without tool settings (see [Export and limits](#export-and-limits)): the Flow goes back into the Transfer flow dynamic, as a Fade that stays at the Minimum or as the response curve of pen pressure. A sampled brush with an unmatched ID can use the file's sole sample if there is exactly one. Otherwise, a missing primary sample causes the affected preset to be skipped with a warning. A missing dual tip uses a round tip, and a missing embedded texture uses procedural paper, both with warnings. An erodible tip (`dTips` with `dtipsType` 0) keeps its size, softness (100 minus `dtipsHardness`), shape and spacing and imports sharp: its height map is not read. Bristle and airbrush tip descriptors are skipped with named warnings. Unmapped top-level descriptor keys are also reported.

The engine commands live in [preset_import_cmds.rs](../crates/engine-core/src/cmd/preset_import_cmds.rs). `brush.presets.importAbr` accepts `path` or base64 `data`, an optional group name, `replace` (default false) and `select` (default false). It reads and maps the file before applying changes to the library. It places the file's nested folders inside its import group, normally the filename stem. The group and individual preset names are made unique when necessary. Explicit replacement removes the group's existing user presets. The result includes `group`, `imported`, `count`, `folders`, `version` and `warnings`.

The desktop's [preset store](../crates/engine-core/src/preset_store.rs) persists imported brushes and loads full-resolution stored tips when needed. It uses `.pcbrushes` group files (presets with an erodible tip are written to a file of their own next to the group file, `<group>-<hash>.erodible.pcbrushes`, each with its position in the group; a build that does not know the tip skips that file, and so leaves it and the tips it uses alone, and still reads the group's other presets), content-addressed `tips/*.pctip` bitmaps and an `index.json` holding library ordering and deleted built-ins. Inspect the full bitmap for sample precision, since list thumbnails may be reduced previews.

## Export and limits

`brush.presets.exportAbr` takes exact preset names or group/folder paths, through `presets` and `groups` respectively; with neither, it exports the current preset. It returns `count`, `bytes`, `warnings` and either the output `path` or inline base64 `data`. It retrieves the full-resolution stored bitmaps and passes the selected presets to [`AbrWriter`](../crates/io/src/abr_map/export.rs). The writer builds the inverse mappings and writes v6/subversion 2 with PackBits. Identical sample bitmaps share an entry, and 8-bit encoding is used where it represents the 16-bit tile samples exactly. Procedural textures are drawn into embedded bitmaps. Settings such as captured brush color, custom response curves and unsupported Mixer Brush options can be lost when exporting; `unsupported` and the writer's warnings describe those cases. A Transfer flow curve that only makes the brush fainter keeps its strength: where the dynamic gives every dab the same amount, or pen pressure follows a straight line from zero that ends below 100 %, `file_flow` multiplies the Flow the preset applies by that strength: its stored Flow if it captured tool settings, else 100 %. A curve converted this way is not reported as a lost response curve. Where the conversion changes a captured Flow, the export warns: the preset paints the same, but picking it sets the new Flow. The file holds Flow only in `toolOptions`, so a faint preset that captured no tool settings gets a `toolOptions` object with just the Flow, which our import reads as the strength and not as tool settings. Other applications and older versions can take that object as captured tool settings, so the export warns about this too. A preset whose full bitmap cannot be loaded produces an export error. The format writer does not write erodible tips yet: a preset with one that was chosen only through its group or folder is left out and named in `warnings`, while one asked for by name or as the current preset, or a selection with nothing else to write, produces an export error.

There are limits at several layers of the implementation. Keep the encoded-file limit distinct from the total decoded bitmap budget when diagnosing a large import.

| Layer | Current limit |
| --- | --- |
| Engine ABR command (`MAX_ABR_FILE_BYTES`) | 1 GiB encoded file on 64-bit targets, 512 MiB on 32-bit targets. Applies to paths and decoded base64 inputs, and to files produced by the export command. |
| Shared reader (`MAX_EDGE`, `MAX_TOTAL_BYTES`) | Sample edges up to 8192 px; shared decoded sample and pattern budget of 2 GiB on 64-bit, 512 MiB on 32-bit targets. |
| Sectioned reader / writer (`MAX_BRUSHES`, `MAX_FOLDER_DEPTH`) | 20,000 sample entries and 20,000 descriptors per `desc` list. The export writer caps its preset count at 20,000. The legacy layout carries a `u16` record count. Folder paths retain up to 32 levels; the reader also limits their total name allocation to 16 MiB. |
| PhotoCraft mapping (`MAX_TIP_EDGE`, `MAX_PATTERN_EDGE`, `MAX_GROUP_NAME_BYTES`) | Tips are reduced to a 2500 px maximum edge and texture patterns to 1024 px; the import group is bounded to 256 UTF-8 bytes and the preset store's name limit. |

The engine checks actual file reads and base64 lengths. The shared reader validates lengths, bounds and depth before decoding and charges the decoded bitmap budget. Recoverable record damage is reported through warnings; an unsupported version or exhausted sample budget returns an error. Automation also has its own path restrictions and an 8 MiB reply limit, so use inline `data` and smaller groups as described under [Transport limits](control-protocol.md#transport-limits). When extending the format, account for allocation limits and warning propagation through all three layers.

## Investigating regressions

1. Inspect the decoded `AbrFile` with the shared codec. Check the version, sample IDs, dimensions, depth and warnings, then inspect the `desc` and hierarchy entries. The codec's tests in [craft-psd](https://github.com/storytold/craft-libs/blob/49a8278fe134fba1d09f5a4a7507b4b693d526a4/crates/psd/src/abr/tests.rs) generate legacy and sectioned fixtures, exercise raw and PackBits samples, folder nesting, malformed input and decoded budgets.
2. If the decoded data is correct, inspect `AbrImport` and the resulting `BrushPreset`. For a rendering difference, check the mapped brush settings and the paint samples as well as `PresetCaptures`. An import can produce a preset with a valid tip but different dynamics or tool settings.
3. For an export difference, inspect the descriptor generated by `AbrWriter`, then exercise a write/read round trip. Compare tip sample values, folder paths and the mapped brush settings, and check the warning list for lost settings.
4. Exercise the engine command to check naming, selection, persistence or warnings that a direct mapping test cannot cover. The [control protocol's Preferences section](control-protocol.md#preferences) documents the preset commands.

Focused tests in this repository can be run with:

```sh
cargo test -p photocraft-io --lib abr
cargo test -p photocraft-engine-core --lib preset_import_cmds
cargo test -p photocraft-engine-core --lib imported_abr_folders_persist_and_old_stores_load_flat
```

Useful test files are [import mapping](../crates/io/src/abr_map/tests.rs), [unsupported tips](../crates/io/src/abr_unsupported_tip_warning_tests.rs), [export round trips](../crates/io/src/abr_map/export/tests.rs), and [preset persistence](../crates/engine-core/src/preset_store/tests.rs). Generate new fixtures with `craft_psd::abr::write_v12`, `write_v6` or `write_v6_folders` when they suffice. Real brush files belong in the pinned corpus with their provenance and license, following [development.md](development.md#test-corpora).
