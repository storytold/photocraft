#!/usr/bin/env bash
# Build the browser version and zip it:  $DIST/photocraft-web-<version>.zip
#
# Usage: packaging/web/package.sh [--skip-build]
#
# Needs: trunk (brew install trunk / cargo install trunk --locked) and the wasm32-unknown-unknown
# target. The zip holds a self-contained static site in photocraft-web-<version>/ that works
# from any URL path and inside an <iframe>. Hosting notes: packaging/web/README.md.
#
# The site holds the app's wasm gzipped and cut into parts (app/), started by the small
# photocraft-web-boot module, so no file is larger than a part however large the app grows
# (issue #5302). dist/web still holds the app as Trunk builds it, in one .wasm.
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
HERE="$ROOT/packaging/web"

if [[ "${1:-}" != "--skip-build" ]]; then
  command -v trunk >/dev/null || { echo "error: trunk not found (cargo install trunk --locked)" >&2; exit 1; }
  # wasm-opt's --converge repeats its passes until the size stops shrinking, which adds minutes.
  # PHOTOCRAFT_WEB_WASM_OPT_CONVERGE=0 (pull-request CI) builds without it: the wasm is slightly
  # larger than a release build produces. Trunk reads the flag only from index.html, so the
  # attribute is removed for the build and the file restored afterwards.
  INDEX="$ROOT/apps/photocraft-web/index.html"
  if [[ "${PHOTOCRAFT_WEB_WASM_OPT_CONVERGE:-1}" == "0" ]]; then
    cp "$INDEX" "$INDEX.orig"
    trap 'mv -f "$INDEX.orig" "$INDEX"' EXIT
    sed -i.sed 's| data-wasm-opt-params="--converge"||' "$INDEX"
    rm -f "$INDEX.sed"
    grep -q -- '--converge' "$INDEX" && { echo "error: --converge still in $INDEX" >&2; exit 1; }
  fi
  (cd "$ROOT/apps/photocraft-web" && trunk build --release)
  (cd "$ROOT/apps/photocraft-web-boot" && trunk build --release)
fi

APP="$ROOT/dist/web"       # the app: index.html, wasm-bindgen glue and .wasm, and the script Worker's
BOOT="$ROOT/dist/web-boot" # the page that ships, and the module that starts the app from parts
for site in "$APP" "$BOOT"; do
  [[ -f "$site/index.html" ]] || { echo "error: $site/index.html missing; run without --skip-build" >&2; exit 1; }
  # Paths must be relative so the site works under any prefix (public_url = "./" in Trunk.toml).
  if grep -Eq '(src|href)="/[^/]' "$site/index.html"; then
    echo "error: $site/index.html has root-absolute URLs; it would break when served from a sub-path" >&2
    exit 1
  fi
done

