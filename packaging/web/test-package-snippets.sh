#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DIST="$ROOT/dist"
APP="$DIST/web"
BOOT="$DIST/web-boot"
PACKAGE_NAME="photocraft-web-$(awk '/^version = / { gsub(/[" ]/, "", $3); print $3; exit }' "$ROOT/Cargo.toml")"
WORK="$ROOT/target/web-package/$PACKAGE_NAME"
ARCHIVE="$DIST/release/$PACKAGE_NAME.zip"
BACKUP="$(mktemp -d)"
TEST_BIN="$(mktemp -d)"
restore() {
  rm -rf "$APP" "$BOOT" "$WORK" "$ARCHIVE"
  [[ ! -e "$BACKUP/web" ]] || mv "$BACKUP/web" "$APP"
  [[ ! -e "$BACKUP/web-boot" ]] || mv "$BACKUP/web-boot" "$BOOT"
  [[ ! -e "$BACKUP/package" ]] || mv "$BACKUP/package" "$WORK"
  [[ ! -e "$BACKUP/archive.zip" ]] || mv "$BACKUP/archive.zip" "$ARCHIVE"
  rm -rf "$BACKUP" "$TEST_BIN"
}
mkdir -p "$DIST/release" "$ROOT/target/web-package"
[[ ! -e "$APP" ]] || mv "$APP" "$BACKUP/web"
[[ ! -e "$BOOT" ]] || mv "$BOOT" "$BACKUP/web-boot"
[[ ! -e "$WORK" ]] || mv "$WORK" "$BACKUP/package"
[[ ! -e "$ARCHIVE" ]] || mv "$ARCHIVE" "$BACKUP/archive.zip"
trap restore EXIT
mkdir -p "$APP/snippets/eframe-test" "$BOOT" "$TEST_BIN"
cat >"$TEST_BIN/zip" <<'ZIP'
#!/usr/bin/env bash
: >"$2"
ZIP
chmod +x "$TEST_BIN/zip"
printf '<html></html>\n' >"$APP/index.html"
printf 'wasm' >"$APP/photocraft-web-test_bg.wasm"
printf 'import "./snippets/eframe-test/inline0.js";\n' >"$APP/photocraft-web-test.js"
printf 'export {};\n' >"$APP/snippets/eframe-test/inline0.js"
printf '<html></html>\n' >"$BOOT/index.html"
PATH="$TEST_BIN:$PATH" PHOTOCRAFT_WEB_PART_BYTES=1024 "$ROOT/packaging/web/package.sh" --skip-build >/dev/null
echo "package_copies_wasm_bindgen_snippets"
[[ -f "$WORK/app/snippets/eframe-test/inline0.js" ]] || { echo "missing packaged app snippet" >&2; exit 1; }
