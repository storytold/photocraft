# Scripting: what runs where, and how it is tested

PhotoCraft runs `.js` / `.jsx` automation scripts (`crates/script-js`) from **File › Scripts ›
Browse…** and **File › Scripts › Scripts Manager…** on the desktop. This page says how a script runs, what it can do so far, and what is
tested, platform by platform, so nobody mistakes a compile check for a test. Update it when a
platform gains a test run or a feature.

## What a script can do so far

- Write output with `$.writeln`. It shows in the **Script Output** window, with the message of a
  run that failed.
- Ask the user with `alert`, `confirm` and `prompt`. They open as the app's own dialogs, so the
  keyboard, screen readers and automation (`ui.inspect`, `ui.dialog.set`, `ui.dialog.confirm`,
  `ui.dialog.cancel`) handle them as any other. Their title always starts "Script: <name>", so a
  script's own title can't make one pass for the app's.
- Read `app.name`, `app.version`, `$.os`, `app.documents` and `app.activeDocument`, and set
  `app.activeDocument` to switch documents. `app.documents.add()` makes a document.
- Work with a document: its size and resolution, `resizeImage`, `resizeCanvas`, `crop`, `trim`,
  `flatten`, `mergeVisibleLayers`, `duplicate` and `close`; its `layers`, `artLayers` and
  `layerSets` (add, find by name, move, duplicate, merge, remove; name, visibility, opacity,
  blend mode, locks, bounds); text layers (`textItem`: contents, size, font, colour, position);
  `historyStates` and `activeHistoryState`; and `selection` (`selectAll`, `deselect`, `select`
  with a polygon, a selection type and a feather, `bounds`). Lengths are in the ruler unit, as
  `app.preferences.rulerUnits` says; a script may set that and `typeUnits`, and no other
  preference.
- Keep an `ActionDescriptor` of settings between runs with `app.putCustomOptions`,
  `getCustomOptions` and `eraseCustomOptions` (persistent ones in the preferences, the others until the app quits; at
  most 256 keys, 64 KiB a value and 256 KiB of persistent values).
- Ask the user for files and folders with `File.openDialog`, `File.saveDialog` and
  `Folder.selectDialog`, and save copies with `saveAs` and `exportDocument` (see Saves and the
  file system below).
- Build windows with ScriptUI (`new Window("dialog" | "palette", title)` and `add`): groups,
  panels, static text, buttons, checkboxes, radio buttons, edit fields, drop-down lists, list
  boxes, progress bars and sliders, with `onClick` and `onChange` handlers, `defaultElement` and
  `cancelElement`. A dialog's `show()` waits for the user and runs the handlers between events;
  it is one of the app's dialogs, titled "Script: <name>", and stays one dialog while a handler
  runs, its controls off meanwhile. Enter clicks the default button and Escape the cancel button
  (or closes the window). Automation lists its values (`ui.inspect`), sets them by control id and
  clicks a button with `ui.dialog.set` (`"field": "click"`), and `ui.dialog.confirm` clicks the
  default button. A palette doesn't wait: it shows over the canvas while the script goes on,
  updated by `update()` and `app.refresh()`, its controls only shown. At most 4,096 controls a
  run, nested at most 16 deep, and 256 MiB of palette updates.
- Each edit names the document it is for, so a tab the user switches or closes while the script
  runs can't make it edit another document. A run's edits of one document are one History step.

A busy run offers **Stop** after half a second, and each of a script's dialogs (ScriptUI's
included) has **Stop Script**, so a script that keeps asking can still be ended. While a script waits at its dialog, the
app runs no other command, as under any of its own dialogs; the automation channel included.
While the app is in another dialog (or another modal state, such as a pending crop), the script's
next command waits, as a click would; the app notices a run that ended meanwhile (its host died)
once it is out of that state.

`file.scripts.run` (`{"path"}` or `{"name", "source"}`) starts a run from the menus, a key or
the automation channel. An agent under a workspace policy can't start one yet: the policy refuses
`file.*` commands it doesn't list, and it judges answering a script's dialog as running a
script, so such an agent can't answer one either. `file.scripts.browse` of a `.js` or `.jsx` file
runs it the same way. The headless engine (`photocraft-cli`) has no script host, so
there the command fails and says the run needs the app.

## How a script runs

