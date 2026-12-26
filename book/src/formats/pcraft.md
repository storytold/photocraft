# The `.pcraft` format

`photocraft-format` stores the native lossless document as a ZIP archive or directory bundle. Its main entries are:

```text
manifest.json
tiles/<blake3>.zst
blobs/<blake3>.zst
thumb.png
composite/preview.png
composite/full.png
save.lock
```

`thumb.png` (at most 256 px on the longer side), `composite/preview.png` (at most 1024 px) and `composite/full.png` (the canvas size) are the flattened document as 8-bit RGBA PNGs, whatever the document's depth. The manifest names each one it holds, under `thumbnail`, `composite` and `full_composite`.

A save writes `composite/full.png` only when it is asked to: *Save Full-Size Composite in .pcraft Files* in Preferences › File Handling for the app's saves, `"pcraftFullComposite": true` for the engine's `file.saveACopy` and its batch and export commands, and for the automation `doc.save` and MCP `doc_save`, and `--pcraft-full-composite` for `photocraft-cli convert`, `run` and `batch`. It is off by default. `composite/full.png` embeds the ICC profile of its pixels: an RGB document's own profile, a grayscale document's gray profile as RGB, and sRGB for CMYK, Lab and documents without a usable profile. A save leaves it out when the canvas is larger than 2^26 pixels, when its pixels cannot be allocated or encoded, or when a ZIP bundle would pass 4 GiB or 65,535 entries with it. A directory bundle saved without it has the file from an earlier save removed.

`save.lock` exists only in directory bundles: a save holds an OS file lock on it while it writes objects, publishes the manifest and removes unreferenced objects, so concurrent saves of one bundle take turns. It is empty, and readers ignore it.

The manifest is versioned and describes the document tree. Tiles and blobs are content-addressed. Loaders verify ZIP entry bounds and CRCs; document content also uses stored hashes to detect mismatched or corrupted tile/blob content. Unsupported newer format versions fail explicitly.

## Saved undo history

With *Save History in Document* on (Preferences › Performance, off by default), a save also keeps the undo history, so the steps are in the History panel again when the file is opened.

**Such a file still holds everything the earlier steps removed**: an erased face, a deleted layer, the text you painted over. Anyone who opens it can undo back to it.

To share a document without its history:

1. Turn *Save History in Document* off in Preferences › Performance.
2. Choose *File › Save a Copy* and share the copy. It has no history. The document you are working on keeps its own steps, and so does its file until you save it with the preference off.
3. Turn the preference on again if you want later saves to keep the history.

Saving with the preference off also removes the history from a file that had one. The other formats (PSD, TIFF, PNG and so on) never contain it.

In the bundle, the optional `history` member of `manifest.json` names the blob that lists the states, oldest first: each state's History panel label, the layers it targeted, the layers its step showed or hid, and the blob with its manifest, in the same schema as `manifest.json` and migrated the same way. The states' tiles and blobs are the bundle's own content-addressed objects, so pixels a step did not change are stored once. Only the newest states whose extra data fits *History in Document (MB)* are written; redo states are not. A history that would take the bundle past the limits of a ZIP file or the load limits below is left out, and the save goes on without it.

The rest of the manifest is the same with or without a history, and versions that don't know the member open the document as before. When one of them saves a directory bundle, its manifest names no history, so the states go with the other unreferenced objects. A history that has a newer `history_version`, does not parse or decode, references missing objects, would exceed the load limits, or can't keep the file's ids is dropped, and the document opens without it. Opening restores the history as the document's undo history, within *History States* and *Memory Usage*; a colour conversion on open drops it. Save a Copy follows the preference like Save and Save As, except that a copy without its layers or alpha channels has no history. Embedding a `.pcraft` file in another document (Place Embedded, Open as Smart Object, Replace Contents, Embed Linked, Variables) leaves its history behind: the embedded file is written again without it.

## Implemented load limits

Default `LoadOptions` apply these maximums:

| Limit | Desktop | Browser |
|---|---:|---:|
| `manifest.json` | 256 MiB | 256 MiB |
| One decompressed blob | 1 GiB | 512 MiB |
| Total decompressed tiles and blobs | Up to 16 GiB | 1 GiB |

On desktop, the total-byte budget is lowered to the available RAM plus remaining scratch-disk
capacity, with a 1 GiB floor and a 16 GiB cap. If neither figure is available, the 16 GiB cap
applies. These are decoded tile and blob bytes, not a limit on the process's total memory.

Layer groups may nest at most 100 levels (`MAX_GROUP_DEPTH`). Saving a deeper document fails with an error instead of writing a bundle that can't be opened, and a manifest whose JSON nesting goes beyond what that depth needs is rejected before it is parsed, so a hostile file can't exhaust the stack.

The ZIP reader bounds decompression by the caller-supplied maximum, rejects encrypted entries and unsupported compression methods, validates offsets with checked arithmetic, and rejects CRC or declared-size mismatches. Corruption and property tests cover truncation, byte mutation, missing content, invalid manifests, excessive sizes, and random bytes.

These defaults are intentionally finite but can still be expensive on constrained systems. Future hardening should add context-sensitive budgets and explicit limits for entry count, document complexity, and cumulative work, then test directory bundles against symlink and replacement races.

When fields are added to `photocraft-doc`, `photocraft-format` intentionally requires corresponding manifest and conversion updates so native saves do not silently drop new state.
