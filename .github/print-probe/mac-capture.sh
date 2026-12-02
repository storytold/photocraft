#!/usr/bin/env bash
# Only for the disposable hosted Mac. Target its newly created loopback queue.
set -euo pipefail
[[ $(uname) == Darwin && ${GITHUB_ACTIONS:-} == true ]]
export LC_ALL=C
queue="CraftProbe_${GITHUB_RUN_ID}_${GITHUB_RUN_ATTEMPT}"
results="$PWD/macos-results"
spool=$(mktemp -d "$RUNNER_TEMP/printcore-jobs.XXXXXXXX")
mkdir -p "$results"
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
uri="ipp://localhost:$port/ipp/print"
emulator="$(brew --prefix cups)/bin/ippeveprinter"
cups_tool="$(brew --prefix cups)/bin/ipptool"
attributes="$(brew --prefix cups)/share/cups/ipptool/get-printer-attributes.test"
[[ -r "$attributes" ]] || attributes=/usr/share/cups/ipptool/get-printer-attributes.test
[[ -r "$attributes" ]]
if /usr/bin/lpstat -p "$queue" >/dev/null 2>&1; then
    echo "Expected a new queue name" >&2
    exit 1
fi
"$emulator" -r off -n localhost -p "$port" -d "$spool" -k -f application/pdf -v "$queue" >"$results/ipp-printer.log" 2>&1 &
server=$!
created=false
cleanup() {
    if "$created"; then sudo -n /usr/sbin/lpadmin -x "$queue"; fi
    kill "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
}
trap cleanup EXIT
for attempt in {1..20}; do
    if "$cups_tool" -T 2 "$uri" "$attributes" >"$results/attributes.log" 2>&1; then break; fi
    kill -0 "$server"
    sleep 1
done
"$cups_tool" -T 3 "$uri" "$attributes" >"$results/attributes.log" 2>&1
sudo -n /usr/sbin/lpadmin -p "$queue" -E -v "$uri" -m everywhere -o printer-is-shared=false
created=true
/usr/bin/lpstat -v "$queue" | tee "$results/device.log"
grep -Fxq "device for $queue: $uri" "$results/device.log"
harness=shared/target/debug/examples/print_acceptance
verify=shared/crates/print/examples/print_acceptance/verify.py
"$harness" list | tee "$results/discovery.log"
grep -Fxq "$queue" "$results/discovery.log"
for case in baseline range; do
    ls -1 "$spool" >"$results/$case.before"
    "$harness" submit "$case" "$queue" 2>&1 | tee "$results/$case.log"
    for attempt in {1..90}; do
        if ! /usr/bin/lpstat -W not-completed -o "$queue" | grep -q "^$queue-"; then
            if python3 - "$spool" "$results/$case.before" "$results/$case.pdf" <<'PY'
import pathlib, sys
spool, before, output = map(pathlib.Path, sys.argv[1:])
prior = set(before.read_text().splitlines())
documents = [p for p in spool.iterdir() if p.is_file() and p.name not in prior and p.suffix.lower() == ".pdf"]
if len(documents) != 1:
    sys.exit(1)
data = documents[0].read_bytes()
if not data.startswith(b"%PDF-") or not data.rstrip().endswith(b"%%EOF"):
    sys.exit(1)
output.write_bytes(data)
PY
            then break; fi
        fi
        sleep 1
    done
    ls -l "$spool" >"$results/$case.files"
    expected=(1 2 3 4)
    if [[ $case == range ]]; then expected=(2 4); fi
    python3 "$verify" "$results/$case.pdf" "${expected[@]}" | tee "$results/$case.verify.log"
    grep -Fq "spooler=\"sent to $queue\"" "$results/$case.log"
done
ls -1 "$spool" >"$results/before-cancel.files"
"$harness" submit cancel "$queue" 2>&1 | tee "$results/cancel.log"
grep -q '^cancelled=' "$results/cancel.log"
ls -1 "$spool" >"$results/after-cancel.files"
cmp "$results/before-cancel.files" "$results/after-cancel.files"
