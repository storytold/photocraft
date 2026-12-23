#!/usr/bin/env bash
# One shard of the gate's tests: the gate's `shard-command` (.github/workflows/ci.yml). The gate's
# build job wrote one nextest archive per shard with `cargo xtask ci archive` (`shard-archives`), each
# holding only the test binaries that shard runs, the xtask binary and the shard plan
# (.config/nextest.toml). The shard extracts its archive and runs the test steps with
# `xtask ci tests --shard <k>` without building anything. The gate sets NEXTEST_ARCHIVE_FILE,
# GATE_SHARD and GATE_SHARDS.
#
# The build job balances the shards by recorded test times (.config/ci-test-times.tsv,
# xtask/src/shards.rs); a binary too heavy for one shard is split across shards by test filter.
#
#   ci-test-shard.sh              the shard runs its binaries
#   ci-test-shard.sh --gpu-shard  shard 1 runs nextest's `gpu` group on lavapipe, checked by
#                                 scripts/ci-gpu-lavapipe.py, then its share of the other tests (the
#                                 build job ran `ci archive --gpu-shard`); the other shards run the
#                                 rest of the other tests
set -euo pipefail

archive=target/nextest-archive
mkdir -p "$archive"
cargo nextest run --archive-file "$NEXTEST_ARCHIVE_FILE" --workspace-remap . --extract-to "$archive" --extract-overwrite -E 'none()' --no-tests=pass
xtask=("$archive/target/debug/xtask" ci tests --from "$archive" --shard "$GATE_SHARD")
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*)
    xtask=("$archive/target/debug/xtask.exe" ci tests --from "$archive" --shard "$GATE_SHARD")
    # UI tests can create droplet shortcuts even when the CLI tests are on another shard.
    cli="$archive/target/debug/photocraft-cli.exe"
    if [[ ! -f "$cli" ]]; then
      echo "::error::Archive is missing $cli" >&2
      exit 1
    fi
    PHOTOCRAFT_CLI="$(cygpath -aw "$cli")"
    export PHOTOCRAFT_CLI
    ;;
  Linux*)
    # The CLI may be excluded when no droplet consumers are selected.
    cli="$archive/target/debug/photocraft-cli"
    if [[ -f "$cli" && -x "$cli" ]]; then
      PHOTOCRAFT_CLI="$(realpath "$cli")"
      export PHOTOCRAFT_CLI
    fi
    ;;
esac

# The gate builds the real-file corpus tests in (PHOTOCRAFT_CORPUS_TESTS=1, xtask's CORPUS_FEATURES):
# They fail when the corpus is missing. Restore the verified GIMP fixtures from the build job,
# then use the existing checks and fetch the remaining pinned corpora.
if [[ "${PHOTOCRAFT_CORPUS_TESTS:-}" = 1 ]]; then
  if [[ "${1:-}" = --gpu-shard ]]; then
    "${xtask[0]}" corpus --ci-restore-gimp "$archive/target/gate-gimp-fixtures"
  fi
  "${xtask[0]}" corpus --all
fi

case "${1:-}" in
  "") exec "${xtask[@]}" ;;
  --gpu-shard)
    if [[ "$GATE_SHARDS" -lt 2 ]]; then
      echo "::error::--gpu-shard needs at least two shards, got $GATE_SHARDS"
      exit 1
    fi
    if [[ "$GATE_SHARD" = 1 ]]; then
      shopt -s nullglob
      icds=(/usr/share/vulkan/icd.d/lvp_icd*.json)
      if [[ ${#icds[@]} -eq 0 ]]; then
        echo '::error::Install mesa-vulkan-drivers and libvulkan1 before this check' >&2
        exit 1
      fi
      # Keep the executable and argument construction in this launcher. Python only checks the log.
      printf -v icd_list '%s:' "${icds[@]}"
      if WGPU_BACKEND=vulkan VK_ICD_FILENAMES="${icd_list%:}" "${xtask[@]}" --gpu 2>&1 |
          python3 scripts/ci-gpu-lavapipe.py; then
        gpu_status=0
      else
        statuses=("${PIPESTATUS[@]}")
        gpu_status=${statuses[0]}
        if [[ $gpu_status -eq 0 ]]; then
          gpu_status=${statuses[1]}
        fi
      fi
      # Then the shard's share of the other tests (the plan gave it a smaller one), outside the
      # lavapipe environment, also after a failed gpu group, so one run reports every failure.
      cpu_status=0
      "${xtask[@]}" --no-gpu || cpu_status=$?
      if [[ $gpu_status -ne 0 ]]; then
        exit "$gpu_status"
      fi
      exit "$cpu_status"
    fi
    exec "${xtask[@]}" --no-gpu
    ;;
  *)
    echo "usage: $0 [--gpu-shard]" >&2
    exit 2
    ;;
esac