# Size limit (issues #198, #5302): Cloudflare Pages/Workers reject any single file over 25 MiB,
# and other hosts and CDNs have similar caps. No file in the site may come near that; the app's
# wasm, the one file that does, ships as parts of PART_BYTES. Override only to investigate.
MAX_FILE_BYTES=$((10#${PHOTOCRAFT_WEB_MAX_FILE_BYTES:-25165824})) # 24 MiB
PART_BYTES=$((10#${PHOTOCRAFT_WEB_PART_BYTES:-20971520}))         # 20 MiB
if [[ "$PART_BYTES" -le 0 ]] || [[ "$PART_BYTES" -gt "$MAX_FILE_BYTES" ]]; then
  echo "error: a part of $PART_BYTES bytes doesn't fit the $MAX_FILE_BYTES-byte file limit" >&2
  exit 1
fi

WASM=""
for wasm in "$APP"/photocraft-web-*_bg.wasm; do
  [[ -f "$wasm" ]] || continue
  [[ -z "$WASM" ]] || { echo "error: more than one app .wasm in $APP; remove it and run without --skip-build" >&2; exit 1; }
  WASM="$wasm"
done
[[ -n "$WASM" ]] || { echo "error: no app .wasm in $APP" >&2; exit 1; }
STEM="$(basename "$WASM" _bg.wasm)" # photocraft-web-<content hash>
GLUE="$APP/$STEM.js"
[[ -f "$GLUE" ]] || { echo "error: $GLUE missing" >&2; exit 1; }

NAME="photocraft-web-$VERSION"
WORK="$CARGO_TARGET_DIR/web-package"
rm -rf "$WORK"
mkdir -p "$WORK/$NAME/app"
cp -R "$BOOT/." "$WORK/$NAME/"
# The boot module imports the app's glue by this name (it can't know Trunk's content hash).
cp "$GLUE" "$WORK/$NAME/app/photocraft-web.js"
# The glue imports wasm-bindgen's snippets (inline JS from crates such as eframe) relative to
# itself, as ./snippets/<crate>-<hash>/…, so they ship next to it in app/ (issue #10017). The
# boot module's own snippets, copied with $BOOT above, stay at the top for it.
if [[ -d "$APP/snippets" ]]; then
  cp -R "$APP/snippets" "$WORK/$NAME/app/"
fi
# The parts keep the content hash, so they can be cached forever. Their extension is one no
# server knows: a server that recognised gzip might decode it or label it, and the page inflates
# the parts itself.
gzip -9 -n -c "$WASM" | (cd "$WORK/$NAME/app" && split -b "$PART_BYTES" - "$STEM.part-")
{
  echo "photocraft-parts 1"
  for part in "$WORK/$NAME/app/$STEM".part-*; do basename "$part"; done
} >"$WORK/$NAME/app/parts.txt"
size() { wc -c <"$1" | tr -d ' '; }
wasm_bytes=$(size "$WASM")
gzip_bytes=$(cat "$WORK/$NAME/app/$STEM".part-* | wc -c | tr -d ' ')
part_count=$(($(wc -l <"$WORK/$NAME/app/parts.txt") - 1))
echo "$(basename "$WASM"): $wasm_bytes bytes ($((wasm_bytes / 1048576)) MiB), shipped as $gzip_bytes bytes of gzip in $part_count part(s) of up to $PART_BYTES"
# The script Worker (one per run): its loader, which keeps its name, and the glue and wasm it
# loads, beside the page, which starts it as ./photocraft-script-worker_loader.js.
for f in photocraft-script-worker_loader.js photocraft-script-worker.js photocraft-script-worker_bg.wasm; do
  [[ -f "$APP/$f" ]] || { echo "error: $APP/$f missing" >&2; exit 1; }
done
cp "$APP"/photocraft-script-worker* "$WORK/$NAME/"
# Sample server configs (MIME type, caching, compression, isolation); harmless where unused.
cp "$HERE/_headers" "$HERE/.htaccess" "$WORK/$NAME/"
cp "$HERE/README.md" "$WORK/$NAME/HOSTING.md"
copy_docs "$WORK/$NAME"
# Optional served fonts (README.md › Fonts): PHOTOCRAFT_WEB_FONTS_DIR=<a craft-fonts checkout, or any
# folder with a fonts/manifest.txt in its format> copies the manifest, every font and licence file
# it lists into the site, at the same paths. The wasm is unchanged; the app fetches fonts on demand.
single_link_regular_file() {
  local file="$1" links
  [[ -f "$file" && ! -L "$file" ]] || return 1
  # GNU stat reports %h; BSD/macOS stat reports %l. Fail closed if neither can inspect it.
  links=$(stat -c '%h' -- "$file" 2>/dev/null || stat -f '%l' "$file" 2>/dev/null) || return 1
  [[ "$links" = 1 ]]
}
if [[ -n "${PHOTOCRAFT_WEB_FONTS_DIR:-}" ]]; then
  FONTS_MANIFEST="$PHOTOCRAFT_WEB_FONTS_DIR/fonts/manifest.txt"
  [[ -f "$FONTS_MANIFEST" ]] || { echo "error: $FONTS_MANIFEST missing (PHOTOCRAFT_WEB_FONTS_DIR)" >&2; exit 1; }
  single_link_regular_file "$FONTS_MANIFEST" || { echo "error: $FONTS_MANIFEST is not a single-link regular file" >&2; exit 1; }
  FONTS_ROOT="$(CDPATH='' cd -- "$PHOTOCRAFT_WEB_FONTS_DIR" >/dev/null && pwd -P)/fonts"
  [[ "$(CDPATH='' cd -- "$(dirname -- "$FONTS_MANIFEST")" >/dev/null && pwd -P)" = "$FONTS_ROOT" ]] || {
    echo "error: $FONTS_MANIFEST resolves outside the fonts directory" >&2
    exit 1
  }
  mkdir -p "$WORK/$NAME/fonts"
  cp "$FONTS_MANIFEST" "$WORK/$NAME/fonts/manifest.txt"
  # Field 3 is the font file, field 6 (if any) its licence file; both relative to the folder.
  awk -F' [|] ' '!/^[[:space:]]*(#|$)/ { print $3; if ($6 != "") print $6 }' "$FONTS_MANIFEST" | sort -u | while IFS= read -r f; do
    # Only under fonts/ (README.md › Fonts), so a manifest can't replace the app's own files.
    case "$f" in
      fonts/*) ;;
      *) echo "error: $FONTS_MANIFEST: '$f' is not a path under fonts/" >&2; exit 1 ;;
    esac
    case "$f" in
      */../* | */.. | *\\* | *://* | fonts/manifest.txt) echo "error: $FONTS_MANIFEST: '$f' is not a font or licence file inside the folder" >&2; exit 1 ;;
    esac
    src="$PHOTOCRAFT_WEB_FONTS_DIR/$f"
    # A link could read any file the build can into the published site: refuse it, and anything
    # that still resolves outside the folder through a linked directory. (Every cd here runs with
    # CDPATH cleared and silenced: an inherited CDPATH could resolve a relative path in another
    # tree than the one cp reads, and makes cd print the directory.)
    if [[ ! -e "$src" && ! -L "$src" ]]; then
      echo "error: $FONTS_MANIFEST: '$f' is missing" >&2
      exit 1
    fi
    if ! single_link_regular_file "$src"; then
      echo "error: $FONTS_MANIFEST: '$f' is not a single-link regular file" >&2
      exit 1
    fi
    case "$(CDPATH='' cd -- "$(dirname -- "$src")" >/dev/null && pwd -P)/" in
      "$FONTS_ROOT"/*) ;;
      *) echo "error: $FONTS_MANIFEST: '$f' resolves outside the fonts directory" >&2; exit 1 ;;
    esac
    if [[ -e "$WORK/$NAME/$f" ]]; then
      echo "error: $FONTS_MANIFEST: '$f' would replace a file already in the site" >&2
      exit 1
    fi
    mkdir -p "$WORK/$NAME/$(dirname "$f")"
    cp "$src" "$WORK/$NAME/$f"
  done
  echo "served fonts: $(grep -cvE '^[[:space:]]*(#|$)' "$FONTS_MANIFEST") manifest lines from $PHOTOCRAFT_WEB_FONTS_DIR"
fi
# Every module a script in the site imports by a relative path must ship with it, next to that
# script: a missing one is a 404 that leaves the page on "Loading" (issue #17118).
imports=0
while IFS= read -r js; do
  while IFS= read -r spec; do
    [[ -n "$spec" ]] || continue
    if [[ ! -f "$(dirname "$js")/$spec" ]]; then
      echo "error: ${js#"$WORK/$NAME/"} imports $spec, which is not in the site" >&2
      exit 1
    fi
    imports=$((imports + 1))
  done < <(grep -oE "(from|import)[[:space:]]*\(?[[:space:]]*['\"]\.\.?/[^'\"]+['\"]" "$js" | sed -E "s/^[^'\"]*['\"]//; s/['\"]$//" | sort -u || true)
done < <(find "$WORK/$NAME" -type f -name '*.js')
echo "relative module imports: $imports, all in the site"
largest=0
while IFS= read -r file; do
  bytes=$(size "$file")
  [[ "$bytes" -le "$largest" ]] || largest=$bytes
  if [[ "$bytes" -gt "$MAX_FILE_BYTES" ]]; then
    echo "error: ${file#"$WORK/$NAME/"} is $bytes bytes, over the $MAX_FILE_BYTES-byte limit (Cloudflare's per-file cap is 25 MiB)" >&2
    exit 1
  fi
done < <(find "$WORK/$NAME" -type f)
echo "largest file in the site: $largest bytes (limit $MAX_FILE_BYTES)"
rm -f "$DIST/$NAME.zip"
(cd "$WORK" && zip -qr9 "$DIST/$NAME.zip" "$NAME" -x "$NAME/app/*.part-*" && zip -q0 "$DIST/$NAME.zip" "$NAME/app"/*.part-*)
echo "wrote $DIST/$NAME.zip"
ls -lh "$DIST/$NAME.zip"
