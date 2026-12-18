import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import init, { PsdDocument } from "./dist/photocraft.js";

const engine = await init({ module_or_path: await readFile(new URL("./dist/photocraft_bg.wasm", import.meta.url)) });
// A 2 by 2 RGB PSD with no layer records and a raw planar composite.
const pixels = Buffer.from([255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]);
const bytes = Buffer.concat([
  Buffer.from("3842505300010000000000000003000000020000000200080003", "hex"),
  Buffer.alloc(14),
  pixels,
]);
const reader = {
  size: bytes.length,
  read(offset, into) {
    into.set(bytes.subarray(offset, offset + into.length));
  },
};

assert.throws(() => new PsdDocument({ ...reader, size: NaN }), /safe integer/);
assert.throws(() => new PsdDocument({ ...reader, read: () => { throw new Error("read failed"); } }));
const doc = new PsdDocument(reader, { rejectDamaged: true });
try {
  assert.deepEqual([doc.width, doc.height], [2, 2]);
  assert.deepEqual(doc.smartObjects(), []);
  const pointer = doc.render(1);
  assert.deepEqual([...new Uint8Array(engine.memory.buffer, pointer, 16)], [
    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
  ]);
  assert.throws(() => doc.render(3), /power of two/);
  assert.equal(new Uint8Array(engine.memory.buffer, doc.render(2), 4)[3], 255);
  assert.deepEqual([...doc.toPng().slice(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10]);
} finally {
  doc.free();
}
