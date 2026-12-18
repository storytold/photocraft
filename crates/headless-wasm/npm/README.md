# PhotoCraft headless WebAssembly

Open and render a PSD from JavaScript using PhotoCraft's compositor. The package works in a browser, in a web worker, and in Node.js or Bun. It needs WebAssembly SIMD support. The npm tarball includes the compiled engine and has no install-time build.

Initialize once per JavaScript realm. A browser or web worker can use the generated loader's default URL. Bundlers should emit the `photocraft_bg.wasm` asset alongside the module or pass their emitted asset URL to `init({ module_or_path: url })`.

```js
import init, { PsdDocument } from "photocraft-headless";

const engine = await init();
const bytes = new Uint8Array(await (await fetch("/sample.psd")).arrayBuffer());
const document = new PsdDocument({
  size: bytes.byteLength,
  read(offset, into) {
    into.set(bytes.subarray(offset, offset + into.byteLength));
  },
});

try {
  const objects = document.smartObjects();
  try {
    for (const object of objects) {
      console.log(object.layer, object.name, object.contents);
    }
  } finally {
    for (const object of objects) object.free();
  }

  const pointer = document.render(2);
  const size = Math.ceil(document.width / 2) * Math.ceil(document.height / 2) * 4;
  const preview = new Uint8Array(engine.memory.buffer, pointer, size).slice();
  const png = document.toPng();
} finally {
  document.free();
}
```

In Node.js or Bun, initialize from the package's installed WASM bytes using `readFile` from `node:fs/promises`:

```js
const wasm = await readFile(new URL(import.meta.resolve("photocraft-headless/wasm")));
const engine = await init({ module_or_path: wasm });
```

A reader fills the supplied buffer synchronously or throws. The reader is needed only during construction. For larger files, use random access such as Node's `readSync` or a worker's `FileReaderSync`. Inspect `warnings()` after opening, or pass `rejectDamaged: true` to reject partial recovery. The optional second constructor argument also accepts `skipHiddenPixels`, `allowLargePsd`, and a `defaultCmykProfile` ICC byte array for untagged CMYK.

Use `setContents(layer, width, height, rgba)` and `resetContents(layer)` to edit a smart object's preview. Supply straight-alpha RGBA at the original content size. Layers with the same `contents` key refer to a shared source and can be edited by the caller as a group. `layerBounds` returns left, top, right and bottom, and `layerPixels` extracts a rectangle in document coordinates. The renderer returns a pointer into WASM memory. Copy the view before another WASM call. Reduction is a power of two from 1 through 256. PNG export always uses the full canvas.

Edits are for rendering. They don't write a PSD or reapply smart filters to replacement pixels.

## Build from source

Install the Rust `wasm32-unknown-unknown` target, the `wasm-bindgen-cli` version in the workspace lockfile, Binaryen (`wasm-opt`), and Python 3. Run `npm run build` from this directory followed by `npm pack`. Licenses and dependency notices are included in `dist/`.
