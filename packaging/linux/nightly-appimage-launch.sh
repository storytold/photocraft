#!/bin/sh
# An extracted or integrated nightly AppImage also uses the nightly launch profile.
set -eu
APPDIR="$(dirname -- "$(readlink -f -- "$0")")"

nightly_dir() {
  printf '%s/photocraft-nightly\n' "${XDG_DATA_HOME:-${HOME:?HOME is required}/.local/share}"
}

run_cli() {
  unset PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT
  # Match the nightly distro wrappers and pass explicit overrides through to the CLI.
  if [ "${PHOTOCRAFT_CONFIG_DIR+x}" != x ]; then
    PHOTOCRAFT_CONFIG_DIR="$(nightly_dir)"
    PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT="$PHOTOCRAFT_CONFIG_DIR"
    export PHOTOCRAFT_CONFIG_DIR PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT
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

# The bundled CLI can start this AppImage again with its inherited environment.
# Drop only the default we supplied when the desktop will use that same profile.
if [ -n "${PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT-}" ] &&
   [ "${PHOTOCRAFT_CONFIG_DIR-}" = "$PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT" ] &&
   [ "$PHOTOCRAFT_CONFIG_DIR" = "$(nightly_dir)" ]; then
  unset PHOTOCRAFT_CONFIG_DIR
fi
unset PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT

case "${1-}" in
  # The Launcher already named the profile. A plain version query uses no profile.
  --launch-profile | --version | -V) exec "$APPDIR/usr/bin/photocraft" "$@" ;;
esac
profile_root="$(nightly_dir)"
exec "$APPDIR/usr/bin/photocraft" \
  --launch-profile nightly-v1 --profile-root "$profile_root" -- "$@"
