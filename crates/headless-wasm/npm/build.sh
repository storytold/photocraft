#!/usr/bin/env bash
set -euo pipefail

package_dir="$(cd "$(dirname "$0")" && pwd)"
cd "$package_dir/../../.."
target=wasm32-unknown-unknown
crate=photocraft-headless-wasm
out="$package_dir/dist"
target_dir="${CARGO_TARGET_DIR:-target}"
bindgen_version="$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/"/, "", $3); print $3 }' Cargo.lock)"
if [[ "$(wasm-bindgen --version)" != "wasm-bindgen $bindgen_version" ]]; then
  echo "Install wasm-bindgen-cli $bindgen_version to match Cargo.lock." >&2
  exit 1
fi

export CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+simd128"$'\x1f'"--remap-path-prefix=$PWD=/build"
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_LTO=fat
export CARGO_PROFILE_RELEASE_OPT_LEVEL=3
export CARGO_PROFILE_RELEASE_PANIC=abort
export CARGO_TARGET_DIR="$target_dir"

cargo build --release --locked --target "$target" --package "$crate"
staging="$(mktemp -d "$package_dir/.dist.XXXXXX")"
trap 'rm -rf "$staging"' EXIT
wasm-bindgen --target web --out-dir "$staging" --out-name photocraft \
  "$target_dir/$target/release/photocraft_headless_wasm.wasm"
# Give server bundles the same static asset reference that the web loader uses.
cat >> "$staging/photocraft.js" <<'JS'

export const wasmUrl = new URL("./photocraft_bg.wasm", import.meta.url);
JS
printf '\nexport const wasmUrl: URL;\n' >> "$staging/photocraft.d.ts"
rm "$staging/photocraft_bg.wasm.d.ts"
wasm-opt -O3 --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int \
  --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue \
  "$staging/photocraft_bg.wasm" -o "$staging/photocraft_bg.wasm"
cp LICENSE-MIT LICENSE-APACHE NOTICE "$staging/"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$staging/rust-notices.html"
python3 "$package_dir/notices.py" "$crate" "$target" > "$staging/third-party-notices.txt"
rm -rf "$out"
mv "$staging" "$out"
