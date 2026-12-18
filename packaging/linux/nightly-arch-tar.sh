#!/usr/bin/env bash
# Stage the PhotoCraft Nightly-only handoff for the Arch packager.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
source_tree="$1"
work="$2"
destination="$3"
basename="$4"
stage="$work/$basename"

mkdir -p "$work"
cp -R "$source_tree" "$stage"
mkdir "$stage/bin/.photocraft-nightly"
mv "$stage/bin/photocraft" "$stage/bin/.photocraft-nightly/photocraft"
# The app starts the script host from beside its own executable, so it goes there too, and doesn't
# take stable's bin/photocraft-script-host.
if [[ -e "$stage/bin/photocraft-script-host" ]]; then
  mv "$stage/bin/photocraft-script-host" "$stage/bin/.photocraft-nightly/photocraft-script-host"
fi
cp "$here/nightly-arch-launch.sh" "$stage/bin/photocraft"
chmod 755 "$stage/bin/photocraft"
tar -C "$work" -czf "$destination/$basename.tar.gz" "$basename"
echo "wrote $destination/$basename.tar.gz"
