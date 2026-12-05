#!/bin/sh
# An extracted or integrated nightly AppImage also uses the nightly launch profile.
set -eu
APPDIR="$(CDPATH= cd -- "$(dirname -- "$(readlink -f "$0")")" && pwd)"

run_cli() {
  # Match the nightly distro wrappers. An explicitly empty override disables settings.
  if [ "${PHOTOCRAFT_CONFIG_DIR+x}" != x ]; then
    PHOTOCRAFT_CONFIG_DIR="${XDG_DATA_HOME:-${HOME:?HOME is required}/.local/share}/photocraft-nightly"
    export PHOTOCRAFT_CONFIG_DIR
  fi
  exec "$APPDIR/usr/bin/photocraft-cli" "$@"
}

if [ "${1-}" = --cli ]; then
  shift
  run_cli "$@"
fi
case "${ARGV0:-}" in
  photocraft-cli | */photocraft-cli) run_cli "$@" ;;
esac

case "${1-}" in
  # The Launcher already named the profile. A plain version query uses no profile.
  --launch-profile | --version | -V) exec "$APPDIR/usr/bin/photocraft" "$@" ;;
esac
profile_base="${XDG_DATA_HOME:-${HOME:?HOME is required}/.local/share}"
exec "$APPDIR/usr/bin/photocraft" \
  --launch-profile nightly-v1 --profile-root "$profile_base/photocraft-nightly" -- "$@"
