# PhotoCraft CLI Scripting Guide

Choose the subcommand that fits your workload:

- **`run`** — One picture (or creating a single document). Starts a fresh process, runs `--cmd` / `--params` steps in order, and writes `--out`.
- **`batch`** — The same action list (`.json` or `.atn`) applied to every image in a folder (`--actions`, `--in`, `--out`).
- **`serve`** — A series of pictures or many dynamic steps. Keeps **one headless session open** over JSON lines on stdio (or `--port` on loopback), avoiding process startup on every step — many times faster than calling `run` in a loop.

Discover command IDs and parameters offline with `photocraft-cli commands [GROUP|ID]`, and inspect documents concisely with `photocraft-cli info --brief FILE`.

---

## 1. One picture: `run`

Create or open a document, run engine commands, and save. Name layers when creating them, then target them by name (`"layer": "Title"`).

```python
import json, subprocess

subprocess.run(
    [
        "photocraft-cli", "run",
        "--new", json.dumps({"width": 640, "height": 360, "background": "white"}),
        "--cmd", "type.create",
        "--params", json.dumps({
            "name": "Title", "text": "PhotoCraft",
            "x": 40, "y": 140, "size": 48, "color": "#111111",
        }),
        "--cmd", "layer.setProps",
        "--params", json.dumps({"layer": "Title", "opacity": 0.9}),
        "--out", "card.png",
    ],
    check=True,
)
```

---

## 2. Same steps on many files: `batch`

Write a JSON array of `[command_id, params]` steps and apply it to every image in a folder in one process.

```python
import json, pathlib, subprocess

steps = [
    ["image.imageSize", {"width": 160, "height": 120}],
    ["image.adjustments.invert", {}],
]
pathlib.Path("steps.json").write_text(json.dumps(steps))

subprocess.run(
    [
        "photocraft-cli", "batch",
        "--actions", "steps.json",
        "--in", "in",
        "--out", "out_batch",
        "--format", "png",
    ],
    check=True,
)
```

---

## 3. A series of pictures: `serve`

Keep one `photocraft-cli serve` process open and send JSON-line requests `{"id", "method", "params"}` over stdio. Pass `--automation-read-root` and `--automation-write-root` for file access.

```python
import json, pathlib, subprocess

root = str(pathlib.Path.cwd())
out_dir = pathlib.Path("out_serve")
out_dir.mkdir(exist_ok=True)

proc = subprocess.Popen(
    [
        "photocraft-cli", "serve",
        "--automation-read-root", root,
        "--automation-write-root", root,
    ],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8",
)
req_id = 0

def call(method, params=None):
    global req_id
    req_id += 1
    proc.stdin.write(json.dumps({"id": req_id, "method": method, "params": params or {}}) + "\n")
    proc.stdin.flush()
    reply = json.loads(proc.stdout.readline())
    if not reply.get("ok"):
        raise RuntimeError(reply.get("error", reply))
    return reply["result"]

for i, title in enumerate(["One", "Two", "Three"], start=1):
    call("doc.new", {"width": 640, "height": 200, "background": "white"})
    call("engine.execute", {
        "command": "type.create",
        "params": {"name": "Title", "text": title, "x": 32, "y": 110, "size": 48, "color": "#111111"},
    })
    info = call("engine.execute", {"command": "type.info", "params": {"layer": "Title"}})
    l, t, r, b = info["bounds"]
    call("engine.execute", {
        "command": "layer.setPosition",
        "params": {"layer": "Title", "x": (640 - (r - l)) // 2, "y": (200 - (b - t)) // 2},
    })
    call("doc.save", {"path": (out_dir / f"card_{i}.pcraft").as_posix()})
    call("doc.save", {"path": (out_dir / f"card_{i}.png").as_posix()})
    call("doc.close")

proc.stdin.close()
assert proc.wait() == 0
```

Useful `serve` methods: `doc.open`, `doc.new`, `doc.place`, `doc.save`, `doc.inspect`, `doc.render`, `doc.select`, `doc.close`, `engine.execute`, `batch` (multiple steps in one round-trip), `session.list`, `methods`.

---

## Naming layers & targeting by name

Pass `"name"` when creating a layer (`layer.new.layer`, `layer.new.group`, `type.create`, etc.) or rename later with `layer.setProps {"layer": ..., "name": "Badge"}` (fill layers such as `layer.newFillLayer.solidColor` take a default name, so rename them this way).

Common `"layer"` selector forms are:
- A layer **name** string (`"layer": "Title"` — matches the topmost layer of that name, with a case-insensitive fallback),
- An integer layer **id** (`"layer": 3`), or
- `{"background": true}` for the Background layer.

Omit `"layer"` to act on the active layer. Check `photocraft-cli commands ID` for command-specific restrictions — some parameters require a numeric layer ID (for example, `edit.checkSpelling` when `"range"` is set).

---

## Measuring text

- `type.create` returns `boundsLTRB` (`[left, top, right, bottom]` in document pixels, or `null` if empty).
- `type.info` (`{"layer": "Title"}`) returns full layout metrics:
  - `bounds`: `[left, top, right, bottom]` of rendered text pixels.
  - `lines`: array of `{start, end, baseline, x0, x1, ascent, descent}` per laid-out line.
  - `pxPerPt`: pixels per point at the document's DPI.
  - `warnings`: present when a font is missing or a paragraph `"box": [x, y, w, h]` clips overflowing text.

Use these bounds with `layer.setPosition` or `type.setStyle` to center or fit text precisely.

---

## Saving, exporting & inspecting

- **Layered documents**: save to `.pcraft` (native, lossless) or `.psd` / `.psb` (use `--no-maximize-compatibility` / `"maximizeCompatibility": false` for smaller PSDs).
- **Flat exports**: pick the format by extension (`.png`, `.jpg`, `.webp`, `.tif`, `.exr`, ...) or override with `--format` / `"format"`.
  - JPEG / WebP quality: `--quality 1-100` (`"quality": 85`). WebP is lossless unless a quality is given.
  - Layered TIFF: `--tiff-layers` (`"tiffLayers": true`), `--tiff-compression none|lzw|zip`.
- **Compact inspection**: `photocraft-cli info --brief FILE` prints canvas size, color mode/depth/DPI, and one line per layer (`id`, `kind`, `name`, `bounds`, `visible`). Brief `bounds` is `[x, y, width, height]`, unlike the `[left, top, right, bottom]` `bounds` of `type.info`.
