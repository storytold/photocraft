# Remote CLI command files

`photocraft-cli run --control 7878 --control-token-file control.token build.jsonl`
runs commands sequentially against a running `photocraft --control 7878` or
`photocraft-cli serve --port 7878`. Both sides need matching control credentials.
`--token-file` aliases `--control-token-file`; the existing
`PHOTOCRAFT_CONTROL_TOKEN` / `PHOTOCRAFT_CONTROL_TOKEN_FILE` inputs also work.
Connections stay on loopback. Remote run cannot be combined with local run flags.
A token (`PHOTOCRAFT_CONTROL_TOKEN`) together with a token file is a usage error (exit status 2).
On Unix, a token file must be readable only by its owner (for example, `chmod 600 control.token`).

Each UTF-8 JSONL line is an object with a nonempty `command`, optional object
`params` (defaults to `{}`), and optional `saveAs`. Other fields, blank lines,
empty files and duplicate capture names are errors. A UTF-8 byte order mark at the
start of the file is ignored. For example:

```jsonl
{"command":"file.new","params":{"width":64,"height":64}}
{"command":"layer.new.layer","params":{"name":"Ink"},"saveAs":"ink"}
{"command":"layer.renameLayer","params":{"layer":"$ink/layer","name":"Scripted ink"}}
```

`saveAs` captures the whole JSON command result. Names contain 1–64 ASCII letters,
digits or underscores. A string value `$name` inserts that captured JSON value;
`$name/field` selects a field with a JSON pointer (arrays use `/0`, escaped `~`
uses `~0`, escaped `/` uses `~1`). Substitution preserves numbers, booleans,
objects, arrays and null; it works recursively inside params, never object keys.
`$$name` becomes the literal `$name`. References occupy the entire string;
there is no interpolation, shell execution or expression evaluation.

All line shapes, reference syntax and capture ordering are checked before any
connection or command. A pointer's existence can only be checked once its result
has arrived. A failed reference, command or connection stops the script with its
line number. Earlier commands remain applied; this is not a transaction.
A lost reply may mean an edit completed: inspect state before rerunning. The
runner never retries a dispatched command. Server error text is kept out of local
errors because it can echo request data, in command refusals and in the handshake
alike; inspect server diagnostics when refused. A refused command may still have
applied part of its work (a cancelled job, for example). A refused control token
stops the script before any command is sent and says so without naming a line.

Results are printed as JSONL objects `{ "command": ..., "result": ... }`.
A command that completed but reports a failure (a failed action step, or a Batch
that was cancelled, ran out of script steps or could not write its error log) stops
the script after its result is printed; the error says the command on that line
completed. A cancelled Batch or RAW Save Images
(`file.rawSaveImages`) prints the partial result the app kept, which lists the files
it already wrote, and stops the script. As with local `run`, a direct `file.automate.batch` whose files merely
failed does not stop the script: its result lists them.

Registered engine commands run as background jobs that the runner polls, so a
long filter or Batch is not cut off by the 55 s limit of a single reply; the start
is sent once. A command that is not in the engine registry (a UI command) is one
waited call and ends with an uncertain outcome if it takes longer than 55 s.

Limits are 8 MiB per script, 4096 lines, 256 KiB per line, 64 levels of params,
256 captures, 8 MiB of substituted values per command and 8 MiB of captured
results per script.
The server's request/response budgets also apply. File access remains subject to
the control server's automation roots and command policy; see
[the control protocol](control-protocol.md).

Captured subtrees must also fit the params nesting limit at their insertion point.
Library callers must invoke synchronous remote runs from a dedicated thread outside
a Tokio runtime; an existing runtime returns a diagnostic rather than nesting one.
