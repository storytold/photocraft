# EXR streaming

Native path opens (`photocraft_io::import_file_for_open_with`, used by the background open job
and by automation file opens) decode single-part flat scanline EXR files one compression block
at a time straight into guarded raster tiles. The document keeps the source dimensions and
samples; HALF samples are stored as F32, with a warning. Tiles count against the RAM tile
budget, and scratch residency can move cold tiles to disk; without a scratch disk an image whose
tiles cannot fit the budget fails with a clear out-of-memory error before any pixels are
decoded. Layered PSD/PSB files use the existing streaming PSD reader on the same route.

The block decoder (`photocraft_codecs::exr_stream`) treats the file as untrusted. Header metadata
is bounded (8 MiB, 4096 attributes); dimensions, channel count, chunk count, offsets, block
lengths and sample counts are checked against the file length and the header before anything is
allocated, and one decoded block is capped at 64 MiB. Duplicate, misaligned or truncated blocks
fail the open. It picks the same colour channels as the whole-file decoder.

Multi-part, deep, tiled, subsampled and custom-chromaticity files, and headers the block decoder
refuses, fall back to the whole-file decoder, under its own limits and working-memory admission.
Web and byte opens always use the whole-file decoder.

Cancellation is checked between reads and between scanlines, and progress reports completed
lines. A cancelled or failed open publishes no partial document. The open also fails if the
file's size or modification time changed while it was being read.

Tests compare the streamed document with the whole-file decoder across Gray/GrayA/RGB/RGBA, HALF
and FLOAT, and None/RLE/ZIP/ZIPS/PIZ compression, and cover cancellation, truncation, forged
offsets and lengths, hostile metadata and oversized headers.

## Saving

An OpenEXR save or export of an RGB 32-bit document
(`photocraft_io` `flat::exr_stream`) reads the composite, or the single layer, one band of rows
at a time, converts it to linear light as the whole-image export does, and hands it to the
shared writer (`craft_exr::write`) row by row, or tile by tile. No full-size float composite,
converted copy or per-channel plane is held; the encoded file is. The file is a single-part EXR,
so it reopens through the block decoder above. Other modes and depths, and exports through a
custom renderer, use the whole-image encoder.

The OpenEXR options (`photocraft_io::ExrOptions`) choose the compression (also PXR24, B44, B44A,
DWAA and DWAB), tiles of 16 to 4096 pixels instead of scanlines (the bands are a whole number of
tiles high), premultiplied instead of straight alpha, 16-bit half instead of 32-bit float
samples, the chromaticities of the stored linear sRGB primaries, and layers: each layer with
pixels of its own, drawn alone as it shows, is written as a channel group named after it under
its groups' names (`G1.Inner.R`) instead of the composite, and a band then holds that band of
every layer. Characters beyond Latin-1 in a name become `_`; dots are kept, so a layer named
`v1.2` reopens as layer `2` in group `v1`; a name taken twice gets ` 2` on the upper layer.
Adjustment layers, group opacity, masks, blend modes and effects, and clipping masks are not
written, and the save says so in its warnings. Band height follows the tile size only for a tiled
file. The writer takes at most 64 MiB of uncompressed samples per block, all channels together. The defaults write the composite as ZIP scanlines with straight alpha in float; the composite
always has its A channel, also when every pixel is opaque. Everything else is written only on this banded path; the
whole-image encoder refuses it.