| Platform | How a script runs | Its limits |
|---|---|---|
| Linux | In a script host process of its own (`photocraft-script-host`, next to the app), started per run | Time (the app's watchdog); memory (the host's heap cap, `RLIMIT_DATA`, and the app polls resident size); process group stopped with the run |
| macOS | As on Linux | Time; memory by the heap cap and resident-size polling (the kernel enforces neither `RLIMIT_DATA` nor `RLIMIT_AS`) |
| Windows | As on Linux | Time; memory by the heap cap and resident-size polling (a job-object memory limit would need unsafe code); a job object ends the host with the app |
| FreeBSD | As on Linux | Time; memory by the heap cap and resident-size polling; process group stopped with the run |
| 32-bit systems | As above, with a 64 MiB script stack (256 MiB on 64-bit) and a 1 GiB memory limit (2 GiB on 64-bit), to fit 2 GiB of address space | As above |
| Web (wasm) | In a Worker of its own (`photocraft-script-worker`), started per run; the page checks every request the Worker makes as the desktop app checks a script host's (`isolate/web_job.rs`). Needs a cross-origin-isolated page (`packaging/web/README.md`); otherwise scripts stay off and say why | Time (the page counts it and terminates the Worker); memory (the Worker's heap cap, 1 GiB) |

**Isolation, not containment.** The host starts with an empty environment and the temporary
folder as its working directory. It runs with the user's rights: the separate process keeps a
crash, a runaway loop or a runaway allocation away from the app, but it is not a sandbox, and
a memory-safety bug in the script engine could reach what the user can.

**The memory limit.** Only the script host counts its allocations: once a run starts, an
allocation that would take its heap past the run's limit (less the script stack) fails at once.
Where the engine allocates fallibly (an `ArrayBuffer`, some strings) the script gets a
`RangeError`; anywhere else the host ends with a named memory failure. The app polls the host's
resident size as a second line. The app's own allocator is the system's, unchanged.

**Other limits.** The run's clock stops while the app answers a command or the user a dialog,
but a command answer may take at most 30 minutes and an open dialog at most 12 hours before the
run ends. A run may compute for 30 minutes in all. Commands, dialogs, output lines and window
updates together are capped in number per run, and output at 32 MiB. The app gives one run's commands at most 30
minutes of its own time.

A run may make at most 10,000 layers and 64 documents, counting every layer a duplicate copies.

**In the browser.** Each run gets its own Worker. The Worker posts its requests to the page and
waits for each answer in shared memory (`Atomics.wait`), so a run goes on where it was after a
command or a dialog, as on the desktop. The page checks every message: the command and its
parameters, dialogs, windows, the per-run bounds, and a Worker that sends while it should wait.
It counts the run's time from each message's arrival, with the clock stopped while the Worker
waits, so a hidden tab that draws no frames doesn't eat a run's time. It checks the limit each
time it polls the run (every frame while one runs) and terminates the Worker on the first poll
past it; while the page draws no frames, the Worker can compute past the limit until the next
one. Until then the page holds what the Worker sent, up to what a run may send (about 600 MiB at
most), and stops a Worker that sends more. A frame checks the Worker's messages for at most about 8 ms, so a large batch is spread over
frames. A crash in the Worker (a failed allocation, a stack overflow, an engine
panic) ends that run only. The Worker's stack in its memory is 64 MiB, as the script host's; the
browser's own call stack still limits how deeply a script nests, a little less deeply than on
the desktop. A command's result to a script holds at most 32 MiB there (the shared memory the
Worker reads it from): a larger one reaches the script as the command's error. A run's commands
go about one per frame, since the page reads the Worker's messages between frames.

A script reaches only the commands in `script-js/src/commands.rs`, each parameter checked by the
host and again by the app, and its commands go through the app's own command path
(`ui-egui/src/scripts.rs`): a run started through automation keeps automation's gates (the
app's and the engine's) for every command, and every run's commands are programmatic, as `engine.execute`'s are (they answer at once
and open no dialog).

**Nightly builds** carry only the app, so a script run there says the script host is missing.

## Building it yourself

The script host is a binary of the app's package (`apps/photocraft/src/bin`):
`cargo build -p photocraft` builds both, and the app finds the host next to itself. A
`cargo run -p photocraft` builds only the app, so run `cargo build -p photocraft` once first.

## What is tested

| Platform | Unit and integration tests (`photocraft-script-js`) | Script host process tests (`tests/it/isolate.rs`) | App tests (`ui-egui` scripts; the desktop service and the shipped host, `photocraft` `tests/it/script_host.rs`) | By hand |
|---|---|---|---|---|
| Linux x86_64 | CI (gate) and locally | CI (gate) and locally | CI (gate) and locally | Not yet |
| Windows x64 | CI (Windows unit and integration jobs) | CI (Windows integration job; the Unix-only ones are skipped) | CI (Windows unit and integration jobs) | Not yet |
| macOS | Not run on pull requests | Not run | Not run | Not yet |
| Windows ARM64 and x86 | Compile-checked only | Not run | Not run | Not yet |
| FreeBSD | Not run on pull requests | Not run | Not run | Not yet |
| Web (wasm) | The page's side (`isolate/web_job.rs`) on every platform, with a fake Worker; the Worker itself is built for wasm32 by the web build job | — | The web app's script service with a fake Worker (`photocraft-web/src/scripts.rs`) | Not yet |

