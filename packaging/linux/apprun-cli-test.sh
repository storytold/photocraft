#!/usr/bin/env bash
# AppImage CLI selection, argument boundaries, stdio and exit status (#3385, #3176).
# No build or AppImage mount required; the bundled binaries are stand-ins.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
test_dir="$(mktemp -d)"
trap 'rm -rf "$test_dir"' EXIT
app_dir="$test_dir/PhotoCraft test.AppDir"
mkdir -p "$app_dir/usr/bin" "$app_dir/usr/share/applications"
cp "$HERE/AppRun" "$app_dir/AppRun"
printf '[Desktop Entry]\nType=Application\nName=PhotoCraft\nExec=photocraft %%F\n' \
  >"$app_dir/usr/share/applications/ai.storyteller.photocraft.desktop"
cat >"$app_dir/usr/bin/photocraft" <<'EOF'
#!/bin/sh
if [ "${1-}" = --launch-profile ] && [ "${PHOTOCRAFT_CONFIG_DIR+x}" = x ]; then
  printf 'nightly configuration override rejected\n' >&2
  exit 38
fi
printf 'gui\n'
for arg do printf '<%s>\n' "$arg"; done
EOF
cat >"$app_dir/usr/bin/photocraft-cli" <<'EOF'
#!/bin/sh
case "${1:-}" in
  mcp)
    IFS= read -r request
    printf '%s\n' "$request"
    printf 'cli stderr\n' >&2
    ;;
  --launch-desktop)
    printf '<%s>\n' "${PHOTOCRAFT_CONFIG_DIR-unset}"
    if [ -n "${APPIMAGE-}" ] && [ "${APPDIR-}" = "$(dirname -- "$TEST_NIGHTLY_APPRUN")" ]; then
      [ "$APPIMAGE" = "$TEST_NIGHTLY_IMAGE" ] || exit 39
      ARGV0="$APPIMAGE" exec "$TEST_NIGHTLY_APPRUN"
    fi
    exec "$(dirname -- "$0")/photocraft"
    ;;
  --exit-37) exit 37 ;;
  --settings) printf '<%s>\n' "${PHOTOCRAFT_CONFIG_DIR-unset}" ;;
  *)
    printf 'cli\n'
    for arg do printf '<%s>\n' "$arg"; done
    ;;
esac
EOF
chmod +x "$app_dir/AppRun" "$app_dir/usr/bin/photocraft" "$app_dir/usr/bin/photocraft-cli"
export APPIMAGE="$test_dir/PhotoCraft test.AppImage"
: >"$APPIMAGE"
export ARGV0="$APPIMAGE"
export XDG_DATA_HOME="$test_dir/data"

fail() { echo "FAIL: $*" >&2; exit 1; }

out="$("$app_dir/AppRun" --cli convert 'input file.png' '' '*.psd' --out 'output file.psd')"
expected=$'cli\n<convert>\n<input file.png>\n<>\n<*.psd>\n<--out>\n<output file.psd>'
[[ "$out" = "$expected" ]] || fail "CLI arguments changed: $out"
[[ "$("$app_dir/AppRun" --cli)" = cli ]] || fail "empty CLI invocation"

# The AppImage runtime exposes the original symlink name through ARGV0.
for argv0 in photocraft-cli ./photocraft-cli "$test_dir/with spaces/photocraft-cli"; do
  out="$(ARGV0="$argv0" "$app_dir/AppRun" --version)"
  [[ "$out" = $'cli\n<--version>' ]] || fail "CLI symlink not selected: $argv0"
done
out="$(ARGV0=photocraft-cli "$app_dir/AppRun" --cli --version)"
[[ "$out" = $'cli\n<--version>' ]] || fail "CLI selector not removed with a symlink"

request='{"jsonrpc":"2.0","id":1,"method":"initialize"}'
out="$(printf '%s\n' "$request" | "$app_dir/AppRun" --cli mcp 2>"$test_dir/stderr")"
[[ "$out" = "$request" ]] || fail "MCP stdin/stdout changed: $out"
[[ "$(cat "$test_dir/stderr")" = 'cli stderr' ]] || fail "CLI stderr lost"
status=0
"$app_dir/AppRun" --cli --exit-37 || status=$?
[[ "$status" = 37 ]] || fail "CLI exit status changed: $status"
[[ ! -e "$XDG_DATA_HOME" ]] || fail "CLI performed desktop integration"

