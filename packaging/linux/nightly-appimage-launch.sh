#!/bin/sh
# An extracted or integrated nightly AppImage also uses the nightly launch profile.
set -eu
app_dir="$(dirname -- "$(readlink -f -- "$0")")"

nightly_dir() {
  printf '%s/photocraft-nightly\n' "${XDG_DATA_HOME:-${HOME:?HOME is required}/.local/share}"
}

run_cli() {
  unset ARGV0 PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT
  # Match the nightly distro wrappers and pass explicit overrides through to the CLI.
  if [ "${PHOTOCRAFT_CONFIG_DIR+x}" != x ]; then
    PHOTOCRAFT_CONFIG_DIR="$(nightly_dir)"
    export PHOTOCRAFT_CONFIG_DIR
  fi
  if [ -n "${XDG_DATA_HOME:-${HOME-}}" ] && [ "$PHOTOCRAFT_CONFIG_DIR" = "$(nightly_dir)" ]; then
    PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT="$PHOTOCRAFT_CONFIG_DIR"
    export PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT
  fi
  exec "$app_dir/usr/bin/photocraft-cli" "$@"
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
  --launch-profile | --version | -V)
    unset PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT
    exec "$app_dir/usr/bin/photocraft-nightly-bin" "$@"
    ;;
esac

# The CLI relaunch inherits its settings. Clear the override only when both stages
# select the same default root. The desktop still validates the profile argument.
profile_root="$(nightly_dir)"
if [ "${PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT-}" = "$profile_root" ] &&
   [ "${PHOTOCRAFT_CONFIG_DIR-}" = "$profile_root" ]; then
  unset PHOTOCRAFT_CONFIG_DIR
fi
unset PHOTOCRAFT_NIGHTLY_APPIMAGE_CLI_DEFAULT
exec "$app_dir/usr/bin/photocraft-nightly-bin" \
  --launch-profile nightly-v1 --profile-root "$profile_root" -- "$@"