The tests run scripts against a real session (`tests/it/dom.rs`, `tests/it/run.rs`), against hostile script hosts
that forge or flood messages (`tests/it/isolate.rs`), through the app with a fake script service
(`ui-egui/src/scripts/tests.rs`), and end to end through the host PhotoCraft ships.

## Saves and the file system

A script saves only to a file or folder the user chose in a dialog of that run. The app keeps
those choices and checks every save against them (`script-js/src/grants.rs`, held by the desktop
app's run, not by the script host). A chosen folder lets a script make new files right inside it,
but not replace a file that was already there: to overwrite one, the user must choose that file
in a save dialog. The check reads the path; it also refuses a target that is a link (or, on
Windows, a junction or other reparse point) and, on Windows, a name with an alternate data stream
(`photo.png:hidden`). A race remains: another program that swaps a granted file for a link
between the check and the write redirects the write. A script has no other way to touch the file
system, so it can't arrange that by itself.

In the browser a script can't save at all: the browser's file and folder pickers give back a bare
name (`out.png`), not a path, and a bare name grants nothing, so a save after the picker fails.

## The Scripts Manager

**File › Scripts › Scripts Manager…** keeps a list of scripts to run again without browsing for
them, in the preferences (`scripts.entries`). Load… adds `.js` and `.jsx` files; a file is read
again for every run, so editing it changes what runs. On the web, where a picked file has no path,
the list keeps the script's text (at most 256 KiB a script, 512 KiB in all, and 256 scripts).
Each script can have tags; the first is the `app.name` it sees when it runs from the list.

Everything the window does is a command: `file.scripts.manager` (the list),
`file.scripts.load`, `file.scripts.remove`, `file.scripts.setTags`, and `file.scripts.run` with
the script's `index`, so the command line and the control channel can do it too. An agent's
policy refuses them, as it refuses other File commands, and it may not set the list in the
preferences either: a script an agent put there would later run as the user's own.

## Scripts in actions

An action recorded while a script runs keeps the run as one step, `file.scripts.run` with the
script's file (or, for a script loaded on the web, its name and text): not the commands the script
ran, which would then run twice. A listed script is recorded by its file, never by its place in
the Scripts Manager or with its tags. A script whose text is larger than 256 KiB isn't recorded,
and Script Output says so. The recording goes on while the script runs, so the script is held to
it as any caller is: while it goes on, the script can't delete an action or start a recording of
its own. `actions.stop` from the script ends the recording with the steps recorded before the
script.

When the action plays from the Actions panel, it waits at the step until the script ends, then
goes on. The script's commands are history steps of their own, between the action's steps before
and after it: a script opens, switches and closes documents, which one history step can't span. A
script that fails ends the playback there with its error, and Stop in the Actions panel stops the
script too. Step by Step and Pause For wait after the step as after any other. A script step is
judged as running a script, so an agent whose policy may not run scripts can't play one either.
A script's commands run one after another on the interface, as their history steps need, so on
the desktop a long command in a script (a large filter, say) holds the window until it ends rather
than running in the background with a progress bar.

Where an action is played to its end before the answer comes back (`engine.execute` of
`actions.play`, the command line, an agent's headless engine), the step fails with its reason
rather than leaving a script running behind a reply that says the action finished.

A Photoshop `.atn` file has no PhotoCraft script step: Save Actions refuses an action that holds
one and names the step, and `"skipUnsupported": true` leaves it out on request.

## Scripts that check the app's name

`app.name` is "PhotoCraft" and `app.version` is "15.0.0", the scripting interface's
compatibility level, so version checks pass. A script run from the Scripts Manager sees its first
tag as `app.name` instead, for scripts written to check for another application's name.

## The Boa engine

Scripts run on Boa (`boa_engine`, MIT OR Unlicense), pinned exactly (`=0.22.0`, with `boa_gc`):
stopping a run relies on 0.22 treating every engine error as uncatchable
(`script-js/src/abort.rs`, whose tests check it). On a Boa security advisory: bump both crates
together, run `cargo test -p photocraft-script-js` (the abort and isolate suites are what a Boa
change breaks), and ship it as its own pull request. A script that breaks the engine still only
breaks its own host process.

## Still to do

- Run the tests on macOS and FreeBSD, and by hand on every platform.
- Try scripts by hand in a browser. A shared-memory channel both ways would let one frame take
  several of a run's commands there.
- Interactive palettes (their handlers don't run), and ScriptUI's `tabbedpanel`, `treeview` and
  `image` controls (adding one is an error; `iconbutton` is drawn as a plain button).
- Text file reads and writes for scripts, within the files the user chose in the run; the Action
  Manager (`ActionReference`, `executeAction`, `executeActionGet`) for the descriptor-based
  scripts; `doc.save()`.