# GUI invocations still forward all arguments; only a leading --cli is a selector.
out="$("$app_dir/AppRun" 'input file.png' --cli)"
[[ "$out" = $'gui\n<input file.png>\n<--cli>' ]] || fail "GUI arguments changed: $out"
[[ -f "$XDG_DATA_HOME/applications/ai.storyteller.photocraft.desktop" ]] || fail "GUI integration lost"
out="$(ARGV0=another-photocraft-cli "$app_dir/AppRun" mcp)"
[[ "$out" = $'gui\n<mcp>' ]] || fail "an unrelated filename selected CLI"

# The nightly launcher uses the same CLI entry points with independent settings.
install -m755 "$HERE/nightly-appimage-launch.sh" "$app_dir/AppRun"
mv "$app_dir/usr/bin/photocraft" "$app_dir/usr/bin/photocraft-nightly-bin"
ln -s ../../AppRun "$app_dir/usr/bin/photocraft"
export APPDIR="$app_dir"
unset PHOTOCRAFT_CONFIG_DIR
export XDG_DATA_HOME="$test_dir/nightly data"
out="$("$app_dir/AppRun" --cli --settings)"
[[ "$out" = "<$XDG_DATA_HOME/photocraft-nightly>" ]] || fail "nightly CLI settings: $out"
out="$(ARGV0=./photocraft-cli "$app_dir/AppRun" --version)"
[[ "$out" = $'cli\n<--version>' ]] || fail "nightly CLI symlink: $out"
out="$(PHOTOCRAFT_CONFIG_DIR='' "$app_dir/AppRun" --cli --settings)"
[[ "$out" = '<>' ]] || fail "empty settings override lost: $out"
out="$(PHOTOCRAFT_CONFIG_DIR="$test_dir/custom" "$app_dir/AppRun" --cli --settings)"
[[ "$out" = "<$test_dir/custom>" ]] || fail "explicit settings override lost: $out"
out="$(env -u HOME -u XDG_DATA_HOME PHOTOCRAFT_CONFIG_DIR="$test_dir/custom" "$app_dir/AppRun" --cli --settings)"
[[ "$out" = "<$test_dir/custom>" ]] || fail "explicit settings override required a default profile: $out"
out="$(printf '%s\n' "$request" | "$app_dir/AppRun" --cli mcp 2>"$test_dir/stderr")"
[[ "$out" = "$request" ]] || fail "nightly MCP stdin/stdout changed: $out"
[[ "$(cat "$test_dir/stderr")" = 'cli stderr' ]] || fail "nightly CLI stderr lost"
status=0
"$app_dir/AppRun" --cli --exit-37 || status=$?
[[ "$status" = 37 ]] || fail "nightly CLI exit status changed: $status"
out="$("$app_dir/AppRun" 'input file.png' --cli)"
expected=$'gui\n<--launch-profile>\n<nightly-v1>\n<--profile-root>\n'"<$XDG_DATA_HOME/photocraft-nightly>"$'\n<-->\n<input file.png>\n<--cli>'
[[ "$out" = "$expected" ]] || fail "nightly GUI profile or arguments changed: $out"
out="$("$app_dir/AppRun" --version)"
[[ "$out" = $'gui\n<--version>' ]] || fail "nightly GUI version route changed: $out"
# Stand in for the CLI starting the original AppImage with its inherited environment.
export TEST_NIGHTLY_APPRUN="$app_dir/AppRun" TEST_NIGHTLY_IMAGE="$APPIMAGE"
out="$("$app_dir/AppRun" --cli --launch-desktop)" || fail "nightly CLI could not relaunch the GUI"
expected="<$XDG_DATA_HOME/photocraft-nightly>"$'\ngui\n<--launch-profile>\n<nightly-v1>\n<--profile-root>\n'"<$XDG_DATA_HOME/photocraft-nightly>"$'\n<-->'
[[ "$out" = "$expected" ]] || fail "nightly CLI and relaunched GUI use different profiles: $out"
out="$(ARGV0=./photocraft-cli "$app_dir/AppRun" --launch-desktop)" || fail "nightly CLI alias could not relaunch the GUI"
[[ "$out" = "$expected" ]] || fail "nightly CLI alias and relaunched GUI use different profiles: $out"
# An explicit default is the same profile for both stages.
out="$(PHOTOCRAFT_CONFIG_DIR="$XDG_DATA_HOME/photocraft-nightly" "$app_dir/AppRun" --cli --launch-desktop)" ||
  fail "nightly CLI could not relaunch with the explicit default profile"
[[ "$out" = "$expected" ]] || fail "the explicit default was not used by both launches: $out"
# Without a mount the CLI starts its sibling. A CLI alias belongs to the first invocation only.
out="$(env -u APPIMAGE -u APPDIR "$app_dir/AppRun" --cli --launch-desktop)" || fail "extracted nightly CLI could not relaunch the GUI"
[[ "$out" = "$expected" ]] || fail "extracted nightly CLI and desktop use different profiles: $out"
out="$(env -u APPIMAGE -u APPDIR ARGV0=./photocraft-cli "$app_dir/AppRun" --launch-desktop)" || fail "extracted nightly alias could not relaunch the GUI"
[[ "$out" = "$expected" ]] || fail "extracted nightly alias and desktop use different profiles: $out"
out="$(env -u APPIMAGE -u APPDIR PHOTOCRAFT_CONFIG_DIR="$XDG_DATA_HOME/photocraft-nightly" "$app_dir/AppRun" --cli --launch-desktop)" ||
  fail "extracted nightly CLI could not relaunch with the explicit default profile"
[[ "$out" = "$expected" ]] || fail "the extracted explicit default was not used by both launches: $out"
out="$(APPIMAGE="$test_dir/other.AppImage" APPDIR="$test_dir/other.AppDir" "$app_dir/AppRun" --cli --launch-desktop)"
[[ "$out" = "$expected" ]] || fail "unrelated AppImage runtime affected extracted relaunch: $out"
status=0
PHOTOCRAFT_CONFIG_DIR='' "$app_dir/AppRun" >/dev/null 2>"$test_dir/stderr" || status=$?
[[ "$status" = 38 ]] || fail "an explicit GUI settings override bypassed nightly validation"
status=0
PHOTOCRAFT_CONFIG_DIR="$XDG_DATA_HOME/photocraft-nightly" \
PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT="$XDG_DATA_HOME/photocraft-nightly" \
  "$app_dir/AppRun" --launch-profile nightly-v1 --profile-root "$test_dir/custom" -- >/dev/null 2>"$test_dir/stderr" || status=$?
[[ "$status" = 38 ]] || fail "the CLI marker bypassed validation of a Launcher-supplied profile"
status=0
PHOTOCRAFT_CONFIG_DIR="$test_dir/custom" "$app_dir/AppRun" --cli --launch-desktop >"$test_dir/custom-out" 2>"$test_dir/stderr" || status=$?
[[ "$status" = 38 ]] || fail "a custom CLI profile silently launched the default desktop profile"
[[ "$(cat "$test_dir/custom-out")" = "<$test_dir/custom>" ]] || fail "the CLI lost its custom settings"
status=0
env -u APPIMAGE -u APPDIR PHOTOCRAFT_CONFIG_DIR="$test_dir/custom" "$app_dir/AppRun" --cli --launch-desktop >"$test_dir/custom-out" 2>"$test_dir/stderr" || status=$?
[[ "$status" = 38 ]] || fail "the extracted desktop accepted a mismatched custom profile"
[[ "$(cat "$test_dir/custom-out")" = "<$test_dir/custom>" ]] || fail "the extracted CLI lost its custom settings"
[[ ! -e "$XDG_DATA_HOME" ]] || fail "nightly AppImage performed desktop integration"

# Restore the stable fixture layout before checking both missing-CLI launchers.
rm "$app_dir/usr/bin/photocraft"
mv "$app_dir/usr/bin/photocraft-nightly-bin" "$app_dir/usr/bin/photocraft"
# Both launchers must fail visibly if an AppImage is missing the CLI binary.
rm "$app_dir/usr/bin/photocraft-cli"
for launcher in AppRun nightly-appimage-launch.sh; do
  install -m755 "$HERE/$launcher" "$app_dir/AppRun"
  status=0
  "$app_dir/AppRun" --cli --version >"$test_dir/missing-out" 2>"$test_dir/missing-err" || status=$?
  [[ "$status" != 0 ]] || fail "$launcher: missing CLI succeeded"
  [[ ! -s "$test_dir/missing-out" ]] || fail "$launcher: missing CLI launched the GUI"
  [[ -s "$test_dir/missing-err" ]] || fail "$launcher: missing CLI had no diagnostic"
done

echo "AppRun CLI selection ok"
