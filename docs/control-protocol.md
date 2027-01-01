# Control protocol

Shape stroke defaults are drivable with `ui.set {shapeStroke: {width, align, cap, join,
miterLimit, dashes, dashOffset, opacity}}`; partial fields merge, null disables the stroke.
Values use the existing `shape.edit` names and units. The shape tools keep their own Fill and
Stroke colours: `tools.setColors` sets only the foreground and background, and there is no
setter for the tools' colours yet. `ui.inspect` exposes them as `toolOptions.shape_fill_color`
and `toolOptions.shape_stroke_color`, with `toolOptions.shape_stroke`, `stroke_width`, and
`strokeOptionsOpen`.
Stroke Options applies valid UI edits immediately; `strokeOptionsOpen` is whether the editor is
open, not an uncommitted document preview. Escape/outside clicks close it without reverting edits.
See [Shape stroke options](shape-strokes.md) for limits, preview and persistence behavior.

The desktop app listens on `127.0.0.1:<port>` (loopback only). Start it with a token file so the credential is not exposed in the process command line:

```sh
photocraft --control 7878 --control-token-file /private/path/photocraft-control.token \
  --automation-read-root /work/project --automation-write-root /work/project
```

If the file does not exist, PhotoCraft creates it with a fresh 256-bit token. On Unix the new file is mode `0600`; on Windows only your account and SYSTEM can open it. An existing file is reused; one that other accounts can read is refused (on Windows that includes Administrators, which files created by 0.24.6 or older usually let in: delete the file and PhotoCraft creates a new one). If neither a token nor token file is configured, PhotoCraft generates a token for that launch and writes it to standard error. `PHOTOCRAFT_CONTROL_TOKEN` and `PHOTOCRAFT_CONTROL_TOKEN_FILE` are the environment-variable equivalents. A flag wins over its variable and an empty variable counts as unset; with `--control` (or `PHOTOCRAFT_CONTROL_PORT`), a token together with a token file, from flags or variables, is a usage error (exit status 2). Without it no token is read, so the pair is ignored.

A control server that can't start (a port in use, a refused token file, a folder that can't be opened) stops the launch with exit status 2 when any of these flags is given (a script that needs the exit status passes one). With Allow Agent Control off (below) the app opens without it. When only variables ask for it, the app opens without the server and shows the reason in a notice and in the log file: variables can outlive the add-on that set them. That window starts no server of its own either, whatever Let Agents Connect, a saved Control Port or the ArtCraft Launcher's switch say, until the variables are fixed or removed and PhotoCraft is started again; Preferences › AI Integrations and Window › Agent say so.

### Without `--control`: the agents switch and Preferences › AI Integrations

An app started from the Dock, the Start menu or a file manager has no command line. It starts and stops the control server while it runs. With the suite's `AI-MCP` flag, ArtCraft Launcher › Settings › AI agents › *Let AI agents use Craft apps* is the one switch (for every Craft app; PhotoCraft looks at it every 2 s); without the flag, as before, a saved Control Port. Turning it on or off, or changing the port or folders in Edit › Preferences › AI Integrations, applies at once, with no restart.

| Preference | What it does |
|---|---|
| `integrations.connectAgents` (default off, not in the dialog) | Without the `AI-MCP` flag: serve agents on loopback without `--control`, and publish the connection (below). Set from a saved Control Port; with the flag only the launcher's switch counts |
| `integrations.controlPort` (default 0) | The port for that; 0 = any free port (clients read it from the connection file) |
| `integrations.readRoot` (default empty) | The agents' read folder; with `--control`, stands in for `--automation-read-root`. Empty: the default agent folder (below) |
| `integrations.writeRoot` (default empty) | The agents' write folder; with `--control`, stands in for `--automation-write-root`. Empty: the default agent folder (below) |
| `integrations.whenAppClosed` (default `launch`) | What `photocraft-cli mcp` does while agents may use the app but it is closed: `launch`, `headless` or `error` |
| `integrations.allowAgentControl` (default on, not in the dialog) | Off refuses `--control` too |

A file whose `controlPort` (1 to 65535) started the server at launch, as on `main` before the agents switch, loads with `connectAgents` on, so that keeps working without the flag. Started with `--control`, the app leaves the connection to the launch flags and the dialog says so; only `--control` (or `PHOTOCRAFT_CONTROL_PORT`) opens a port at launch.

With `--control`, each launch option, or its environment variable, wins over its preference; the two folders are decided separately (any `--automation-read-root` replaces the read folder). The same folder for both reading and writing shares one capability, as it does when given by flags, so an implicit save works there too. A folder named by a flag that can't be opened stops the launch (exit status 2), as before; one named by a variable does too when a flag is given (above). A folder named only in the preferences that can't be opened, or isn't an absolute path, is left out, so that direction of file access fails closed; the app still starts, prints the reason on standard error and shows it in a notice. Automation can't change the two folders (`prefs.set` refuses `integrations.readRoot`, `integrations.writeRoot` and the whole `integrations` section): an agent must not widen its own file access.

A folder left empty (and named by no flag) is the default agent folder, `Documents/ArtCraft/Agents/PhotoCraft` in the system's Documents folder (Windows, macOS, and Linux's XDG Documents folder, else `~/Documents`), created when first used; the same folder for both directions shares one capability. It comes from the suite's shared agent settings (craft-libs `craft-control`, `AgentSettings::folders`), so every Craft app has its own beside it. A default folder that can't be created is left out, so that direction fails closed. The MCP tool `agent_folders` tells an agent which folders it may use.

While agents may connect, the app keeps its token in its settings folder, in `agent-control.token`, exactly as `--control-token-file <settings folder>/agent-control.token` would (created mode `0600` with a fresh token when missing, reused otherwise, also when the port changes; delete it to get a new token). If that file can't be written or read (a read-only or full settings folder), agents can't connect and the dialog shows why. Otherwise the app publishes the connection beside it, in `agent-connection.json`, and removes it when the connection stops:

```json
{
  "version": 1,
  "pid": 41234,
  "port": 7878,
  "tokenFile": "/Users/me/Library/Application Support/Photocraft/agent-control.token",
  "app": "0.20.1 (8e9277e20, 2026-11-04)"
}
```

A local client reads that file, then the token from `tokenFile`, connects to `127.0.0.1:<port>` and authenticates as below. The file holds no secret. A `--control` launch publishes nothing: whoever started it chose the port and token.

On Windows and Linux the app removes the file when it quits. On macOS (quitting ends the process inside AppKit) and after a crash the file stays behind, naming a `port` nothing listens on: a client should treat a refused connection as "not running", and the next launch replaces or removes the file. Until then, another local program could be listening on that port. A program running as the same user can read the token file anyway, so this matters only against one that can listen on a loopback port but can't read that `0600` file (another user's, or a sandboxed app). A client must check that the process `pid` names is still running before it sends the token, and treat the file as stale otherwise. That check narrows the gap but doesn't close it: the pid can be reused, and the app can quit between the check and the connection. A client that must rule this out should not send the token on the strength of this file at all; it should use challenge authentication (below), which never sends the token to the listener, with no fallback to sending the token. `version` changes only with an incompatible format. The settings folder is the one that holds `config.toml` (see [Preferences](#preferences); `PHOTOCRAFT_CONFIG_DIR` moves it).

The first request on every TCP connection must authenticate. No other method is dispatched before this succeeds. There are two ways; a refused frame gets `{"ok": false, "error": "authentication required"}` and the connection is closed.

**Challenge authentication** (what `photocraft-cli mcp --bridge` uses) never sends the token, and the server proves it holds the token before the client reveals anything derived from it, so a process that took the port (the app is not running yet, or has exited) learns nothing:

```json
{"id": 1, "method": "auth.challenge", "params": {"clientNonce": "<64 hex: 32 fresh random bytes>"}}
{"id": 1, "ok": true, "result": {"serverNonce": "<64 hex>", "serverProof": "<64 hex>"}}
{"id": 2, "method": "auth", "params": {"proof": "<64 hex>"}}
{"id": 2, "ok": true, "result": {"authenticated": true}}
```

Both proofs are lowercase hex HMAC-SHA256, keyed by the token's 64 lowercase hex characters (as ASCII), over `<label>\n<clientNonce>\n<serverNonce>` with both nonces lowercase and `\n` a newline byte (0x0A). The label is `photocraft-control-v1 server` for `serverProof` and `photocraft-control-v1 client` for `proof`. The client checks `serverProof` and, when it does not match, closes the connection without sending `auth`. After a challenge only `auth {proof}` is accepted.

**Token authentication** is the original single frame, still accepted by the desktop app for scripts (the headless `photocraft-cli serve` refuses it, see [Headless server](#headless-server)):

```json
{"id": "auth", "method": "auth", "params": {"token": "<64 hexadecimal characters>"}}
```

It sends the token to whatever holds the port, so a client should use it only when it knows the app is the listener. PhotoCraft's own bridge never falls back to it.

Authenticate once per connection. A later `auth` or `auth.challenge` frame on the same connection gets `{"ok": false, "error": "already authenticated"}` and the connection keeps serving.

After the successful authentication reply, each request is one JSON line:

```json
{"id": 1, "method": "ui.inspect", "params": {}}
```

Each reply is one JSON line with the same `id`:

```json
{"id": 1, "ok": true, "result": { ... }}
{"id": 2, "ok": false, "error": "unknown tool `foo`"}
```

The desktop server waits up to 60 seconds for a reply. A request still queued at that deadline is rejected before dispatch; a timeout does not cancel work that has already started. The two timeouts read differently, both starting with `timeout`: a request that was never dispatched (still queued at the deadline) says `timeout: not run` and is safe to re-send, while `timeout: no reply in 60s` means the command was dispatched and may still be running and still apply, so check the document before re-sending it. The timeout error names the likely causes: the command may still be running, or the request was queued while the window was not drawing frames — on Wayland the frame update (and with it the control drain) only runs on compositor frame callbacks, so a display that is asleep or a fully occluded window makes every request time out while the app itself is healthy.

The transport is the framework's control server (`craft::automation::server` in craft-libs), and the handlers are in `crates/ui-egui/src/control.rs`. The MCP server (`photocraft-cli mcp --bridge 127.0.0.1:<port>`, crate `photocraft-automation`) wraps this same protocol. See [MCP bridge](#mcp-bridge) below.

## Methods

- `engine.execute {command, params}`: run any engine or UI command by id. Engine commands run directly with their default params and never open a dialog. Use `ui.menu.invoke` for menu-click behaviour, which opens a command's dialog when no params are given. `params` must be a JSON object (omit it or pass `null` for none); an array, string, number or boolean is an error naming the command, in every transport (control channel, `serve`, MCP and the CLI)
- `engine.commands {filter?}`: list commands with enablement; the `result` is a JSON array of command objects (see [Command list replies](#command-list-replies)). With `filter`, only the commands whose id, label or keywords contain it (ignoring case), as headless `serve` lists them
- `ui.inspect`: full UI state (tool, panels, views, dialogs, windows, window size). The menu tree is not included; use `ui.menu.list`. `gradientPicker` is `null` while closed and `{pos: [x, y]}` (screen points) while the gradient preset picker a right-click with the Gradient tool opens is open. `brushPicker` is `null` while closed and `{pos: [x, y], size: [w, h]?, list: {collapsed, filter, renaming, showName, showStroke, showTip, scale}}` while the Brush Preset picker is open (coordinates in screen points; `size` is the picker's content size once its corner grip was dragged, `null` before that, and the drag remembers both dimensions; the three `show*` flags pick the parts of each preset's card — at least one is always on; `scale` is the footer slider, 0.15–2 with 1 the standard, multiplying the cards' width and height — the heights stop at half size and the name and tip-size text hold their 1.0 size — and dropping the tips' size numbers at 0.40 and below; the parts and the scale are remembered across restarts, while the search, collapsed groups and a rename in progress are not). `views` has one entry per open document, in document order, with that document's front view: `zoom`, `center`, `rotation`, `flip_horizontal` (View › Flip Horizontal, that view's own) and `doc_size`. A document's other views (Window › Arrange › New Window) are not listed. `view` holds the View/Window/Type preferences: `screen_mode`, `extras`, `show` and `snap_to` flags, `arrange` (Window › Arrange layout), pixel aspect, font preview size, language options. `perf.timings.gpuInfo` holds the graphics adapter, backend, driver, the backend chosen at launch and why, the canvas renderer (`gpu`/`cpu`) and, after a device loss, `lost` (`help.systemInfo` returns the same as `info`). `perf.renderPath` says why the active document is drawn on the CPU: `current` is `null` on the GPU, else `{doc, kind, detail}` (`kind` is one of `overBudget`, `canvasTooLarge`, `compositorBuild`, `deviceLost`, `gpuError`, `unsupported`, `adjustPreview`, `viewTransform`, `softwareAdapter`, `cpuMode`; `detail` is the English reason, with the working set and budget for `overBudget`), and `history` holds the last 32 changes, oldest first (`{t, doc, kind, detail}`, `kind` `null` for back on the GPU, `doc` the changed document's id, or 0 for a change to every document). An adjustment dialog's CPU proxy preview has its own slot: `current` reports it (`adjustPreview`) only when neither the window nor the canvas has a reason, it isn't recorded while the whole window is off the GPU, and its history entries always have `kind` `adjustPreview`, with `detail` `null` when the preview stops using the proxy (never read as back on the GPU). `perf.timings.gpuFallback` is `current`'s `detail` as text. `perf.slowFrames` lists the last 64 frames over 50 ms, oldest first, each with its stages in ms: `t` (start), `frameMs`, `inputMs` (raw input to the UI build, commands excluded), `commandMs` and `command` (the last command run since the previous frame), `damageMs` (damage tracking and GPU memory budgeting), `compositeMs`, `uploadMs`, `gpuMs` (the GPU's own composite time, or `null`), `presentMs` (the previous frame's tessellation and submission, or `null`), `refresh` and `refreshPx` (the canvas redraw's kind and pixels) and `path` (`gpu` or `cpu`). The web build keeps them too (its clock is `performance.now()`) and logs them to the browser console
- `ui.inspect` › `panelMenus` (#31470) holds, by panel id, the panel menu rows of each panel in front that has rows of its own, as they stand after the last command: `{label, id, params?, enabled, checked}` for a command row (`ui.menu.invoke` runs the `id` with the `params`; `checked` is `null` for a plain action), `{label, enabled, entries, key?}` for a submenu and `{separator: true}`. The rows the dock adds to every panel (Tab Group, Close, …) are not listed.
- `ui.inspect.birdsEyeView` is read-only and `null` outside an H-before-mouse overview. While active it reports `{active, originalZoom, fitZoom, rotation, frame, center}`: zooms are screen points per document pixel, rotation is degrees, `frame` contains four screen-point corners, or is `null` when the overview began below the fit zoom and draws no frame, and `center` is the screen-point center of the area the release returns to. The actual `views` show Fit while the title and status keep the captured zoom until mouse release or Escape.
- `ui.set {tool?, panels?, dockTabs?, dock?, dockWidth?, colorPanel?, maskTarget?, vectorMaskTarget?, filterMaskTarget?, selectionMode?, zoom?, center?, rotation?, fit?, theme?, brushSize?, brushSection?, brushTab?, brushesView?, brushPicker?, brushPickerName?, brushPickerStroke?, brushPickerTip?, brushPickerScale?, selectionBrush?, gradientBlendMode?, gradientClassic?, shapeStroke?, useAlignedRendering?}`: change UI state; any other field is an error, checked before anything changes (`zoom` is the canvas zoom where 1 = 100%, one document pixel per physical display pixel, so a scaled display doesn't magnify the image; `theme` is `pro`, `proMedium`, `studio`, `studioLight` or `classic`; `selectionMode` is the selection tools' options-bar mode, 0 New, 1 Add, 2 Subtract, 3 Intersect; `brushSection` indexes the Brush Settings sections, `brushTab` 0 = Brush Settings, 1 = Brushes; `brushesView` is `list` or `grid` for the Brushes panel; `brushPickerName`, `brushPickerStroke` and `brushPickerTip` are the Brush Preset picker's card parts (booleans, at least one on), and `brushPickerScale` its footer card-scale slider (0.15 to 2, 1 the standard); `selectionBrush` is `{mode?, opacity?, size?, hardness?, overlayColor?}`, the Selection Brush's options bar: `mode` `add` or `subtract` (subtract needs a selection, as the greyed button does), `opacity` 1 to 100, `size` 1 to 5000 px and `hardness` 0 to 100 %, set on the tool's own brush also while another tool is active, and `overlayColor`, the gear's Overlay Option colour (`blue`, `green`, `chartreuse`, `yellow`, `orange`, `red`, `magenta`, `purple`, `indigo`, `fuchsia`, `seafoam`, `white`, `black`; `magenta` by default), and `ui.inspect` reports them as `selectionBrush`; `brushPicker` is `[x, y]` in screen points to open the Brush Preset picker there (as a right-click with a painting tool does) or `null` to close it, and picking a preset in it is `tools.setBrush {"preset": name}`; `dock` is `{order: ["layers", …], heights: {"properties": 180}, collapsed: ["color"], tabOrder: {"layers": ["Paths", "Layers", "Channels"]}}`, the right-dock groups top to bottom, their heights in points, the groups collapsed to their tab strip and each group's tab order left to right by panel name (a group left out keeps its default order, unknown names are ignored and tabs not listed follow in their default order; `dockTabs` keeps indexing tabs in a fixed legacy order, which is each group's default order except for the Brushes group, where 0 is always Brushes and 1 Brush Settings although the built-in workspaces list Brush Settings first; `ui.inspect` reports `dockTabs` in the same indices); `dockWidth` sets the whole end dock's width in points, requested within 250..max(520, window width − 400): the change from the current width is shared equally among the columns, within their minimums and iconic caps (a column that reaches one passes the rest to the others), so those determine the achieved model width; `dockWidth` is the requested model width, and in a window too narrow for it, in either layout, the drawn dock may be narrower, clipped to its panel so the toolbar and the canvas's 200 points stay clear, and it is drawn at the stored width again when the window grows; `colorPanel` is `{background?, mode?, ramp?, webSafeRamp?}`, merged into the Color panel's state: `background` is whether it edits the background colour, `mode` its panel-menu display (`hueCube`, `brightnessCube`, `colorWheel`, `grayscaleSlider`, `rgbSliders`, `hsbSliders`, `cmykSliders`, `labSliders` or `webColorSliders`), `ramp` the colour ramp under the sliders (`rgbSpectrum`, `cmykSpectrum`, `grayscaleRamp` or `currentColors`) and `webSafeRamp` Make Ramp Web Safe; `maskTarget` targets the active layer's mask, which, like Photoshop, swaps in the foreground/background pair kept for masks (white/black until one is picked) and swaps the pixels' pair back when the pixels are targeted again; `filterMaskTarget` targets the active smart object's filter mask (an error without smart filters), so painting, fills, filters and adjustments edit it (`"target":"filterMask"`) while Move and Edit › Transform still act on the smart object)
  - `misspelledWords` is the words Check Spelling as You Type underlined in the last canvas pass, as `[start, end]` character ranges of the edited text in text order (end exclusive); a misspelled word with nothing drawn under it (on an overset line of a paragraph box, or past the end of a path) is not listed; empty without a type edit, with the preference off, or when the last pass drew for another layer, document or edit. Ignore All removes a word from it.
  - `typeTransform` is `null` outside a temporary Ctrl/Cmd Type-tool drag. During a drag it reports its source document/revision, original affine, oriented `frame` (layer, local bounds, document-space corners and pivot), and captured `gesture`. Drive it with `ui.pointer` and `command: true` at `down`; `move`/`up` may release the modifier. The document/history remain unchanged during preview, and `up` applies one `type.edit` within `textEdit`'s session. Pressing Escape during the drag cancels only the preview. This pointer state is never restored from saved UI state.
- `ui.menu.invoke {id, params?, wait?}` / `ui.menu.list`: activate a menu item by id; list the menu tree. A menu item that starts a background job (a filter without a dialog, such as Blur More) replies with the job's result once it has been applied; with `"wait": false` the reply is `{job, pending: true}` at once. Window ends with the open documents as `window.document.<index>` (tab order, the active one checked, #2991); invoking one brings that document to the front and replies `{document: index}`. Camera Raw and the full-window workspaces (Liquify, Content-Aware Fill, Filter Gallery, Adaptive Wide Angle) are modal: while one is open, `ui.menu.invoke` refuses every other menu item ("menu command is unavailable while a modal dialog is open") and accepts only that workspace's own `{"ui": {...}}` requests (`filter.liquify`, `edit.contentAwareFill`, `filter.filterGallery`, `filter.adaptiveWideAngle`, `filter.cameraRaw`; `params` must hold only the `ui` object), so finish it with `{"ui":{"commit":true}}` or `{"ui":{"cancel":true}}` first. Those requests are refused too while a dialog, an unsaved-changes prompt or a crop that blocks the command is open: resolve that first, then commit or cancel the workspace. `ui.menu.list` reports the same gate: an item the modal state refuses is listed with `enabled: false`. A click without `params` on an item `ui.menu.list` lists with `enabled: false` is refused with `errorCode: "command_disabled"` and the reason the menu greys it, as a click on the greyed row does nothing; it opens no dialog (#26187). A check item's `checked` is `true` or `false` (`null` for a plain item); an item that draws the dash in place of its check (a View › Show item that is on while Extras is off hides it; Guides and Pattern Preview Tile Bounds keep their check) is listed with `checked: true` and `mixed: true`. `engine.execute` is not a menu click and is not gated
- `ui.menu.invoke {id: "view.compareWithOriginal", params: {on?, view?, position?}}` (#28252, #28253, View › Compare with Original) shows the opened image left of a line across the active document's canvas and the current one right of it. Without parameters it toggles; without `on`, `position` or `view` starts the mode when it is off and leaves it on when it is on. `position` puts the line at that share of the canvas's width (0 is its left edge, 1 its right one). `view` is `leftRight` (the first use's), `topBottom` (the opened image above a level line, whose `position` is a share of the canvas's height from its top) or `single` (the opened image alone, without a line: `position` is refused and reads `null`); it is kept in the preferences for the next use, also with `on: false`, and puts another view's line at the image's centre. It answers `{on, position, view}`, which `ui.inspect` lists as `compareSplit`. A document whose color mode or bit depth differs from the one it was opened with, or that is in Indexed Color or Bitmap, always shows `single` (#28254): the answer then says so in `view`, gives the reason in `singleOnly` (`colorModeChanged`, `bitDepthChanged` or `colorMode`), a split `view` is refused, and the kept view does not change. While it is on, most commands are refused with `command_disabled`. These run: Close, Save, Save As, Save a Copy, `layer.smartObjects.saveContents` (what Save does in an Edit Contents document), Exit and the recent files; a desktop save, a Close of another document or an opened document ends the mode first when a script for that Script Events event (Save Document, Close Document, Open Document, or all events) is bound, since the script's steps run past this rule; Search; the Help and Window menus without Arrange and Workspace; the View menu without Proof Setup, Pixel Aspect Ratio, 32-bit Preview Options, Fit Artboard on Screen, Pattern Preview, Clear Slices and the screen mode entries (guides stay editable, and the `F` key changes the screen mode); picking a tool, which ends the mode unless it is the Hand or Zoom tool; and the `tools`, `swatches`, `prefs` and `document` commands and those that only read, without `document.openBefore`. While a selection floats, a reading command that would drop it first (`document.pixel`, `document.inspect`) is refused too.
- `ui.set` also accepts `gradientBlendMode` (a layer blend mode name, such as `Difference`) and `gradientClassic` (boolean) for the Gradient tool options bar.
- `ui.set {useAlignedRendering: bool}` sets the shape tools' and the Pen's one Align Edges checkbox (on by default and after Reset Tool): a drag lands on whole pixels and the next shape layer gets Align Edges. `ui.inspect` reports it as `toolOptions.useAlignedRendering`; that is the tool option, not the selected layer's flag, which the options bar shows and edits while a shape layer is selected. A layer's own flag is read with `shape.info` and changed with `shape.edit {layer, useAlignedRendering}` (through `engine.execute`); see [Align Edges](pixel-aligned-strokes.md).
- `ui.set` also accepts `statusInfo` (the status bar item next to the zoom field), `marqueeStyle` (`normal`, `fixedRatio`, `fixedSize`; the size stays as the options bar's Style dropdown leaves it) and `marqueeSize` (`[width, height]` within the style's range), `actionsPanel` (an object patching `buttonMode` and `collapsed`), `presetBrowsers` (`{<panel>: {view, zoom}}`, each patching that preset panel's browser), `toolbarColumns` (1 up to the number of toolbar cells: the toolbar column's width in tool columns), `recentView` (`grid` or `list`, the Home screen's recent files) and `toolPresetPicker` (`true` opens the tool preset picker under the options bar's tool icon and is refused while the options bar is off, the Home screen is up or an edit is open, `false` closes it). An edit here is a pending crop that was drawn or changed (not one that only a ratio, a size or a tool preset fitted), text being typed, or an open transform box (Free Transform, its warp mode, Content-Aware Scale): commit or cancel it, then send `true` again. The edit is checked as it is before the request, so a patch that also selects another tool (which would end a pending crop) is refused too and applies none of its fields: send the tool in one call, then `toolPresetPicker: true` in the next. An edit that starts while the picker is open closes it. `marqueeStyle` and `marqueeSize` set the Rectangular or Elliptical Marquee when it is the tool (or the request's `tool`) and both of them otherwise (a size alone is refused then if their styles differ); `ui.inspect` reports each marquee's values under `toolOptions.rect_marquee` and `toolOptions.ellipse_marquee`. `ui.inspect` reports `statusInfo` and `toolPresetPicker` (`open`, `currentToolOnly`, the `presets` it lists, each `{name, tool}`, and `size`, `{width, height}` in points the last time it was shown, or `null`); a row is applied with `ui.click {"label": "<preset>, <tool>"}`, its accessible name (e.g. `Radial Gradient, Gradient Tool`). The Tool Presets panel names its rows the same way, so close that panel first: a label more than one shown control has is refused.
- `ui.set` also accepts `moveShowTransform` (boolean), the Move tool's Show Transform Controls checkbox (`ui.inspect` › `toolOptions.move_show_transform`). With Move active and the controls visible, a primary `ui.pointer` down on a handle or in the rotation zone starts the same Free Transform session as the canvas, framing all selected non-Background layers. A `down` and `up` at one point there, with no `move`, opens the session with the box unchanged, at every zoom, with two exceptions: while selected pixels are floating the click stays with the Move tool, no session opens and the pixels keep floating; and where Free Transform is refused the click, like a drag, opens no session. The locked-layer alert shows when the Background is selected together with another layer, or when a lock stops the transform of a layer the box would move (such as a lock on another selected layer, on a linked one or on a layer inside a selected group, or one inherited from a group). `move` and `up` drive the existing preview; `ui.key {"key":"Enter"}` commits one "Free Transform" history step for an edited box. Enter or Escape on a box left unchanged closes the session and adds no history step, except that Enter on a lone smart object adds one "Free Transform" step with the layer unchanged, as the reference does (Escape adds none); this holds when the smart object itself is transformed, not when a targeted unlinked layer mask, alpha channel or Quick Mask opens a session of its own, which closes without a step. A press inside the box keeps the ordinary Move behavior, except within 11 screen pixels of a corner or middle handle, where it scales as on the handle (not in rotated views, nor around a box 47 screen pixels or less on a side). Hidden or disabled controls do not start a transform. An invalid value rejects the whole `ui.set` request before any fields change.
- `ui.set` also accepts `objectShowAllObjects` (boolean), the Object Selection tool's Show all objects toggle (`ui.inspect` › `toolOptions.object_show_all_objects`): every object the Object Finder detects is tinted at once in the Overlay Options' colour and opacity, a preview that changes nothing in the document. A switch to another tool turns it off.
- `ui.set` also accepts `camTransformOnDrop` (boolean), the Content-Aware Move tool's Transform On Drop checkbox: a drop then puts a scale/rotate box on the patch (`ui.inspect` › `camTransform`: its document/revision, drag `offset` and `frame`), driven with `ui.pointer` (handles as Free Transform's; outside the box rotates), committed with `ui.key Enter` (one `paint.contentAwareMove` with `scaleX`, `scaleY`, `rotate`) or dropped with `Escape`.
- `ui.set` also accepts `tileGrid` (boolean), a developer overlay of the active layer's storage tiles: the tile grid over the document, every stored tile filled and labelled `tx,ty`, tiles with identical pixels in a shared colour and unique ones in blue. It has no menu item and View › Extras doesn't hide it. `ui.inspect` reports it as `view.tile_grid`.
- While a type edit is open, `view.extras` without parameters hides or shows that edit's selection highlight and the line under its text, as Ctrl/Cmd+H does, and replies `{typeEditMarks: bool}` (whether they show now); View › Extras stays as it is. With `{on: bool}` it sets View › Extras, also during an edit.
- `ui.set` also accepts `strokeTrace` (`true`, `false`, `"stderr"` or `"off"`): turn the stroke latency trace on or off at runtime; each stroke's summary is in `ui.inspect` `perf.strokeTrace`. A CSV file of every frame is set only at launch (`PHOTOCRAFT_STROKE_TRACE=<file.csv>` / `--stroke-trace <file.csv>`): the control channel doesn't write files outside the automation write root
- `ui.set` also accepts `layerFilter` (#5048), the Layers panel filter row: `{by?, kinds?, name?, effect?, mode?, attribute?, color?, smart?, on?}`, any subset. `on` is the row's on/off switch (#18186): `false` lists every layer and keeps the other fields as they are, `true` filters by them again. `by` is `kind`, `name`, `effect`, `mode`, `attribute`, `color`, `smartObject`, `selected`, `artboard` or `group` (the filter-type dropdown); `kinds` lists the Kind toggles that are on (`pixel`, `adjustment`, `type`, `shape`, `smart`); `name` matches part of a layer name, ignoring case; `effect` (#10880) is `bevelEmboss`, `stroke`, `innerShadow`, `innerGlow`, `satin`, `overlay` (Color, Gradient or Pattern Overlay), `outerGlow` or `dropShadow`, and lists the layers with that effect turned on; `mode` is one of the 27 layer blend modes (`Multiply`, `Screen`), not Pass Through, which the Mode list doesn't offer (#10878); `attribute` (#10881) is `visible`, `locked`, `empty`, `linked`, `clipped`, `layerMask`, `vectorMask`, `layerEffects` or `advancedBlending`, or one of their opposites `notVisible`, `notLocked`, `notEmpty`, `notLinked`, `notClipped`, `noLayerMask`, `noVectorMask`, `noLayerEffects`, `noAdvancedBlending`; `color` is a layer colour label id (`none`, `red`, `orange`, `yellow`, `green`, `seafoam`, `blue`, `indigo`, `magenta`, `fuchsia`, `violet`, `gray`; #5898); `smart` lists the Smart Object toggles that are on (`linked`: linked to a file, `missing`: linked to a file that was not there when the app last looked, `embedded`). Kind, Name and Smart Object filter only once a toggle is on or text is typed; Effect, Mode, Attribute and Color always filter, by Bevel & Emboss, by Normal, by Visible and by no colour at first, as in Photoshop. Artboard has no field of its own: it lists the artboards that hold the selected layers, with everything inside them (closed groups stay closed), and does not filter when nothing is selected or a selected layer is in no artboard. Selected (#10882) has no field of its own: picking it with the switch on takes the layers selected at that moment as its set (picked while the switch is off, it takes none until the switch is turned on, which takes the selection at that time), and it lists that set (a snapshot: a later selection change, a click on a listed row included, doesn't change it; picking another type and Selected again takes a new one), each layer without the groups and artboards that hold it; with nothing selected it lists none and the panel says "No layers match the filter." (as any filter that lists nothing does). The set is the document's `isolatedLayers` (`document.inspect`): Select › Isolate Layers (`select.isolateLayers`) is this type. In the app it switches the active document's filter to Selected with the current selection and turns the switch on; with `{"on": false}`, or without `on`, while the filter is Selected and on, it drops the set and switches the filter off, keeping the Selected type (with another type, or with the switch off, `{"on": false}` only drops the set and leaves the filter and its switch as they are) (turning the switch on again takes a new snapshot). Taking a set needs an active layer; `{"on": false}` needs only a document, so with no layer selected the panel still drops an old set, and Selected switched on then lists none. Its reply is `{isolated, layers}` (the set's layer ids). Group (#10883) has no field of its own either and filters at once: it lists every group that is not an artboard with everything inside it (the groups inside an artboard too), and hides the layers that are in no group; each group stays open or closed as it is. Fields left out keep their value; a bad one is an error and changes nothing. The filter belongs to the active document (#10877): each open document keeps its own, a new or opened document starts with Kind and nothing on, closing a document drops its filter, each keeps its own switch, and none is saved; `layerFilter` without an open document is an error. A patch deselects the selected layers the new filter hides, as an edit in the panel does; when an automation policy refuses that selection change, the filter stays as it was and the request changes nothing. `ui.inspect` reports the active document's filter in `layerFilter` (`on`, `by`, `kinds`, `name`, `effect`, `mode` as the blend mode's key such as `multiply`, `attribute`, `color`, `smart`).
- `select.allLayers` (Select › All Layers) selects only the layers the Layers panel lists while its filter is on (#27747), also through `engine.execute` and in an action step played in the app; switch the filter off (`ui.set {layerFilter: {on: false}}`) to select every layer. Without the app (`photocraft-cli`) it always selects every layer but the Background.
- `select.findLayers` (#10884, Select › Find Layers) filters the Layers panel by Name and selects none of the matches; as with any filter, a selected layer the filter hides is deselected (#10879). With `name` it sets the Name text; without it the text is kept. Through `engine.execute` or an action step that is all; through the menu, the shortcut or `ui.menu.invoke` without `name`, the Layers panel is also shown and its Name field takes the keyboard focus with the text selected (unless Filter Options › Hide hid the filter row, which stays hidden). The reply lists the ids of the layers the Name text matches in `selected` (ignoring case, with the spaces around it: a blank text lists every layer, a text nothing matches none) and the Name filter applied in `layerFilter` (`{by: "name", name}`).
- A group or artboard in the Layers panel filter's Selected set (`layerFilter` `by: "selected"`, `select.isolateLayers`) is listed with everything inside it, closed groups' layers included (#27796). `isolatedLayers` in `document.inspect` holds only the layers that were selected, not what they contain.
- `ui.set` also accepts the Histogram panel: `histogramPanel` `{view?, channel?, showChannelsInColor?, showStatistics?, source?}` (any subset, kept with the preferences): `view` is `compact`, `expanded` or `allChannels`; `channel` is `composite`, `red`, `green`, `blue`, `cyan`, `magenta`, `yellow`, `black`, `a`, `b`, `luminosity` or `colors` (one the document's mode lacks shows as its composite); `source` is `entireImage`, `selectedLayer` or `adjustmentComposite` (Entire Image is counted when the document has one layer, or when no adjustment layer is selected for Adjustment Composite; Compact View counts the chosen source too, it only has no Source menu). `histogramRange` is `[from, to]` (levels 0..255) or `null`: the dragged tonal range whose Count and Percentile the statistics show. `histogramRefresh: true` is Uncached Refresh: the current state is recounted at cache level 1. `ui.inspect` › `histogram` reports the options, the channel and source as they apply, the channels the document offers, whether the shown histogram is `current` (counted for the document's revision, source and cache level the panel wants now), its `cacheLevel`, `maxCacheLevel` (Preferences › Performance › Cache Levels), `preview` (an adjustment's preview is counted) and `stats` (`mean`, `stdDev`, `median`, `pixels`, `level`, `count`, `percentile`, `clipped` percent at 0 and 255). Histograms are counted while the panel is shown.
- Each painting tool keeps its own brush, as in Photoshop: `tools.setBrush` and `ui.set {brushSize}` change the active tool's brush, and switching tools swaps in that tool's own (size, hardness, mode, opacity, flow, dynamics, smoothing). A tool used for the first time starts from the brush in hand. The colours, the erase flag and the stroke seed stay shared. So `ui.set {tool: "eraser", brushSize: 12}` sets the Eraser's size, and `ui.set {tool: "brush"}` afterwards brings the Brush's own size back.
- For pixel-layer destinations, Clone Stamp and Healing Brush source slots remember the picked document and layer. A paint command uses the picked slot when both `source` and `offset` are omitted or null. Current Layer then reads the picked pixel layer even after switching destination layers. A non-null `source` or `offset` instead selects coordinates in the destination document, ignoring the slot's document and layer; Current Layer reads the destination surface unless `sourceLayer` selects another layer in that document. Null optional coordinates do not select this explicit-coordinate path.
  A paint command's `sourceLayer` overrides the sampled layer for Current Layer and cross-document Current & Below sampling; without an override, slot-based sampling uses the picked layer. If the sampled layer has no pixel surface (such as a group or adjustment layer), Current Layer falls back to the destination surface for a same-document source and returns an error for a cross-document source; it does not sample the non-pixel layer itself. Current & Below composites the destination layer and everything below it for a same-document source; for a cross-document source it composites the picked source layer (or `sourceLayer` override) and everything below it. All Layers reads the entire sampled document composite.
  Alt-click in one open document, switch tabs, and paint in another to clone across documents. Clone Stamp requires matching document color modes; Healing Brush additionally allows Grayscale on either side. Compatible cross-document colors use the document ICC profiles through the CMS. `cloneSource.set {"source":[x,y],"document":index}` selects an open source document explicitly; `cloneSource.list` reports its current index and `documentId`. A closed source document or deleted sampled layer returns an error until a new source is picked. Empty slots do not reuse an earlier slot's coordinates. Source canvas coverage is retained independently of stored alpha: no-alpha pixels inside the canvas are opaque, including black; pixels outside it do not paint. Wrapped sampling repeats the source canvas. Opaque destination surfaces retain their original native format after blending. Cross-document mask/channel destinations return an unsupported-target error instead of sampling the wrong document.
  Both source overlays honor Pattern Preview. Unsupported cross-document mask/alpha-channel gestures have no source overlay. Healing Brush excludes absent source pixels from its solve and paint coverage, independently of alpha reconstructed by the solver.
- Clone Source X/Y are signed document-pixel offsets, using the existing `source - destination` convention. The panel derives the current preview/stroke pairing without anchoring it on hover. `cloneSource.list` exposes `anchor` (persistent Aligned pairing), `lastAnchor` (most recently used successful pairing), and `offset` (source minus that last reference). Unaligned strokes update the readout while restarting at the sample point each time; failed or canceled strokes do not commit a pairing. To edit the offset shown for a preview, use `cloneSource.set {"offset":[dx,dy],"anchor":[destinationX,destinationY]}`; without an explicit anchor an edit uses the last reported reference, then the existing aligned reference or sample point. Source picking clears both anchors; resetTransform retains them. Null optional coordinates are omitted consistently in mapping and source-document selection. Invalid coordinates, slot indexes, and oversized transformed sampling windows return errors without painting.
- Brush Pose's `pose.overrideTiltX` and `pose.overrideTiltY` are independent booleans. For example, `engine.execute {"command":"tools.setBrush","params":{"pose":{"enabled":true,"tiltX":45,"overrideTiltX":true,"overrideTiltY":false}}}` fixes X at 45° while Y follows the stylus. Pose tilts are degrees (±90); the Brush Settings panel displays percentages (±100). Old stored `overrideTilt` values migrate to both axes. In command patches, `overrideTilt` sets both axes unless an explicit axis field in the same patch overrides it. `brush.get` includes both axis flags and the legacy combined readback (`overrideTilt` is true only when both flags are true). Axis-only journals omit that derived combined key so replay retains the other axis. Present flag values must be booleans; null and other types return an error.
- `ui.set` also accepts the Eyedropper options bar (#1649): `eyedropperSampleSize` (`"point"` or 1, 3, 5, 11, 31, 51, 101: the side of the averaged square, shared by the Eyedropper, a painting tool's Alt-click eyedropper, the Curves/Color Picker eyedroppers and the Info panel), `eyedropperSample` (`current`, `currentAndBelow`, `all`, `allNoAdjustments`, `currentAndBelowNoAdjustments`) and `eyedropperRing` (boolean, Show Sampling Ring). `ui.inspect` reports them under `toolOptions` (`eyedropper_size`, `eyedropper_sample`, `eyedropper_ring`). The engine command `document.sampleColor {x, y, size, sampleLayer, zoom}` returns the colour such a sample picks, as four floats 0..1 (not 0..255). `zoom` is optional: the view zoom in screen pixels per document pixel (1 = 100 %, a positive number). Without it, an N by N Average reads the N × N square centred on the pixel. With it, the sample matches the Eyedropper at that zoom (#11751): above 100 % it is still the centred square, and at 100 % and below an N by N Average covers (N+1) × (N+1) *screen* pixels, so at 100 % 3 by 3 reads 4 × 4 document pixels and at 50 % 8 × 8. The side in document pixels is (N+1) ÷ `zoom` rounded to the nearest whole pixel, at least N+1 and at most 4096 (at 75 % a 3 by 3 Average reads 5 × 5). The box starts ⌈side ÷ 2⌉ − 1 pixels left of and above the sampled pixel, so an odd side is centred on it and an even side has one pixel more after it than before (at 100 % 3 by 3 reads x−1 … x+2). Like every sample, the box is clipped to the canvas, and a point off the canvas reads transparent. Point Sample reads one pixel at every zoom. To get what the Eyedropper picks, pass its `eyedropperSampleSize` as `size`, its `eyedropperSample` as `sampleLayer` and the document's zoom as `zoom`: left out, `size` is Point Sample (1) and `sampleLayer` is `all`.
- `ui.set` also accepts the Crop tool's overlay menu (#1919): `cropOverlay` (`thirds`, `grid`, `diagonal`, `triangle`, `goldenRatio`, `goldenSpiral`), `cropOverlayShow` (`always`: the whole time a crop is pending, the default, as in the reference application; `auto`: only while the crop box is dragged; `never`) and `cropOverlayOrientation` (0..7; Triangle has two orientations and Golden Spiral eight, the others ignore it). `ui.inspect` reports them under `toolOptions` (`crop_overlay`, `crop_overlay_show`, `crop_overlay_orientation`). In the app, O cycles the overlay and ⇧O its orientation while the Crop tool shows a box.
- `ui.set` also accepts the Pen tools' options bar (#1397, #12905): `penMode` (`path` or `shape`) and `penPathOp`, the Path Operations menu (`newLayer`, `combine`, `subtract`, `intersect`, `exclude`): how the next Pen, Freeform Pen or Curvature Pen path joins the selected shape layer (Shape mode; `newLayer` makes a new one) or the targeted vector mask, selected path or Work Path (Path mode, which has no New Layer of its own: while Path mode has no value of its own it reads `pen_path_op`, the one value older builds kept for both modes, and a `newLayer` or unknown value there reads as Exclude Overlapping Shapes, so fresh settings give Exclude). The two modes keep their own value, and Path mode's is one value shared by those three tools and by Path Selection and Direct Selection; `penPathOp` writes the value of the mode the tool is in, and with a Shape tool active it writes the Pens' Shape-mode `pen_path_op`, as it did before, without moving the Path-mode value. `ui.inspect` reports them under `toolOptions` (`vector_mode`, `pen_path_op`, `pen_path_mode_op` - the last one `null` while Path mode still falls back to `pen_path_op`; any pick, also a Shape-mode one, pins it first). Merge Shape Components is the engine command `path.mergeShapeComponents` (work, saved or `layer` path) or `layer.combineShapes.mergeShapeComponents` (shape layers).
- `ui.set` also accepts `cropFill` (`background`, the Fill dropdown's first entry, which reads Background (default), or Transparent (default) with Delete Cropped Pixels off, or `contentAware`), the Crop tool's Fill dropdown (#3823, #10872): with `contentAware`, committing a turned or extending frame passes `contentAware: true` to `image.crop`, which fills the area the image doesn't cover from its surroundings. `ui.inspect` reports it as `toolOptions.crop_content_aware`.
  Both gradient modes use the current preset, including its opacity stops. Select `Foreground to Transparent` through `gradient.presets.select`, or pass custom `stops` and `transparency: [[0,100],[1,0]]` (location 0..1, opacity 0..100). Use `applyToLayer: false` to edit only the tool preset. Classic gradient drags dispatch `paint.gradient` without overriding them.
- `ui.set` also accepts the Crop tool's gear menu (#1919) as `cropShield`, an object patching any of `show_cropped_area` (Show Cropped Area; off hides everything outside the box behind the canvas colour, H in the app), `enabled` (Enable Crop Shield), `color` (`matchCanvas`, the pasteboard colour, or `custom`), `custom_color` (`[r, g, b]`, 0..255), `opacity` (0..100, default 75), `auto_adjust` (Auto Adjust Opacity: half the opacity while the box is dragged), `classic_mode` (Use Classic Mode, default off: the box turns and moves over the image; off is Photoshop's default mode, where the box stays upright and the view turns and pans the image behind it while the Crop tool shows a frame, P in the app; in both modes picking the tool turns a rotated view upright about its centre, Classic Mode keeping the camera upright with the frame drawn turned, and the view stays upright after a commit or cancel; Classic Mode greys out Show Cropped Area, which then acts as on, and Auto Center Preview) and `auto_center_preview` (default on: in default mode a box being resized keeps its centre where it is on screen, also after a pan, a drawn one moves to the middle of the canvas, and X re-centres it; a move never re-centres the box). `ui.inspect` reports it as `toolOptions.crop.shield`. The pending frame (`crop_rect`, `crop_angle`: its turn on the image) and the `image.crop` a commit runs are the same in both modes.
- The contextual task bar (#10890) is the small floating bar under the Crop tool's frame: a grip, the crop preset dropdown (the options bar's), Straighten, a ⋯ menu (Hide bar, Reset bar position, Pin bar position) and, while a crop is pending, Cancel and Done (the options bar's cancel and commit). It sits centred under the frame with its top 11 points below the frame's bottom edge, follows the frame, and stays inside the canvas area; dragged by its grip or pinned, it stays where it is. `ui.inspect` › `taskBar` reports `enabled` (Window › Contextual Task Bar, `window.panel.contextualTaskBar`), `visible` (a bar shows now), `rect` (its screen rect `[x0, y0, x1, y1]` in points, `null` while hidden), `pinned` and `at` (its top-left in points from the canvas area's top-left once dragged or pinned, `null` while it follows the frame). `ui.set {"panels": {"context_task_bar": false}}` hides it (as Hide bar does) and `true` shows it; `ui.set {"panels": {"task_bar": {"pinned": true}}}` pins it where it is (`"at": null` with it first puts it back under the frame), `{"pinned": false, "at": null}` is Reset bar position, and `at: [x, y]` places it; a field left out keeps its value. Both are kept with the panel layout across restarts.
- `ui.dialog.open {kind, fields?}` (kinds `newDocument`, `about`, `layerStyle {effect?}`, `colorPicker {target: foreground|background}`, `command {command}` (`layer.new.group` / `layer.new.groupFromLayers` open the New Group dialog: fields `name`, `color`, `mode`, `opacity`), `newCropPreset` / `deleteCropPreset`: the Crop tool's New / Delete Crop Preset… dialogs, fields `name` and `selected: [row keys]` (the keys the dialog's `presets` field lists: a preset's name, or for a later preset of the same name, or a name that starts with `tool-row:`, an encoded key); crop presets are `crop` tool presets, so `tool.presets.new/list/edit {"tool":"crop"}` drive them too, `justification`: the Paragraph panel's dialog, fields `wordMinimum`, `wordDesired`, `wordMaximum`, the same with `letter` and `glyph`, and `autoLeading`, in percent) / `ui.dialog.set {dialog, field, value}` / `ui.dialog.confirm {dialog, wait?}` / `ui.dialog.cancel {dialog}`. Like `ui.menu.invoke`, `ui.dialog.confirm` waits for a background job its command starts (a filter dialog's OK) and replies with the result; `"wait": false` replies `{job, pending: true}` at once
  - A Layer Style color field opens the shared picker with `ui.dialog.open {"kind":"colorPicker","parent":12,"effect":"fx2","field":"color"}`. `parent` is the Layer Style dialog id; `effect` is its effect instance id. `field` must be one of that instance's color parameters (`color`, or `from`/`to` for Gradient Overlay). The picker previews over the pending style without changing the document. Picker OK changes only the parent parameter; Cancel discards the preview. Confirm the parent afterwards to apply the style. Parent confirmation is refused while its picker is open; parent cancellation closes both. The binding is exposed in `ui.inspect` as `__layerStyleColor`; changed/closed targets or a document switch invalidate it.

  - Gradient Overlay color stops use `colorPicker {parent, effect, field: "stops", stop: index}`; the stop must exist.
  - `ui.dialog.open {kind:"colorPicker", textStyle:{kind:"character"|"paragraph", id:u32}}` opens the shared Color Picker for an explicitly enabled Color attribute in Style Options. It opens the matching editor after validation: the Character Style Options dialog under the picker, or the Paragraph Styles panel's form; inherited colors must first be enabled through the existing style command. The picker reports its bound document/revision/style under `__textStyleColor` in `ui.inspect`. Changes preview in an isolated document; OK runs the paragraph style's `set` command once, or changes the pending color of the Character Style Options dialog, whose own OK runs the command; Cancel changes nothing. Document edits/switches or closed/changed Style Options discard the picker. `textStyle` cannot be combined with `parent`, `effect`, `field` or `target`.
  - `window.panel.characterStyles {options: <id>}` opens the Character Style Options dialog (key `characterStyleOptions`) and replies with its id. Its fields are `name`, `page` (`basic`, `advanced`, `openType`), `preview` (whether the canvas and the Properties panel show the pending values; an open text colour picker shows its colour on the canvas either way; on at every opening) and `attrs`, which replaces all attributes the style sets, in the form `type.characterStyle.list` gives them. Confirming runs one `type.characterStyle.set`. `ui.dialog.set` refuses an empty `name`. A name typed empty, or another character style's name, is refused on OK (the name the style already has never is): the reply carries the reason, the dialog stays open, and the message is listed over it (key `characterStyleName`) until it is confirmed.
 `window.panel.paragraphStyles {options: <id>}` opens the Paragraph Styles panel on that style's Style Options. The `type.panels.*` ids of both panels take `options` too. With `show` (or `on`) `false`, `options` is not read: the command hides the panel as it does without it, and opens nothing. A `show` that is not a boolean is refused.
  - `ui.inspect`'s `dialogs` lists hosted dialogs in stack order (top last), usually with a decimal-string `id`. `ui.dialog.set`, `ui.dialog.confirm`, `ui.dialog.cancel` and `ui.dialog.apply` take that id as `dialog`, or `"top"` for the top hosted dialog (the shell's workspace and pixel-aspect dialogs are listed like any other). A menu item that opens a dialog replies `{"dialog": "<id>"}` with the id it is listed under. The unsaved-changes prompt uses the fixed id `"discard"` (below). OK runs the dialog's command and keeps the dialog open if it fails. The questions of Image › Mode do the same: `ui.dialog.confirm` replies with the conversion's result or error, or with `{"dialog": "<id>"}` when Grayscale asks its next question. A conversion that is refused before it starts leaves the question open to answer again; one that fails inside its background job is reported after the question has closed, so choose the mode again. Camera Raw and the other full-window workspaces are hosted dialogs too: `{ui: …}` requests and `ui.dialog.set` field keys drive them (see Camera Raw below)
  - New Workspace (`window.workspace.newWorkspace` without a `name`) asks before it replaces a saved workspace: `ui.dialog.confirm` with a saved workspace's name in the `name` field saves nothing and replies `{"dialog": "<id>"}` with the question's id. `ui.inspect` lists the question with its text: the framework's standard prompts carry `title`, `message` and `paragraphs` beside `fields`, as shown, in the interface language. It takes `choice` `yes` (the default, which replaces the workspace), `no` or `cancel`; after `no`, `cancel` or `ui.dialog.cancel` the reply names the New Workspace dialog, open again with its values.
  - Keyboard Shortcuts and Menus (Edit › Keyboard Shortcuts, Edit › Menus) runs outside the hosted stack. While it is open, `ui.inspect` lists it first under the fixed id `"shortcuts"`. `ui.dialog.cancel {"dialog": "shortcuts"}` closes it without saving, as its Cancel does, and changes go through `edit.keyboardShortcuts` params. `ui.dialog.set` and `ui.dialog.confirm` refuse this session.
  - The unsaved-changes prompt (closing a document or quitting with unsaved work, Revert of changes while an edit such as a Free Transform is still open) is listed in `ui.inspect`'s `dialogs` with the id `"discard"` while it is up: `fields` gives the waiting `command` (`file.close`, `file.exit`…), the `document` it asks about, how many are `remaining`, and its `choices`. `ui.dialog.confirm` takes `{"dialog": "discard", "choice": "save" | "saveAll" | "dontSave" | "dontSaveAll" | "cancel"}` (default `save`; Revert takes `dontSave` or `cancel`) and answers it as the window's buttons do, one document at a time. `saveAll` and `dontSaveAll` tick "Apply to All": they answer for every document still to ask about, and are listed in `choices` only while the question shows that box: while more than one is left, and at every question of a Close All or Close Others that closes several documents, unchanged ones included; never for `file.exit`, which asks about each document by itself. A document whose save fails is asked about again, and so is one whose save dialog is cancelled during `file.closeAll`, `file.closeOthers` or `file.exit`. Cancelling the save dialog of a `file.close` drops the prompt, and the document stays open; `ui.dialog.cancel` with `{"dialog": "discard"}` cancels it. Save of an untitled document opens the save dialog first, so the reply's `fileDialog` is true and the prompt stays open until that is answered.
  - The History panel's picker for an unsaved copy of an undo or redo state (key `editor.historyCopy`) is chosen and confirmed in the editor: `ui.dialog.set`, `ui.dialog.confirm` and `ui.dialog.apply` are refused for it, and injected input cannot change its choice or confirm it. `ui.dialog.cancel` closes it. While it is open, or when the editor alone must open it (injected input, a script), the panel's New Document opens no picker and sets an error on the status line.
  - Save as PDF, which asks after a person picks a PDF in Save As or Save a Copy, is chosen and confirmed in the editor: `ui.dialog.set`, `ui.dialog.confirm` and `ui.dialog.apply` are refused for it, and injected input can neither change its choices nor confirm it. `ui.dialog.cancel` closes it without saving. `app.save` takes the same choices as params.
  - A save dialog's answer that PhotoCraft changes, by giving a name without an extension the suggested file's or by lowercasing the extension (Preferences › File Handling › Lowercase Extension), opens a replace prompt when a file exists under the changed name: a dialog with `__replaceSaved`, `message`, `detail` and `path` (the file the save would replace). `ui.dialog.confirm` writes the file; `ui.dialog.cancel` ends the save without writing, as Cancel in the save dialog does. The file dialog counts as open until the prompt is answered. A name that differs only in letter case and reaches the same file (Windows and macOS by default) does not open it.
  - Layer Style (`layerStyle {effect?}` opens on that effect kind): the fields hold the dialog's whole state, so agents read and drive it like a user. `effects` lists every effect instance in the layer's order as `{id, kind, on, params, fx}` (`fx` is the effect snapshot the dialog loaded, `null` for an instance added in the dialog; OK edits that snapshot with `params`, so anything the dialog doesn't model survives); the list itself is read only. `page` (or `selected`) picks the page: `styles`, `blendingOptions`, an instance id, or an effect kind (`stroke`), which opens its first instance or adds one with the values the menu's page starts from. `p:<instance id>` (`p:fx1`) sets that instance's parameters by the names `params` lists, plus `on` for its check box, e.g. `{"size": 12, "color": "#ff0000", "on": true}`. `blendingOptions` lists the Blending Options and `p:blendingOptions` sets them by the names `layer.layerStyle.blendingOptions` takes (`blend`, `opacity`, `fillOpacity`, `channels`, `knockout`, the advanced checks, `blendIf`). A value the page's field would not take (out of its range, not one of its choices, a blend mode it does not list) or a name the instance has no value for (the check box is `on`, not `enabled`) refuses the whole request and changes nothing. `stops`, `opacityStops` and `midpoints` are the parts of one gradient: a request with some of them keeps the others the instance holds (the listed `params` can be sent back as they are). `midpoints` takes one number from 0.05 to 0.95 per segment between the colour stops, and a request with new `stops` of another count and no `midpoints` starts every segment halfway. `preview` (default on) gates the live canvas preview. OK replaces the layer's effects in one step (`layer.layerStyle.replace`); Cancel discards. "New Style…" saves the pending state via `style.presets.new {effects}`, a swatch click applies a style preset, and Make/Reset Default use `layer.layerStyle.makeDefault` / `layer.layerStyle.defaultFor`
  - Gradient Overlay exposes `params.method` (`smooth`, `perceptual`, `linear`, `classic`). `custom` denotes an existing curve without a recorded method and preserves it. Choosing a method retains all recorded source colour stops. If no source record exists (including baked PSD imports), choosing a method rebuilds from the two end colours, matching legacy command behaviour; the old curve stays unchanged until that choice. Later endpoint edits rebuild the colour curve using the recorded method. The source stops, smoothness and method survive dialog reopening, undo/redo and native `.pcraft` saves. Saving a style preset through "New Style…" may lose the multi-stop source curve: it passes only params to `style.presets.new`, and `effect_from_params` rebuilds the effect from the default gradient. PSD export continues to write the baked appearance; reopening that PSD shows Custom because editable interpolation metadata is not exported yet. Opacity interpolation is separate work.
  - Gradient Overlay takes `params.midpoints` (`[0.05..0.95, ...]`, one per segment between the colour stops, `0.5` halfway), used with a method; a count that does not match the stops is refused, and so are midpoints other than halfway on an overlay left without a method (or with `custom`). A gradient stroke takes them by the same rules, and only with `fillType` `gradient`. The page's gradient field asks for the Gradient Editor with `ui.dialog.set {"dialog":<Layer Style id>,"field":"editGradient","value":{"effect":"fx2","key":"stops"}}`; the editor opens as a child dialog (`photocraft.layerStyle.gradientEditor`) whose fields `stops`, `opacityStops`, `midpoints` (the command grammar, refused as the command refuses it) and `smoothness` (`0..100`) take `ui.dialog.set`. While it is open the Layer Style preview follows it; OK keeps the gradient, Cancel restores what the effect held. Changing a midpoint or Smoothness on an overlay without a recorded method gives it Classic, which bakes them; with more than 256 colour stops it cannot, so the gradient stays as it was and the status line says why (#14911).
  - Gradient Overlay's `params.offset` is the gradient's centre as a fraction of the layer's bounds (`[x, y]`, `[0, 0]` centred, as the renderer takes it). With the dialog on a Gradient Overlay page, a drag on the image moves it by the pointer's movement over the layer's size, as a drag on a shadow page moves the shadow (#10763).
  - Preferences (`ui.menu.invoke {id: "edit.preferences.interface"}`, which replies with the id `ui.inspect` lists the window under, its `key` being `preferences`) exposes the sections in its `values` field. Apply (`ui.dialog.apply`) and OK (`ui.dialog.confirm`) write the settings the draft changed through `prefs.set`, as the window's Apply does, so each write is judged like any `prefs.set` over control. When a write is refused, the reply is that error, the refused changes are not saved and the window stays open with the draft; the next Apply or OK writes them again, so it fails again while the refusal holds and saves them once it is lifted. OK while another dialog is open over Preferences (a warning, the Color Picker) is refused and saves nothing. `ui.dialog.set` of `values` refuses what `prefs.set` would refuse (a single value, or the changes together, such as a grid spacing outside the range of its unit) with `prefs.set`'s message and leaves the draft as it was; a value `prefs.set` holds to its range is taken, as `prefs.set` takes it. `ui.dialog.cancel` closes the dialog without saving. Individual safe preferences can instead be changed with `engine.execute` using `prefs.set` (e.g. `{"command": "prefs.set", "params": {"path": "interface.showTooltips", "value": false}}`). Settings marked for the next launch still require a restart.
  - Select › Select and Mask… (`ui.menu.invoke {id: "select.selectAndMask"}`, Ctrl+Alt+R) opens Photoshop's workspace; `ui.inspect` reports it as `distort.selectAndMask`. Drive it with `ui.menu.invoke {id: "select.selectAndMask", params: {ui: {…}}}`: `tool` (`quick|refineEdge|brush|object|lasso|polygonalLasso|hand|zoom`), `mode` (`add|subtract`), `size`, `hardness`, `sampleAllLayers`, `hideView` (true shows the image without the view, as holding X does), `stroke: {points: [[x,y],…], alt?}` (a drag with the current tool in document px: Object Selection takes a click or the rectangle's corners, the lassos the polygon), `selectSubject`, `clearSelection`, `invert`, the settings (`view`, `opacity`, `showEdge`, `showOriginal`, `realTimeRefinement`, `highQualityPreview`, `overlayColor`, `indicates`, `radius`, `smartRadius`, `smooth`, `feather`, `contrast`, `shiftEdge`, `decontaminate`, `amount`, `output`, `remember`), `undo`, `redo`, `reset`, `waitPreview`, `commit` (OK: `select.refineEdge` with the workspace's `edits` and `refineStrokes`, one history step) and `cancel`. The reply describes the workspace (`edits`, `strokes`, `selectedProxyPixels`, `previewReady`, …).
  - Edit › Fill… (`ui.menu.invoke {id: "edit.fill"}`, Shift+F5, Shift+Backspace) opens the Fill dialog; its fields are `edit.fill`'s params (`contents`, `color`, `pattern`, `colorAdaptation`, `mode`, `opacity`, `preserveTransparency`), and OK remembers them in the preferences (`dialogs["edit.fill"]`). Its Mode list has the painting modes Behind and Clear after Dissolve (`"mode": "behind"` / `"clear"`); they are greyed, and refused by `edit.fill`, on the Background layer, a layer mask and a channel.
  - Image › Adjustments › Levels… (`ui.menu.invoke {id: "image.adjustments.levels"}`): `__clipping` (`"shadows"` or `"highlights"`; `null` turns it off) shows Photoshop's clipping display on the canvas instead of the preview, what the black or white Input slider clips. The app sets it while Alt and the mouse button are held on one of those sliders; it never reaches OK. The display shows only for RGB and Grayscale documents whose target is a raster layer's pixels, on the main canvas. Other targets (CMYK or Lab documents, a channel, mask or Quick Mask target, a non-pixel layer, a Smart Filter) accept the value and keep the normal preview.
  - Save for Web (`ui.menu.invoke {id: "file.export.saveForWebLegacy"}`) is resizable with independently scrolling settings. Dialog fields `__view` (`original|optimized|2up|4up`), `__zoom` (`null` = Fit, otherwise a factor; 1 = 100% in physical display pixels), and `__center: [u,v]` control the shared preview navigation. `__previewRects` reports pane rectangles in screen points. Drag a preview to pan, scroll/pinch to zoom at the pointer, or double-click to fit. GIF/PNG-8 expose `colorTable: ["#rrggbb", …]` (opaque source entries) and `colorTableEdits: {"0":"#rrggbb", …}` (zero-based replacements after quantization). A swatch opens a color picker; edits update the preview and saved file without remapping pixel indices or changing the document. Reset clears replacements. Changing palette/size/matte/transparency settings regenerates the table and clears index-based edits. Previews and generated tables use a bounded 2048-pixel proxy; full-size export uses that explicit table unchanged. `__paletteApproximate` reports proxy-derived palette generation, and enlarged proxy previews are labelled. The engine export command accepts the same table/edit parameters; its no-path estimate returns the source `colorTable` and `transparentIndex` as well as size statistics. Opening a new dialog does not carry a previous image's table across. Image Size has `width` and `height` (px), `percent` and `resample` (`nearest|bilinear|bicubic|bicubicSmoother|bicubicSharper`, default `bicubic`); `__constrain` (default true at each opening) links the two sides in proportion. A side edit sets both sides and removes `percent`, which the export command otherwise applies first; a Percent edit sets both sides from it. Each opening starts at the document's full size, while `resample` is remembered with the encoding choices. The document is never resized.
  - A pixel tool pressed on a type, shape, Smart Object or fill layer (e.g. through `ui.pointer`) opens the "Rasterize?" prompt instead of painting: a dialog with `__rasterize` (`type|shape|smartObject|fill`), `message`, `layer`, `tool` and `at`. `ui.dialog.confirm` runs the `layer.rasterize.*` command only (`{"rasterized"}`; the click that opened the prompt is not replayed, as in Photoshop); `ui.dialog.cancel` does nothing.
  - A bare `ui.menu.invoke` (no `params`, `null` or an empty `{}`) of `layer.delete` (Layer › Delete › Layer) or `layer.delete.hiddenLayers` (Delete Hidden Layers) is a menu pick and asks first, unless the "Don't show again" of that question (`layer.delete.menuConfirmation`) is set or the command is greyed or has no layer to delete (an empty group is deleted at once). The reply is `{"dialog": "<id>", "confirmationPending": true}` and nothing is deleted yet: answer it with `ui.dialog.confirm {dialog}` (Yes), or `ui.dialog.cancel {dialog}` (No); `ui.dialog.set {dialog, field: "skip", value: true}` first ticks "Don't show again". Confirming is judged as the delete command it runs, so a client the command policy refuses that command cannot delete by answering a question a person opened. A single group with layers in it asks the group question instead, which has its own choices: `ui.dialog.confirm {dialog, choice: "groupAndContents"}` deletes the group with its layers, `choice: "groupOnly"` deletes the group and keeps its layers, and a confirm without `choice` is `groupAndContents`; read `ui.inspect`'s `dialogs` for the question's text and choices before answering. The question is modal, so repeating the invoke while it is open is refused and deletes nothing: answer it first. The answer deletes only while the document and the layers the question named are unchanged; check afterwards with `ui.inspect` or `document.inspect` that the layers are gone before going on. A request whose `params` is a non-empty object, `engine.execute`, action playback and injected input skip this question and delete at once (except that `ui.menu.invoke` of one group with layers in it still asks the group question, whatever its `params`), and parameters that are not an object reach the command's own validation. MCP's `ui_menu_invoke` sends a bare request, so it gets this reply for these two commands.
  - Edit › Convert to Profile… (`edit.convertToProfile`) has no Rasterize Placed field. With Flatten off and a visible smart object at the top level of the document, `ui.dialog.confirm` on its dialog runs nothing yet: it opens a question and replies `{"asked": "rasterizeSmartObjects", "dialog": "<id>", "choices": ["rasterize", "dontRasterize", "cancel"]}`. `ui.dialog.confirm {"dialog": "<id>", "choice": …}` answers it: `rasterize` and `dontRasterize` run the command with `rasterizePlaced` true and false and reply with its result, or with its error (the document changed while the question was open, for one); `cancel` runs nothing and replies without a result. A confirm refused because another question is open replies with an error. The command itself (`engine.execute`, actions, scripts) never asks and keeps `rasterizePlaced` with its default.
  - Free Transform, the Rotate/Flip presets, and Warp accept `target: {"color": index}` (native RGB/CMYK/Lab component), `"mask"`, `{"channel": index}` (alpha/spot), `"quickMask"`, or `"pixels"`. `target: {"colors": [0,2]}` transforms a native component set with one shared geometry and one selection-outline update; a singleton resolves to one component. An explicit target wins; an explicit `layer` without `target` transforms that whole layer; otherwise the Channels panel decides. Free Transform also accepts `layers: [id, …]` to transform those whole layers together, bypassing the Channels panel; it cannot be combined with `layer` or an isolated channel/mask target. An unlinked raster mask transforms alone. Without a pixel selection a targeted linked mask travels with its layer and linked vector mask. With a selection on one layer, only the targeted mask changes. Several selected layers transform together with their linked masks. A lone adjustment mask can move independently when there is no linked vector mask or other layer to carry. Vector mask targets keep their path-transform workflow. Rotate/Flip presets also accept `target: "vectorMask"` and follow the selected vector mask, using its path control bounds. An explicit `layer` or `layers` without a target retains whole-layer behaviour. Partial and feathered selections move only the covered channel values and move the selection outline once. Colour transforms preserve other encoded samples, alpha, layer properties and Background identity, and fill vacated colour samples with the background colour's native component using the document's CMYK profile. Colour sources and writeback include native off-canvas samples, including colour under transparent alpha, within the bounded working area. Their default frame includes the canvas and stored native extent; an explicit selection restricts it. For scalar targets, an inline Warp object's bounds supply its source box unless `rect` is given; scalar samples outside that box remain in place. Isolated Warp uses the normal cancellable background-job path when started asynchronously. A refused interactive commit retains its box and target lock for correction or cancellation.
  - `engine.execute {"command":"layer.smartObjects.warp","params":{"style":"arc","bend":30}}` warps the active Smart Object and leaves other selected or linked layers unchanged. Set `layer` in `params` to name a different Smart Object. For whole-layer warps, `edit.transform.warp` and the interactive Warp tool still require a single layer without linked partners.
  - Starting an interactive channel transform preserves all eyes and refuses a hidden target. Warp remains available from Edit › Transform and the box's right-click menu without committing or changing the captured target. Until commit/cancel, channel-row/shortcut, Layers pixel/mask, `ui.set` target changes and structural/pixel commands are refused. `channel.setVisible`, `view.layerMask` and `layer.toggleMaskOverlay` remain usable, including hiding the target or all channels; the box stays active and showing the target again reveals its current transformed preview. Eye changes redraw from the captured source and current geometry, persist through commit/cancel/undo, and add no pixel history steps. Inline Warp Grid/Split commands edit the captured mesh while the document stays locked. Both `edit.undo`/`redo` and `history.undo`/`redo` step through the box geometry in the UI; direct engine history calls, timeline navigation and document edits are refused until it ends. Large previews reuse a reduced document; commits use the full native source as one history step. Native UI Free Transform commits keep the preview while applying in a background job; Esc cancels without changing pixels, and the channel target stays locked until the job ends. CLI/engine execution remains synchronous. The engine's plain Bicubic kernel is available on eligible GPU previews. Transforms requiring a widened prefilter or a different Bicubic variant kernel use the native CPU sampler. A move at the original size keeps the GPU path where eligible. Free Transform previews also match the engine's edge-repeat sampling and destination-tile outline coverage, including selected one-pixel stretches; Warp retains its mesh sampler.
  - Edit › Transform › Warp on editable type (`ui.menu.invoke {"id":"edit.transform.warp"}`, or the warp toggle of an open transform box) opens Warp mode with no prompt, as in Photoshop: the mesh can't be dragged or split, only the options bar's warp style, Bend, H and V apply, and the commit sets the layer's Warp Text in one step, so the type stays editable. A targeted linked mask without a selection follows the layer into Warp Text. Changing or removing this text style leaves the mask samples intact. Select pixels or unlink the mask to warp the mask itself. Directly: `engine.execute {"command":"edit.transform.warp","params":{"style":"flag","bend":40}}` on a type layer. Distort and Perspective stay greyed for type.
- `ui.window.open {document?}` / `ui.window.close {window}`: extra document windows.
  If a hosted dialog is open, `ui.window.open` fails with
  `ui.window.open is unavailable while a modal dialog is open; close the dialog first`.
  The refusal leaves the active document, open windows and hosted dialogs unchanged.
  Keyboard Shortcuts and Menus sits outside the hosted stack, so that dialog alone leaves `ui.window.open` available.
  The progress overlay follows the separate [background-job rules](#background-jobs-210).
- `ui.pointer {events: [{kind: down|move|up|wait, x, y, wait?, pressure?, tiltX?, tiltY?, rotation?}], tool?, modifiers?, button?}`: drive the active tool in document coordinates (pressure 0..1, tilt in degrees -90..90, barrel rotation 0..360: a simulated pen). Modifier flags (`shift`, `alt`, `command`, `ctrl`, `space`) go either at the top level or grouped under `modifiers`; when `modifiers` is present, top-level flags are ignored. `space: true` holds Space (the Crop frame, marquee, lasso or shape being drawn then moves instead of growing). With the Crop tool in its default mode (Use Classic Mode off) a drag inside the box moves the image and one outside turns it, the view panning and turning with it; a drag's `move`/`up` points are read as the view showed the document at its `down`, so an `up` where the last `move` was changes nothing more. `command: true` with a painting, retouching, eraser, gradient, eyedropper or other non-selection tool makes the gesture the Move tool's, as holding ⌘ (Ctrl off the Mac) does in the app: a drag moves the active layer (from inside a selection the selected pixels, from outside it the whole layer and the selection with it), with `alt: true` as well it duplicates the layer first, and a click outside a selection picks the layer under the point (inside one it picks nothing, unless no layer is active: then it picks the layer under the point and that layer's selected pixels move); the tool is unchanged afterwards. The Hand, Rotate View, Crop, Slice, Path Selection, Pen, shape, Type and selection tools keep `command` for themselves. With a shape tool, `command: true`, alone or with `alt: true`, makes the gesture Path Selection's: a drag moves the shape or path component under the press and draws nothing, and a drag that starts off every component changes nothing. Perspective Crop keeps `command` while a quad or clicked corners are pending, and with `alt: true` as well; with nothing pending, `command: true` without `alt` makes the gesture the Move tool's there too. `ctrl: true` with `alt: true` and a brush tool is the on-canvas brush resize instead (in the app, Ctrl+Alt-drag off the Mac). `button: "right"` (or `"secondary"`) is the right button: with the Move tool (or `command: true` with any tool) it opens the canvas layer menu (`layerMenu` in `ui.inspect` lists the layers there, topmost first, each after the artboard and groups that hold it, outermost first (#9951); select one with `layer.select`); with Marquee, Lasso, Magic Wand, Object Selection, or Pen, or with a Type tool on text being edited or on committed type, it opens a tool context menu (`canvasToolMenu` in `ui.inspect`, with ordered command ids, separators, and enabled states); with Zoom or Hand and no `command` (or `space: true` alone, the Hand held over any tool) it opens the view menu there (Zoom In and Zoom Out keep the view centre with the non-temporary Zoom tool and Zoom Clicked Point to Center off; other cases retain their pressed-point behaviour; `view.fillScreen` is its Fill Screen row); with a painting tool it opens the Brush Preset picker, or erases with Preferences › Tools › Right-click with painting tools = erase. For a painting tool's Shift+right-click, see the Mode menu exception below. The menus open at the screen position of the pressed document point. Use `ui.context.choose {id}` for enabled tool-context actions. The Pen menu is documented in `docs/context-menu-parity.md`. `button` is `left` (default), `right`, `secondary` or `middle`, and an event's `kind` is `down`, `move` (default), `up` or `wait`. An event's `wait` (seconds, 0 to 10) queues a rest of the pointer at that event's document point after it, with the button as the event left it; `kind: "wait"` is an event that only rests (its `x`/`y` is the point, its `wait` the seconds, default 0). A rest keeps the pen reading (`pressure`, tilt, `rotation`) of the last `down` or `move` before it in the same request, so a pressure-sensitive tool held still goes on at the pressure it was pressed with; a `wait` with no `down` or `move` before it in its request (e.g. one sent on its own while a button is held from an earlier request) uses its own `pressure`, `tiltX`, `tiltY` and `rotation` (default 1, 0, 0, 0), so pass the reading the hold should keep. Like the other events, the rests run when the canvas takes the queue on its next pass, and the reply comes back before they end: a timed tool (Zoom's press-and-hold) advances while the canvas processes the rest, so read the result with `ui.inspect` after the waits have passed. Zoom and Hand are driven this way: with Zoom, a `down`/`up` at one point steps one zoom stop in (Alt steps out), a `down`, `move`, `up` drag scrubs with Scrubby Zoom on and marquees to the rectangle with it off (a scrub starts at the first `move` 12 screen points or more from the `down` on either axis; that move zooms nothing, and later moves and the `up` zoom from its horizontal offset: `down`, a `move` 12 points out, then a `move` or `up` farther along scrubs, while an `up` that is the first event to reach the start zooms nothing), and a `down`, `wait` past the 0.3 s hold delay (Animated Zoom on), `up` is press-and-hold zoom; with Hand, a `down`, `move`, `up` drag pans the view. Shift has no Zoom behaviour of its own: a Shift click steps like a plain one. With a Color Picker as the top dialog and no canvas gesture running, a left-button `down`, and each `move` while that press is held (after the `down` and before its `up`, in the same request), sample the image into its new colour instead (its eyedropper, like a click on the canvas: send the drag as one request) and the tool is not driven; an `up` ends the sampling, and a `move` with no held press in its request is a hover and changes nothing; waits (an event's `wait` and `kind: "wait"` events) do nothing there. A gesture already running when the picker opens keeps its tool to its release: its `down`, `move` and waits drive that tool and sample nothing. A `down`/`up` at the same point with the Rectangle, Ellipse, Triangle or Polygon tool opens Create Rectangle / Ellipse / Triangle / Polygon (Photoshop's click-to-size dialog); set its `width` and `height` (document pixels), `fromCenter`, `radii` [tl, tr, br, bl] (Rectangle) or `sides` and `starRatio` (percent, Polygon) with `ui.dialog.set`, then `ui.dialog.confirm` runs `shape.create` at the clicked point.
  - For a native colour component or set, saved alpha/spot channel, Quick Mask or raster layer mask, Move and Cmd/Ctrl selection drags move only the selected samples, even when the press is outside the selection. An Alt/Option drag copies the selected patch within the targeted channels or mask. `layer.translate {dx,dy,target?,copy?,wrap?}` uses the same engine edit with `copy: false` by default. Explicit targets include `{"color":0}`, `{"colors":[0,2]}`, `{"channel":0}`, `"quickMask"`, and `"mask"`. A named layer without a target moves the whole layer. Colour copy requires a selection, while a saved channel or Quick Mask can copy its stored extent. Feathering blends against the original destination on copy, including overlaps. The selection outline moves once and Undo restores it with the edited samples. `select.float {dx,dy,target?,copy?,wrap?}` accepts the same targets with a selection. The first call captures the target, background colour and copy mode. For colour and saved channels and Quick Mask it also captures wrapping, which defaults to Pattern Preview in the editor and off without a window. Further calls add to the offset. `select.drop` commits once and `edit.undo` before drop cancels the float. The result has a null `layer` for saved channels and Quick Mask. In Pattern Preview, channel edits wrap in-canvas samples and selection coverage and preserve samples already outside the canvas.
  - Magnetic Lasso (`tool: "magneticLasso"`): a `down`/`up` pair is a click. The first sets the first fastening point (its modifiers set the selection mode); later clicks fasten a point, or close the border on the first point. `move` events trace the border with or without a button held, fastening points by themselves; with `alt: true` a click draws a straight segment and a drag a freehand one. `ui.inspect` shows the border in progress under `magnetic` (`path`, `anchors`, `live`, `mode`). `ui.key` Enter closes it along the edges, Backspace removes the last fastening point, Escape cancels. To select along edges in one call instead, use the `select.magneticLasso` command with rough points around the shape.
  - Image › Adjustments › Curves on top, no eyedropper armed (#7325): a `down` with `command: true` adds a point on the curve the dialog shows (its Channel popup), at the pixel's tone (RGB: Rec. 709 luma; Gray: the mean) and at the curve's current output there, so the preview does not change; with `shift: true` as well, one point on each of Red, Green and Blue at that channel's value. It samples the merged image like the eyedroppers, never moves an existing point (a point already within 2 levels is selected instead, a 16-point curve takes no more), and the tool is not driven. Nothing is added with a pencil-drawn curve, in Lab or CMYK, or with a mask, saved channel or Quick Mask targeted.
  - Levels or Curves adjustment layer, Properties eyedropper armed (`layerPicker` in `ui.inspect`: `{layer, point, tool}`, set by the panel's Set Black/Neutral Gray/White Point buttons): a `down` sets that point from the image below the layer as one `layer.setAdjustment {"layer", "eyedropper": {"point", "at": [x, y], "size"}}` (send that command directly to skip the UI) and the tool is not driven; Esc, another tool or another layer disarms it.
  - Image › Adjustments › Levels/Curves on a raster mask, saved alpha/spot channel or Quick Mask uses grayscale controls in every document colour mode. Both dialogs list only the isolated target by its actual name (custom alpha/spot and mask names stay literal), with the matching channel controls and histogram; Levels Auto uses that histogram too. Black/White Point samples that plane's own values, including unstored defaults, with the Eyedropper's Sample Size clipped at the canvas edge; Neutral Gray is unavailable. Direct commands accept `{"target":"mask"|"quickMask"|{"channel":index}, "eyedropper":{"point":"black|white","at":[x,y],"size":1|3|5|11|31|51|101}}`. Sampling updates dialog parameters until OK; Cancel keeps the pixels. An Action step's explicit target takes precedence over the currently selected channel when choosing its dialog defaults, Levels/Curves channel name, histogram and preview. Its explicit `layer` selector also supplies the mask name, histogram, picker surface, preview and commit receiver without changing the selected layer. Missing or malformed tone targets show an unavailable message instead of colour controls or a colour histogram; repairing an address with `ui.dialog.set` re-seeds its recorded settings. Modal adjustment Action parameters must be an object or null; other shapes fail the step before opening a dialog. Reset, pencil editing and sampling retain that explicit target. Retargeting an armed picker through `ui.dialog.set` refreshes its sampling address, including removed address fields, while retaining its adjustment baseline. Scalar targets discard RGB/CMYK/Lab component records from recorded parameters. On scalar planes and native colour sets, a recorded `gray` alias seeds the visible combined controls so subsequent edits remain effective. Whole-image Curves Actions and Smart Filters also normalize that alias before seeding identity points. Unresolved targets retain their original alias until their address is repaired. Colour sets retain their native component records, including Lab's separate combined and Lightness settings; pencil conversion and smoothing are resolved once before dialog defaults are added. Null Lab records behave like omitted records. Opening and recalling Levels/Curves preserves accepted parameter precision, and scalar-plane sampling retains native precision. Colour-picker point rounding and pencil-map canonical precision are unchanged. Malformed aliases remain preview/commit errors. Adjustment-layer Properties keep sampling the colour image below the layer. Reopening an existing whole-image Smart Filter keeps its recorded colour controls regardless of the current channel or mask target. Captured Levels/Curves filter targets are validated before drawing controls, reading a histogram or sampling; a document switch shows an unavailable state until the original target is active again. Levels/Curves reject implicit vector-mask targets because vector masks use path editing; an explicit pixel target remains supported.
  - With a painting tool, Shift+right-click (without Alt, Ctrl or Command) opens that tool's menu, as in the reference application, even when right-click painting is set to Erase: Edit Brush… (opens the Brush Preset picker at the click) and then the tool's own Mode list from its options bar. Brush and Pencil: Edit Brush…, the painting modes with Behind and Clear; Clone Stamp, Pattern Stamp, History Brush: Edit Brush…, the blend modes; Mixer Brush, Color Replacement, Background Eraser, Blur, Sharpen, Smudge: Edit Brush… only; Eraser: Brush / Pencil / Block; Dodge and Burn: Edit Brush…, Shadows / Midtones / Highlights; Sponge: Edit Brush…, Desaturate / Saturate; Healing Brush: its blend modes; Gradient: the blend modes; Paint Bucket: the blend modes with Clear. Other tools (Spot Healing Brush, Magic Eraser, non-painting tools) keep their plain right-click route. `ui.inspect.brushModeMenu` reports its screen position, `tool`, current `mode` (the checked row's label), `choices` (the row labels, in order) and `items` (`{label, enabled, checked}` or `{separator: true}`); Behind and Clear are disabled on the Background layer. Pick a row with `ui.click`, or with `ui.context.choose {id}` where `id` is the row's English label from `choices` (an unknown or disabled row is an error that changes nothing). A row sets what the tool's options-bar control sets: a brush-based tool's blend mode goes through `tools.setBrush`; the Eraser, Range, Sponge, Gradient and Paint Bucket rows set the tool option. Clear has the same painting-only erase meaning as the options bar. Escape, an outside press or a tool change closes the menu without changing the brush or document.
- `ui.click {x, y, button?, count?}` / `ui.move {x, y}`: synthetic pointer input in screen points (`button`: `left` (default), `right` (or `secondary`) or `middle`). `ui.click {label, button?}` instead clicks the control whose accessible name is `label` (case ignored) through its own action, or opens its context menu with `button: "right"`; exactly one shown, enabled, clickable control must have that name, else the call is an error and queues nothing. `count` (default 1, `2` for a double-click) is at most 256; a larger one is an error and queues nothing. `x` and `y` lie within ±1,000,000 points (off-window is fine); a larger magnitude is an error naming the field

- `ui.key {key, command?, shift?, alt?, ctrl?}` (flags may also be grouped under `modifiers`): press and release a key, e.g. `{"key": "ArrowLeft", "shift": true}`. `{"key": "AltLeft"}` (or `AltRight`, with no other field) is a tap on Alt, which goes in as F10 (synthetic keys name no modifier key; the bar takes both the same way) and puts the keyboard on the in-window menu bar (then `ArrowRight`, `ArrowDown`, `Enter`, `Escape` or a menu's letter drive it); `{"key": "F", "alt": true}` opens the menu with that mnemonic (#4988). While a text field or the type editor has the keys, a plain `{"key": "V", "command": true}` (no `shift`, `alt` or `hold`) pastes the clipboard text at the caret as a real ⌘V does: it asks the window for the text, which goes in a frame later, and replies `{text: true, pending: true}`; `ui.menu.invoke edit.paste` in the type editor replies the same (#18254). Off the Mac, Ctrl+Shift+Backspace and Ctrl+Shift+Delete do nothing while text is edited with no dialog open and reply `{ignored: true}` (#28596); with a dialog open the key goes on as input
- `ui.pointer`, `ui.click`, `ui.move`, `ui.key` and `ui.screenshot` validate every parameter before acting, as `ui.set` does: an unknown field (top-level, under `modifiers` or in an event), a value of the wrong JSON type (`"x": "abc"`, `"ctrl": "yes"`), a `button`, `kind`, `tool` or `key` outside the accepted set, or a number outside its range (`pressure`, tilt, `rotation`, `count`, the `ui.click`/`ui.move` `x`/`y`) is an error naming the parameter, and nothing is queued or applied. A `null` field counts as omitted and takes its default
- Engine commands (`engine.execute`, `photocraft-cli run`, MCP `command_run`) check keys in `params` against the registered parameter schema before running the command. For example, `layer.hideLayers` with `{"ids":[4]}` returns an `unknown parameter` error for `ids` and lists `layer` as the expected key.
  - Commands with an open-ended schema (a top-level `…`), an unparsed schema, or incomplete parameter documentation can still ignore unknown keys.
  - `coalesce` and `target` are accepted even when they are absent from the schema. Pixel filters also accept `layer`, and image adjustments accept `layer`, `channel`, and `targetChannel`. Keys starting with `_` are reserved for engine bookkeeping.
- `ui.type {text}`: type text (goes to the focused widget, or to the canvas while the Type tool is editing)
- `ui.resize {width, height}`: resize the main window
- `ui.gpu.simulateLoss {error?}`: act as if the wgpu device was lost (or reported an error with `error: true`). The app switches to the CPU image compositor (after a loss for the rest of the session; after an error until a successful Retry GPU) and shows the same recovery warning as on a real loss. `gpuFallbackNotice` in `ui.inspect` contains the reason while the warning is open. Keep Using CPU saves CPU compatibility for the next launch. Retry GPU saves GPU mode; after an error (`error: true`) it also builds a new GPU canvas on the same device at once (`gpuInfo.canvas` is `gpu` again, #6577), and after a loss it asks the user to save and restart. The window renderer still requires a working graphics or software adapter. Returns `wasActive` and `gpuInfo`. For testing the fallback. With `destroy: true` it destroys the window's real wgpu device instead, as a driver reset does (see `docs/development.md` › device loss): the app saves every unsaved document for recovery and closes. Returns `destroyed`
- `ui.notice.post {title, lines?, tone?}`: show a notice (`tone`: `neutral`, `accent`, `info`, `good`, `warn`, `bad`); the reply is `{id}`. `ui.inspect` `notices` lists the notices posted and the cards on screen (`{window, id, title, lines, tone}`)
- `ui.inspect` `rects` maps each open document's canvas (`canvas.<index>`), each hosted dialog (its `dialogs` id) and `taskBar` to its last on-screen rect `[x0, y0, x1, y1]` in screen points; an id with no rect (absent, behind a modal dialog) is left out
- `ui.pointer` queues its events for the active document's canvas and replies at once; the canvas takes them on its next frame, so a following request sees their effect only after a frame has run. With no open document or no canvas shown it fails with `no canvas to drive` and queues nothing. `modifiers.space` is held as the Space key for the request
- `ui.screenshot {path?, focus?, window?}`: capture the main window, or the document window `window` (its id as `ui.window.open` replied it; `main` is the main window) (PNG). With no path the reply contains
  base64 PNG data; a supplied path may be relative to the automation write root or absolute beneath its canonical or configured spelling. Raises the window first
  (default) because occluded macOS windows stop rendering. A request sent before the first frame
  is queued (within the same limits and deadline) and captures once the window geometry is known,
  as on 0.15. At most four captures may be outstanding (waiting for geometry, rendered or awaiting
  collection), one image may use at most 128 MiB and all of them at most 256 MiB; the budget is
  re-checked when the window changes before a queued request is captured, and an over-budget
  request is refused before it is captured. A request gives up after 8 s (including retries after
  a resize/DPI/zoom change), and a result that arrives after it was cancelled or timed out is
  discarded without a file or a second reply. Any size, scale, zoom, texture-side or minimized
  change between issuance and collection retries the capture even if the values change back, and
  a minimized window fails with an error instead of waiting for the timeout. The
  document (and its activation: a switch away and back) is fixed when the request is accepted: if
  another document becomes active before the capture, the request fails with an error rather than
  saving the wrong document
- `ui.focus`: bring the main window to the front
- `app.open {path}` / `app.save {path?, tgaBits?, ddsCompression?, ddsMipmaps?, quality?, jpegFormat?, tiffCompression?, tiffTransparency?, tiffPyramid?, tiffLayers?, maximizeCompatibility?, pdfSpotPlates?, pdfStandard?, pdfOutputProfile?, pdfBleedMm?, pdfConvert?, documentSave?}` (JPEG: `quality` on the 0–12 scale, `jpegFormat` `baseline`, `optimized` or `progressive`; TIFF: `tiffCompression` `none`, `lzw` or `zip`, `tiffTransparency` and `tiffPyramid` bools; automation never shows JPEG or TIFF Options; PSD/PSB: `maximizeCompatibility` false writes Photoshop's placeholder instead of the merged image (Bitmap, Indexed Color and Duotone documents still write the real image); unset or null: `app.save` without `path` keeps the merged image its PSD has or lacks, as File › Save does, and Preferences › File Handling decides only for a save with a `path`, a PSB, or a PSD whose state is unknown: Always and Ask When Saving write the real merged image, Never the placeholder; `app.save` never opens a compatibility dialog): relative file I/O through the configured automation roots (`app.open` reads under the read root, `app.save` writes under the write root; absolute paths beneath the canonical or configured root are accepted, while `..` and paths escaping the root are refused, and both fail closed when no root was granted). Both reply with `warnings` (import/export notes such as "adjustment layer flattened"; `[]` when none), also shown to the user in the status bar and as a notice (`notices` in `ui.inspect`); `app.open` also returns the `path`, the document `name` and `profile`, what the Color Settings policy of the file's color mode did with its color profile: `{action, embedded?, working?, policy?, mismatch?, inputOnly?}` with `action` `kept`, `converted` (to the working space), `discarded` (the numbers stay) or `untagged` (the file has no profile and stays without one); `null` for a preset file. The policy is applied without a question. Conversion that would change the document's color mode is skipped with a warning, preserving data such as Indexed Color palettes and Duotone inks. If a color transform fails, the document keeps its original profile and the reply warns. If the policy needs a working-space file, the file is read through the automation read capability. Relative paths in Color Settings are resolved from the app's working directory. When the read is denied or fails, the document keeps its profile and the reply warns with the reason. If the file is readable but unusable as a working profile, the policy uses the built-in default and reports the fallback. Directory `.pcraft` (the native on-disk form) loads through the read root's capability, and the single-file (zip) form takes the bytes path. `app.save` also returns the `path` written. `app.save` without `path` writes back only to the document's own PSD, PSB or `.pcraft` file, like File › Save; with Content Credentials on, only to a `.pcraft` file. While a document has Content Credentials on, only a `.pcraft` file holds it (no other format stores the setting): a save to another format with a `path`, by `app.save` or `doc.save`, writes the file but doesn't make it the document's file or mark the document saved. `documentSave` (bool, default true): `app.save` is a document save, so a document with Content Credentials on gets a warning that they could not be attached (except in a `.pcraft` file); `false` makes it an export that says nothing, as the MCP bridge's `doc_export` sends. While a Free Transform box is open on the active document, `app.save` (and MCP `doc_save` / `doc_export` in the window) is refused with "Commit or cancel the transform first" and writes nothing (#26171). `tgaBits` (24 or 32) sets a TGA's bits per pixel: 32 writes the alpha channel (or else the transparency) as its alpha, 24 none; without it, 32 with an alpha channel or transparency, else 24. `ddsCompression` (`none`, `bc1`, `bc2` or `bc3`) and `ddsMipmaps` (bool) set a DDS texture's compression and mip chain; without them, uncompressed without mipmaps. `pdfStandard` (`none`, `x1a2001`, `x3-2002`, `x4-2008`) saves PDF/X, with `pdfOutputProfile` (a built-in CMYK id, `working-cmyk` or `document`; unset, a CMYK document's own profile (the built-in CMYK default when it is untagged), else the working CMYK; the desktop app's own Save As also takes an `.icc`/`.icm` path), `pdfBleedMm` (0–50, the bleed already inside the document) and `pdfConvert` (X-3 and X-4: `false` keeps the colour in the document's profile); without `pdfStandard`, or with `none`, a plain PDF, and `pdfOutputProfile`, `pdfBleedMm` (above 0) and `pdfConvert` are an error then; `pdfSpotPlates` (bool) keeps or leaves out a plain PDF's spot plates, and `true` with a PDF/X is an error. Valid `pdf…` params have no effect when `path` names another format; without `path` a PDF/X `pdfStandard` is an error, since the document's own file isn't a PDF. The rendering intent, black point compensation and the working RGB space of an untagged RGB document come from Color Settings where the save runs, also when an action plays it, as for `edit.convertToProfile` without its own. PDF/X has no spot plates: spot channels are left out and named in `warnings`. An automated save reads no profile file, so it is refused when it would need a working space of Color Settings that is one. Automation saves never show TGA, DDS, JPEG, TIFF or PDF options. Automation opens and saves never fire script events. Use these two rather than `file.open`, `file.save`, `file.saveAs` or `file.saveACopy`, which the control channel refuses (see [Engine commands](#engine-commands))
  To set an exact JPEG or lossy WebP percentage, pass `qualityPercent` as an integer from 1 to
  100. Pass either `quality` or `qualityPercent` for JPEG.
- `app.quit`
- `agents.settings`: the agent settings the window applies now, saved or not, in their saved form (`readRoot`, `writeRoot`, `controlPort`, `allowAgentControl`, `whenAppClosed`). `photocraft-cli mcp` checks the folders in it against its automation roots before it uses the window

## Engine commands

Change the UI language without restarting with `prefs.set`:
`{"path":"interface.language","value":"fr"}`. Supported codes and preview/apply behaviour
are documented in [UI localisation](localization.md). `prefs.get` and the existing preference
store expose and persist the same setting; scripts keep using canonical command IDs.

`engine.execute` runs any command by id. `engine.commands` (or the engine command `command.list`) lists them all, with labels, menu paths, shortcuts, a parameter description, and whether each is currently enabled (reply shape: [Command list replies](#command-list-replies)). Each row carries `enabled` (bool), `disabledReason` (`null` when enabled, otherwise the precondition that failed, such as `"no document open"`, `"no selection"` or `"the clipboard is empty"`) and `needsDocument` (true when the command is off because no document is open, so the first step is to create or open one; a command may still have its own precondition after that, such as an active text layer. False when enabled or off for another reason). With no document open, nearly every document command reports `enabled: false, needsDocument: true`; plan around `needsDocument` rather than reading `enabled` alone (#3664). An unknown command id or method name fails with up to three near matches, for example ``unknown command `engine.commands`; did you mean `command.list`?``; a protocol method sent through `engine.execute`, or an engine command id sent as a method, says which of the two it is. Examples:

| Command | Params |
|---|---|
| `file.new` | `{"width":1920,"height":1080,"mode":"rgb","depth":8,"background":"white"}` |
| `layer.new.layer` | `{"name":"Ink"}` |
| `layer.select` | `{"layer":id\|str,"mode":"replace\|toggle\|range\|add\|remove"}` or `{"name":"Background","occurrence":0?}` (occurrence is zero-based document walk order; required for duplicate names): ⌘-click = toggle, ⇧-click = range; `document.inspect` reports `selectedLayers` and a per-layer `selected` flag |
| `channel.target` / `channel.setVisible` / `channel.toggleColors` | Channels panel target and eyes (`"composite"`, colour name, alpha index or name, `"quickMask"`). `channel.toggleColors` shows every colour channel, or hides them when an alpha channel, the Quick Mask or a layer mask is shown with them (the key left of 1; a spot channel counts only when it is the target, since its ink is part of the normal picture); a layer mask shown by itself switches between `view.layerMask`'s `overlay` and `gray`. `document.inspect` (and `channel.list`) report `channels`: composite/colour/alpha rows with visibility, channel options, `quickMask`, `target`. Pixel commands without a `target` param follow the targeted channel |
| `channel.options` | `{"channel":index\|name\|"quickMask"\|"mask",…}`: Channel Options (name, `indicates`, overlay `color`, `opacity`/`solidity`). On `"mask"` it is Layer Mask Display Options: the `color` and `opacity` of every layer mask's rubylith (`\`, ⇧⌥-click), kept in the preferences as `layerMaskOverlay` (not an undo step) and returned under that key |
| `layer.setProps` | `{"layer":id?,"name":…,"visible":…,"opacity":0..1,"blend":"Multiply"}` |
| `layer.fillBehind` | `{"layer":id\|name?,"color":"#rrggbb"\|[r,g,b,a?]?,"cmyk":[c,m,y,k]?}`: add a Solid Color fill layer named `Background N` directly below the layer (default the active one; never under the Background layer; for a clipped layer, below its clipping base, so the fill stays outside the clipping mask) in one undo step named `Background Solid Fill`, and make it active. The colour defaults to the foreground. `cmyk` (each ink clamped to 0..1) is used only in a CMYK document, which keeps exactly those inks; other modes take the fill colour from `color`. Returns `{layer}`. |
| `layer.setPosition` | `{"layer":id?,"x":px,"y":px,"anchor":"topLeft\|top\|topRight\|left\|center\|right\|bottomLeft\|bottom\|bottomRight"?}` → `{"bounds":[x,y,w,h]\|null}`: moves the layer (default: the active one) so the anchor point of its `layer.list` bounds lands on document point `(x, y)` (default anchor `topLeft`; `center` is the middle rounded down; `right` and `bottom` are the far edges). One Move step, run as `layer.translate` with the delta worked out from the layer's bounds at that moment, so linked layers follow, a position-locked layer (even when it is already there), a hidden layer or several targeted colour channels refuse it, and a layer with no pixels is an error. A shape layer partly off the canvas is placed by its whole extent, as Align measures it, while the reply gives its render clipped to the canvas, as `layer.list` does. On a document with artboards, canvas growth can shift the document's origin, so the reply's `bounds` are the final ones and may differ from `(x, y)` |
| `layer.fill.solidColor.set` | `{"layer":id?,"document":id?,"color":"#rrggbb"}`: edit a Solid Color Fill in one undo step; RGB without alpha preserves the fill's alpha. Float RGB arrays and a stored `Color` are also accepted. `document` rejects stale dialog targets. |
| `layer.fill.pattern.set` | `{"layer":id?,"document":id?,"pattern":id\|name?,"scale":1..1000?,"angle":-180..180?,"link":bool?,"phase":[x,y]?}`: edit a Pattern Fill (the Pattern Fill dialog's OK) in one undo step; omitted values keep the layer's, `phase` `[0,0]` is Snap to Origin. `layer.layerContentOptions` on a Pattern Fill layer opens the Pattern Fill dialog. `layer.newFillLayer.pattern` from a menu (no params) is a two-step flow: it first replies with the id of a New Layer properties form (fields `name`, `color`, `clipToPrevious`, `mode`, `opacity`; it makes no layer), and confirming that form with `ui.dialog.confirm` opens the Pattern Fill dialog under a new id, which `ui.inspect`'s `dialogs` lists on top, with the changed properties carried into its preview and the creation. A confirm that finds the active document, the insertion layer, or the empty layer the fill would take over changed opens no Pattern Fill dialog and the app reports it; it is not a control error, so look at `ui.inspect` before setting pattern fields. Confirming the Pattern Fill dialog after such a change creates nothing either. The same command from the Layers panel's footer opens the Pattern Fill dialog directly. |
| `layer.layerMask.edit` | `{"layer":id?,"document":id?,"density":0..100?,"feather":0..1000?}`: edit pixel-mask Density (%) and Feather (px) without changing mask pixels, including adjustment masks. At least one setting is required; `document` rejects stale targets. A shared `coalesce` key groups slider updates into one undo step. A step that changes only Density is named "Layer Mask Density Change", only Feather "Layer Mask Feather Change". |
| `layer.layerMask.reset` | `{"layer":id?,"document":id?}`: fill the pixel mask with white (all revealed) in one "Reset mask" step, keeping its density, feather and enabled and linked states; the layer-mask task bar's Reset layer mask. A layer without a pixel mask is refused. |
| `layer.setExpanded` | `{"layer":id?,"expanded":bool?,"all":bool?}`: open/close a group in the Layers panel (no `expanded`: toggle; `all`: every group). A view change saved with the document (PSD open/closed folder), not an undo step; `document.inspect` reports `expanded` on groups |
| `layer.newAdjustmentLayer.hueSaturation` | `{"hue":30,"saturation":10}` |
| `paint.stroke` | `{"points":[[x,y,pressure],…],"size":20,"color":"#ff0000"}`. Brush and Pencil live previews follow the targeted colour component, as their commit does; untargeted native samples and transparency stay unchanged. With composite visibility enabled, painting white into Green over opaque black appears green while dragging and after release. Over opaque yellow, the stroke stays yellow because Red stays at full intensity. |
| `select.rect` | `{"x":0,"y":0,"width":100,"height":50,"mode":"add","ellipse":false}` |
| `document.inspect` | `{}`: layer tree, history, snapshots (`[{id, name}]`, for `history.selectSnapshot`; id 0 is the document as opened, unless `history.options` `automaticallyCreateFirstSnapshot` is off; with `automaticallyCreateNewSnapshotWhenSaving` on, each save of a changed document adds one named `HH:MM:SS`, or `Snapshot N` in the browser; every snapshot keeps its copy of the document for the session: its tiles count against the History & Cache budget by dropping the oldest history states, but snapshots are never dropped themselves), selection bounds |
| `layer.list` | `{"document":index?,"flat":bool?}`: just the layers, top-down: `id`, `name`, `kind`, `visible`, `bounds` (`[x,y,w,h]` or null), `selected`, `active`; groups list their `children`, or with `flat` every layer is one row with its `depth` and `parent` group id |
| `document.pixel` | `{"x":10,"y":10}`: composite RGBA, four floats 0..1 (not 0..255) |
| `document.presets.list` | `{}` → `{presets:[{name,settings}]}`: saved New Document configurations |
| `document.presets.save` | `{"name":"Product square","settings":{"width":1600,"height":1600,"background":"transparent"}}`: save a snapshot; names are trimmed, 1–255 characters, and ASCII case-insensitive duplicates are rejected |
| `document.presets.get` | `{"name":"Product square"}` → `{preset,params}`: fetch settings; pass `params` to `file.new` to create a document, optionally adding a document `name` |
| `document.presets.delete` | `{"name":"Product square"}`: delete the named saved configuration |
| `document.recent.list` | `{}` → `{recent:[settings]}`: File › New › Recent, the settings of the documents last created with the New Document dialog, newest first (at most 20) |
| `document.recent.add` | `{"settings":{…as document.presets.save}}`: put settings first in Recent (the dialog does this after Create; equal settings stay separate entries, as in Photoshop); not recorded into actions |
| `type.hitTest` | `{"layer":id?,"x":px,"y":px}`: character under a document point. No `layer` picks the topmost visible type layer there. Result `{"layer","index","line","inside"}` |
| `type.caret` | `{"layer":id?,"index":char}`: caret segment in document pixels, `{"index","line","segment":[[x,y],[x,y]]}` (rotated and vertical type included; moved by the baseline shift of the character before the caret, or of the first character at index 0; a pending shift set at a bare caret in the editor, before anything is typed, is not included) |
| `type.navigate` | `{"layer":id?,"index":char,"move":"wordPrev\|wordNext\|linePrev\|lineNext\|lineStart\|lineEnd\|start\|end","x":px?}`: neighbouring caret. `x` keeps the column across line moves. Result `{"index"}` |
| `actions.list` | `{}` → `{actions:[{name, steps, set}], sets, recording, toolRecording}`. `sets` lists every set in panel order, empty ones included. Action and set names are unique |
| `actions.get` | `{"action": name or index}` → `{name, steps:[[id, params], …], disabled:[step, …]}`. `steps` is the shape `file.automate.batch` and droplets take; `disabled` lists the 0-based steps playback skips |
| `actions.record` | `{"name":"Red"}` starts a new action (default name `Action N`). `{"action": name or index}` appends to one that exists |
| `actions.stop` | `{}` → `{action, steps}`. Copies replayable journal entries since `actions.record` (queries and action-editing commands omitted). For portable playback, an active `layer` id is dropped only when it is the sole selected layer and does not supply source content (`layer.new.frame`, `select.loadSelection`, `type.createSelection`, `edit.checkSpelling`; a Check Spelling step keeps only `allLayers`, as the reference application's step does). Otherwise, including when several layers are selected, it is recorded by its unique name; `layer.select` records `{"name":"Layer","occurrence":0}`. Type tool keystrokes on a new layer fold into its `type.create` step; edits on an existing text layer retain separate replacements so styled text between edited spans survives replay. For commands other than `layer.select`, ambiguous layer names keep the id and require a unique name for portable playback |
| `actions.play` | `{"action": name or index, "set": set?, "from": step?}`. `from` and `failed.step` are 0-based. A `set` qualifies the name: the call plays that action set's child and fails when the set holds no action of that name, rather than reaching the action of that name in another set (#11523); a `set` that is not a name, or an empty one, is refused instead of ignored, and a numeric `action` names a row of the list outright. Returns `{action, ran, failed?:{step, id, error}}` and still returns ok when a step fails, so a partial run is reported. `ran` counts the steps that completed, not the edits they committed: a step that changes nothing (for example `select.loadSelection` of the transparency of a group that isn't an artboard, which returns `loaded:false`) counts in `ran` and adds no history. By default the play leaves one history entry, `Action: <name>`, and none when it ends with the document, its colour samplers and the symmetry (where a step records it in the history) as they were; with `actions.setHistory {"singleState":false}` each step that edits leaves its own. Steps that clear or purge the history are the exception. `history.clear` adds no entry: with no edit after it the list stays cleared, without an `Action: <name>` entry, until `edit.undo` brings the rows back (by default with one `Action: <name>` entry for what earlier steps changed). `edit.purge.undo`, `edit.purge.histories` and `edit.purge.all` cannot be undone, and the steps before them are not folded into `Action: <name>`. After a clear or a purge, later edits are grouped from that point. As before any other command, a moved floating selection drops before the play and adds its own entry (`Move` by default), also when no step changes anything; a piece moved back to where it was cut adds none if it is a layer mask's or holds no pixels. To undo a play, compare the history in `document.inspect` before and after instead of undoing `ran` times. Supports nested action calls up to 16 levels, rejecting cycles. While recording, playing another action appends one named `actions.play` step instead of its expanded commands. On an untrusted session each step is authorized the same way as a top-level command |
| `actions.move` | `{"action": name or index, "step": index?, "to": index}` moves a step within its action, or moves the whole action when `step` is omitted. `to` is the final zero-based index. Pending steps can be reordered while recording; invalid moves leave the list unchanged. |
| `actions.delete` | `{"action": name or index, "step": index?}`. With a zero-based `step`: `{action, deletedStep, steps}`, also allowed while recording. Without `step`: `{deleted}`, refused while recording |
| `actions.toggle` | `{"action": name or index, "step": index?, "enabled": bool?}` → `{action, disabled}`. Switches one 0-based step (pending recorded steps included) on or off; omitting `enabled` flips it. Without `step`, switches every step: on unless all already are. Playback, Batch and droplets skip steps that are off. In the desktop panel, click a step's check box |
| `actions.rename` | `{"action": name or index, "name": str}` → `{action, index}`. Empty, whitespace-only or duplicate names are rejected and keep the old name. Nested `actions.play` steps that call the action by name and its function key follow the new name. In the desktop panel, double-click an action's name to rename it in place (Enter commits, Esc cancels) |

The Actions list fills the resizable dock group.

Newly recorded Layers eye gestures resolve their targets by layer name and duplicate-name
ordinal during playback rather than retaining a document-local layer id. A missing target
reports a failed step instead of changing another layer.

The Actions panel shows replayable steps immediately while recording. Click an individual
step to select it, then use the trash button to remove that step; selecting the action
heading instead targets the whole action. Step deletion also works during recording
and does not undo the document edit. The control equivalent is
`actions.delete {"action": "Name", "step": 0}` (zero-based). Omitting `step` deletes
the whole action, which still requires recording to be stopped.
A step or action row dragged onto the trash is deleted without a confirmation, and one dragged onto the plus button is duplicated right after itself (`actions.duplicate`), as in Photoshop.

Desktop actions also record and replay View › Fit on Screen (`view.fitOnScreen`),
100% (`view.actualPixels`), Zoom In and Zoom Out through their menu commands or shortcuts.
Select an action and press Record to append steps; the plus button starts a new action.
A final `["view.fitOnScreen", {}]` step fits the resized document when the canvas is laid out.
Headless playback reports unsupported view commands as failed steps.

In the desktop Actions panel, right-click an action to assign a function key (F1–F12),
or choose None to remove it. The binding follows the action name (`actions.play:<name>`), which is
unique in the library, and is saved in preferences. For example, the existing
`edit.keyboardShortcuts` command accepts
`{"set":{"actions.play:My action":"F6"},"allowUnknown":true,"removeConflicts":false}`.
A named action takes precedence over the ordinary menu shortcut while it exists and is bound;
removing its binding or deleting it restores that menu shortcut. The panel moves a key away
from another action when assigning it. An actions file that stored keys and calls by action id
(`actions.playById:<id>`, `actionId`) loads with them moved to the names once. Action playback
still checks each nested command's automation permissions.

UI-level commands (`view.zoomIn`, `window.theme.pro`, `edit.search`, …) are also accepted by `engine.execute` and `ui.menu.invoke`.

When `view.screenMode.fullScreen` opens a notice, either method waits for its answer by default (`wait: true`). Answer the notice in the app or use a second authenticated connection to get the dialog ID from `ui.inspect` and send `ui.dialog.confirm` or `ui.dialog.cancel`. The existing reply timeout still applies. Confirmation returns success and cancellation leaves the current mode unchanged and returns `cancelled`. With `wait: false`, the original call returns `{dialog}` immediately and the same controls can answer the notice.

Commands that read or write files by path, instead of through the automation roots, are refused with "automation command `…` uses ambient filesystem paths and is disabled; use capability-scoped document methods". That covers every `file.*` command except `file.new`, the `file.close*` commands and a few path-free ones such as `file.fileInfo` and `file.setContentCredentials`, so `file.open`, `file.save`, `file.saveAs` and `file.saveACopy` always fail here: open and save with `app.open` / `app.save`. Path parameters of other commands (`layer.exportAs {path}`, `filter.distort.displace {mapPath}`, preset imports, and plug-in install/reload) are refused the same way. So is the live preview of a dialog the client opened or edited (through `ui.dialog.*`, a menu click or synthetic input): a Displace map or Color Lookup file it would refuse on OK is not read for the preview either, and the canvas shows the document unchanged with the refusal as a notice. `prefs.set` rejects whole-preference updates and file-backed sections (`colorSettings`, `scriptEvents`, `historyLog` except its `contentCredentials` group, `plugIns` and `scratchDisks`) so automation cannot configure ambient file access indirectly. For the same reason it rejects `general.autoUpdateOpenDocuments` (Auto-Update Open File-based Documents), and a whole `general` update whose value names it (or is not an object): with it on, the desktop reads open documents' files again with its own file access. Image › Mode conversions run on the desktop too, but never read a colour profile from a file: a `profile` path is refused, and `image.mode.rgb`, `image.mode.grayscale` and `image.mode.cmyk` without a `profile` (or with `working`/`default`) are refused when Color Settings sets that working space to an `.icc` file rather than a built-in profile, as is `image.mode.indexedColor` with a `foreground` or `background` matte when the working RGB is one (pass the matte as `#rrggbb`); a document with no embedded profile is taken in Color Settings' working space of its mode, so on an untagged RGB or Grayscale document (and an untagged Indexed Color one going back to RGB) those conversions and mattes are refused too when that working space is an `.icc` file, until a built-in profile is assigned with `edit.assignProfile`; pass a built-in id of the target mode to convert regardless of the user's settings, such as `srgb` or `adobe-rgb-compat` (RGB), `dot-gain-20-compat` or `sgray` (Grayscale) and `coated-cmyk` (CMYK); `edit.profileInfo` lists them. The rules are in `crates/automation/src/workspace.rs`.

Embedded Smart Objects can be opened with `layer.smartObjects.editContents {layer?}` or
unpacked with `layer.smartObjects.convertToLayers {layer?}`. This includes Photoshop sources
stored by UUID in the document's embedded linked-layer blocks. Sources requiring a disk read
remain refused, including nested linked objects that need re-rendering during unpacking.
In the opened contents document, use `layer.smartObjects.saveContents {}` to update the parent
in memory, or close the dirty contents document. For nested objects, save from the deepest
contents outward. `app.save` exports the active document to a scoped file; it is not a substitute
for Save Contents. Save the parent document to disk when the edits are complete. These rules
also apply to recorded actions and synthetic UI input; interactive desktop commands retain
their usual file access. Source replacement, relinking and export commands remain restricted.

`type.editText` starts inline editing of the active type layer and selects all its text, like
double-clicking its thumbnail in Layers. Text input, Commit and Cancel use the existing Type tool
editing session; non-type layers return an error without changing the tool or document.

### Selected colour channel sets

`channel.target {"colors":[0,2]}` selects native colour components. Shift-click is
`channel.target {"channel":{"color":1},"extend":true}`: toggle that component,
starting from all colour components when the composite is selected. Masks and saved
channels cannot join a colour set. All components selected becomes the composite.
Channel inspection adds `selectedColors`; the legacy primary `target` remains.
Applicable drawing, adjustment, clipboard and filter commands follow the selected
set, or accept `"target":{"colors":[0,2]}` explicitly. Invalid or empty sets fail
without a document edit. Move, Free Transform, rotate/flip and Warp accept colour
sets and capture one shared geometry. Camera Raw, Content-Aware Scale, Puppet Warp,
Perspective Warp and copy-transform of a partial set remain unsupported. See [selected colour editing](multi-channel-editing.md).

### Command list replies

`engine.commands` (control channel and `serve`), the engine command `command.list` and the MCP
tool `command_list` all reply with a bare JSON array, not an object: there is no
`{"commands": [...]}` wrapper. On the control channel and `serve` the array is the reply's
`result` (`{"id":1,"ok":true,"result":[…]}`); the MCP tool returns it as its JSON text.
Each element describes one command, in registry order:

```json
{"id":"file.new","label":"New…","menu":["File"],"shortcut":"Cmd+N","params":"{\"width\":1..300000=1920,…}","enabled":true,"disabledReason":null,"needsDocument":false}
```

| Key | Type | Meaning |
|---|---|---|
| `id` | string | The id to pass to `engine.execute` / `command_run` |
| `label` | string | Menu label |
| `menu` | array of strings | Menu path above the item (`[]` for commands without a menu item) |
| `shortcut` | string or `null` | Default shortcut, e.g. `"Cmd+Shift+X"` |
| `params` | string | Human-readable parameter doc (not a JSON schema) |
| `enabled` | boolean | Whether the command can run in the current state |
| `disabledReason` | string or `null` | Why the command can't run now (`null` when `enabled`) |
| `needsDocument` | boolean | `true` when it is off because no document is open (#3664) |
| `keywords` | string, optional | Other names the command is found by (#5060), e.g. `select.rect`'s Elliptical Marquee; only present on commands that have them |

Filtering narrows the same array without changing its elements: `serve`'s `engine.commands
{filter}` and the MCP tool's `filter` keep commands whose id, label or keywords contain the text
(case-insensitive), and the MCP tool's `enabled_only` keeps those with `enabled: true`. The
desktop control channel's `engine.commands` takes no filter and always returns every command.
The shape is pinned by a test in `crates/automation/src/rpc.rs` (#3684).

### Background jobs (#210)

Long commands (every `filter.*`, `edit.contentAwareFill`, `edit.contentAwareScale`, `file.automate.photomerge`, `brush.presets.importAbr`), file opens, file places (`file.placeEmbedded` / `file.placeLinked`, File › Place and files dropped on the canvas: the file is read, decoded and resized on the worker, the layer is inserted when the job lands and Free Transform starts then) and interactive saves (File › Save, Save As and the TIFF Options continuation, #2017) run as background jobs in the desktop app: the window keeps drawing, the status bar shows progress with a Cancel button, and jobs that lock the active document show a modal progress dialog (Esc cancels; a place shows its progress in the status bar only, so the view stays free to pan and zoom). `engine.execute`, `ui.menu.invoke`, `ui.dialog.confirm` and `app.save` still wait for the result by default; pass `"wait": false` to get `{job, pending: true}` at once, then poll `jobs.list` (`state`: running, done, failed, cancelled; `progress` 0–1; the result or error) and stop it with `jobs.cancel {job}`. A cancelled or failed job leaves the document unchanged, except that a filter started with `"rasterize": true` keeps its `layer.rasterize.*` step (`edit.undo` takes it back), whereas `filter.lastFilter` on a type layer brings the type layer back unless the document was closed or changed meanwhile, a history step was recorded on it meanwhile (a Color Sampler added, say), or the action being recorded took in the rasterize step, and a save that put a path being drawn with the Pen or Curvature Pen into the document, so the file would have it, keeps that History step (drawing carries on, and `edit.undo` takes the step back). The same step stays when `app.save` is refused or fails after it (the memory limit, a mockup exported over its own file, another save writing the file, or the write itself) and when a dialog the save goes on to open is cancelled: a format options prompt, the changed-on-disk prompt, or the Save dialog File › Save opens when the document's own file can't hold the document (a flat file with more than one layer; a shape being drawn is not put in until that dialog is answered); a folder Batch can already have written earlier output files. A cancelled Batch has `state: "cancelled"` with its partial `result` in `jobs.list`; a waiting control request receives `{"ok":false,"error":"cancelled","result":…}`, and an MCP call through the app bridge gets the error `cancelled; partial result: {…}`. A Batch already asked to stop, or past its last input, is listed with `reason: "finishing"`. A save that has started replacing its file can no longer be cancelled: `jobs.cancel` leaves it running and lists it in `notCancelled: [{job, reason: "committing"}]` (next to `cancelled`, the number of jobs it did cancel); the save then ends as done or failed like any other. Closing its document doesn't stop it either. While a job runs, commands that would edit its document fail with "… is still running on this document". `ui.inspect` reports `jobs` (running jobs, opening files, saving files, the file being placed). Set `PHOTOCRAFT_INLINE_JOBS=1` to run everything inline. The web build has no threads: there a file place is the only job, and it runs a few milliseconds per frame on the UI thread (the same progress, cancel and result); every other command is inline.

## Preferences

Preferences (Edit › Preferences, grouped like Photoshop's dialog sections) live in the engine, so
the same commands work in the app, the CLI and headless MCP. Paths are dotted camelCase keys:
`<section>.<key>`, with sections `general`, `interface`, `workspace`, `tools`, `historyLog`,
`fileHandling`, `export`, `performance`, `scratchDisks`, `cursors`, `transparencyAndGamut`,
`unitsAndRulers`, `guidesGridAndSlices`, `plugIns`, `type`, `enhancedControls`, `rawDefaults`,
`integrations`, plus `shortcuts.<command id>`, `menus` (`hidden`, `colors.<id>`), `toolbar`
(`hidden`, `order`) and `colorSettings` (Edit › Color Settings).
`integrations` drives the agent connection while the desktop app runs (`allowAgentControl` also
when it starts); see [Without `--control`](#without---control-preferences--integrations).

| Command | Params |
|---|---|
| `prefs.get` | `{"path":"performance.historyStates"}`; no path returns everything |
| `prefs.set` | `{"path":"cursors.painting","value":"precise"}` or `{"values":{"unitsAndRulers.rulers":"cm","guidesGridAndSlices.gridColor":"#ff8800"}}`. Values are validated (choices, ranges, `#rrggbb` colours, shortcut syntax); a batch applies all or nothing. A section path takes an object and merges it key by key |
| `prefs.reset` | `{"path":"performance"}` (a section or key); no path resets everything. An individual `shortcuts.<id>` or `menus.colors.<id>` reset removes the override and returns `null`, including when it is already absent |
| `edit.preferences.<section>` | the section's values; in the app (no params) it opens the Preferences dialog on that section |
| `edit.keyboardShortcuts` | `{"set":{"edit.fill":"Cmd+Shift+F"},"reset":true\|["id",…],"removeConflicts":true,"filter":"blur","list":false,"importKys":"<.kys XML>"}`: returns overrides, matching commands and conflicts. A shortcut moved to another command is removed from its old owner unless `removeConflicts` is false. `""` removes a shortcut, `null` restores the default. The held temporary tools are bindable too: `tools.temporary.hand` (Space; also repositions a selection being drawn), `tools.temporary.zoomIn` (Cmd+Space), `tools.temporary.zoomOut` (Alt+Space; Alt added to a held Zoom In, Cmd+Alt+Space, zooms out too), `tools.temporary.erase` (`` ` ``; with the Brush or Pencil, a stroke started while it is held is in Clear mode, `paint.stroke`/`paint.pencil` `"mode": "clear"`, erasing with that tool's brush; with every other tool its press runs `channel.toggleColors`, as long as the keys of neither command have been changed and no menu is open); they list with `"hold": true`. ⌘ (Ctrl off the Mac) held alone is the Move tool with the painting, retouching and other non-selection tools, as in Photoshop; it is a modifier, not a binding. `importKys` applies a Photoshop `.kys` set (the file's XML text, at most 4 MiB): rows are matched to commands by our id (`pc-id`, in sets PhotoCraft exported) or else by menu label, a key equal to the default restores it, keys also given in `set` win, and the result gains `import` (`name`, `imported`, `set`, `unknown`, `unreadable`, `alternates`, `toolKeys`, `windows`). A set saved by Photoshop on Windows (no ⌘ or Opt anywhere, Ctrl used) reads Ctrl as the primary modifier, so `Ctrl+L` is the `Cmd+L` default (`windows: true`). Tool keys are matched to tools by `pc-id` or name (a tool's own letter keeps its Shift cycling); `import.tools` lists the keys given. In the app it opens Keyboard Shortcuts and Menus (`ui.menu.invoke` replies `{"dialog": "shortcuts"}`, the id `ui.inspect` lists it under and `ui.dialog.cancel` closes it by), whose Import Shortcuts… button loads a `.kys` set into the dialog (opening or dropping a `.kys`, or Photoshop's live `Keyboard Shortcuts.psp`, does the same). On a desktop with Photoshop installed, the first launch that has no shortcut overrides yet asks whether to import the newest install's live set (Import / Don't Import; `ui.inspect` shows it as `kysOffer`); the answer is recorded in the preferences as `dialogs.photoshopShortcuts`, so it is asked once. **Sets** (Edit › Keyboard Shortcuts › Set): `useSet` loads a saved set's bindings (`""` or `"PhotoCraft Defaults"`: the defaults) before the call's other changes; then `saveSet` saves the bindings as they end up under a name and uses it, `deleteSet` removes one (the bindings stay), `sets` replaces every saved set (`{"<name>": {"shortcuts": {…}, "alternateShortcuts": {…}}}`, the dialog's OK) and `activeSet` names the set in use without loading it. Names are trimmed, 1–64 characters, at most 64 sets. Every reply has `sets`, `activeSet` (`""` for the defaults), `defaultsName` and `modified` (the bindings differ from the set in use). `exportKys: true` adds `kys`, the bindings of every bindable command and tool as a `.kys` file (Photoshop's macOS key spelling; each row carries our id as `pc-id`, so the file imports back exactly); `summarize: true` (or `{"mac": false}`) adds `html`, Photoshop's Summarize page. A bad parameter anywhere in the call, an export path that can't be written included, changes nothing. **Headless parity:** the shell's commands (View › Zoom In, the panels; `photocraft_engine::shell_commands::SHELL_COMMANDS`) and the tools (`tools.select.<tool>`, listed with `"tool": true`) are bindable, listed, imported, exported and checked for conflicts without the UI; tools may share a key (they cycle with Shift, so a shared letter is no conflict), while a command given a tool's key takes it from the tools. Keys the system takes first (Alt+Tab, Alt+F4, Ctrl+Alt+Delete everywhere but the Mac, plus Ctrl+Esc and Ctrl+Shift+Esc on Windows and Ctrl+Alt+F1–F12 on Linux; ⌘Tab, ⌘`, ⌘⌥Esc on the Mac) are refused, and left out of an imported set (`import.reserved`). Files: `importKys: {"path": …}` reads a `.kys`, `exportKys: {"path": …}` and `summarize: {"path": …}` write the file (the reply has `kysPath` / `htmlPath`); automation (MCP) refuses these paths, as it does `actions.save`'s |
| `edit.menus` / `edit.toolbar` | `{"hide":["edit.fade"],"show":[…],"color":{"edit.fill":"red"},"reset":false}` / `{"hidden":["Sponge"],"order":[…]}`. `hide`, `show` and `color` also take a submenu id, its English titles joined by ` > ` (`"Edit > Paste Special"`): a hidden submenu leaves the menus with everything in it, a coloured one tints only its own row; `"File > Open Recent"` can't be hidden. **Sets** (Edit › Menus › Set, the menu list's own set: the shortcut sets above are a separate list): `useSet` loads a saved set's menus (`""` or `"PhotoCraft Defaults"`: the built-in set, whose menus are empty) before the call's other changes; then `saveSet` saves the menus as they end up under a name and uses it (New is a `saveSet` under a fresh name), `deleteSet` removes one (the menus on screen stay; deleting the set in use moves the row back to the built-in set), `sets` replaces every saved set (`{"<name>": {"hidden": […], "colors": {…}}}`, the dialog's OK) and `activeSet` names the set in use without loading it. Names are trimmed, 1–64 characters, at most 64 sets, the built-in name is reserved. Every reply has `sets`, `activeSet` (`""` for the built-in set), `defaultsName` and `modified` (the menus differ from the set in use, which is what marks the row "(modified)"). `"color"` value `"none"` means no colour and is not stored. A bad parameter anywhere in the call changes nothing |
| `edit.colorSettings` | `{"workingRgb":"display-p3","workingCmyk":"coated-cmyk","workingGray":"sgray","policyRgb":"preserve\|convert\|off",…,"askOnMismatch":true,"intent":"perceptual","bpc":true}`; honoured when opening files (`file.openAs`, the app's File › Open) and by Image › Mode and "working" profile specs. `color.profileMismatch {"action":"preserve\|convert\|discard\|assignWorking"}` answers the mismatch prompt |

Values the app honours live: history states (every open document), effect-cache budget, interface
theme, canvas colour and border, checkerboard size and colours (CPU and GPU canvas), gamut warning
colour and opacity, guide/grid/smart-guide colours and styles, grid spacing and subdivisions, ruler
units (rulers, Info panel, Image Size default unit), image interpolation (Image Size default),
painting and other cursors, zoom with scroll wheel, Use Shift Key for Tool Switch, Bundle Arrow-Key
Nudges and Nudge Bundle Pause (arrow keys sent with `ui.key` that follow each other within the pause
nudge the layers, selection outline or Free Transform box as one history step; an agent calling
`layer.translate` or `select.transformSelection` itself gets the same with a shared `coalesce` key),
keyboard shortcuts, hidden and coloured menu items, autosave interval and crash recovery, and the history
log text file. GPU on/off and the GPU tile size apply at the next launch.

The desktop app stores them in `config.toml` (read from an older `preferences.json` until the first save) in the platform config directory (macOS
`~/Library/Application Support/Photocraft`, Windows `%APPDATA%\Photocraft`, Linux
`$XDG_CONFIG_HOME/photocraft`; override with `PHOTOCRAFT_CONFIG_DIR`); autosaves go to its
`Recovery` folder (on Windows to `%LOCALAPPDATA%\Photocraft\Recovery`, out of the roaming
profile, and on Linux to `$XDG_STATE_HOME/photocraft/Recovery`, by default
`~/.local/state/photocraft/Recovery`, out of the config folder; autosaves left by earlier
versions move there at startup), and the window size and
position, the dock width and floating-panel geometry
to `ui.ron` beside it (a file holding values that would crash startup is discarded). In portable mode (a `portable.txt` or `PhotoCraft.portable` file beside the
executable, as in the Windows portable zip) that directory is `PhotoCraftData` next to the
executable instead. The web build keeps them in `localStorage`. A save writes only the values
this instance changed since it last loaded or saved them over what storage holds now, so a second
browser tab (or app window) never reverts the other's changes; for a value changed in both, the
latest save wins. A failed write stays pending and is retried (after 2 s, doubling up to 30 s, and
sooner after a further change); the status bar reports the first failure and a notice a
persistent one.

User and imported (`.abr`) brush presets live in the config directory's `Presets` folder: one
`.pcbrushes` JSON file per preset group, content-addressed tip bitmaps under `tips/`, and an
`index.json` with the group order and deleted built-ins (see `photocraft_engine::preset_store`).
The store loads in the background at launch and syncs after every brush preset change; built-ins
are never written. The Actions list is `actions.json` in that same folder and survives a restart.
Headless CLI/MCP sessions and the web build keep brush presets and the action list for the session
only, unless a store is attached. Gradient presets (including imported `.grd` groups) persist with
the preferences.

`brush.presets.exportAbr` writes brushes to an `.abr` file that `brush.presets.importAbr` reads back:
`{"presets":["Chalk 2"],"groups":["Ink",["Kit","Wet"]],"path":"kit.abr"}` takes exact brush names, group
names and folder paths (with the folders below them) and keeps the folders in the file; with neither
`presets` nor `groups` it writes the current preset. Without `path`
the bytes come back as base64 in `data`; under an automation workspace `path` is refused, so use
`data` there. A reply holds at most 8 MiB (see [Transport limits](#transport-limits)), so a file over
about 6 MB fails: export fewer brushes at a time. `warnings` names each setting the format can't hold (response curves, the brush colour and
a few more) and the brushes it was dropped from.

`brush.presets.importAbr` and `gradient.presets.importGrd` never overwrite a group by default: a
file whose group name is already taken imports beside it as `<group> 2`, `<group> 3`… (gradients:
`<group> (2)`, `<group> (3)`…), and the
result's `group` names the one it landed in. Pass `"replace": true` to delete that group's own
presets first (built-in brushes are kept); the preset libraries are outside document history, so
this can't be undone (#10640). In the app, opening such a file (`app.open`, File › Open,
drag-and-drop, Import Brushes…) shows a prompt instead: `ui.dialog.confirm` imports as a new
group, `ui.dialog.set {"choice":"replace"}` then `ui.dialog.confirm` replaces, and
`ui.dialog.cancel` imports nothing.

Named New Document presets also persist with preferences (`presets.documents`) on desktop and
web. In File › New, the save icon right of Name (Save Document Preset, proposing the next free
`Saved N`) saves the current form; the Saved tab selects a configuration or deletes it.
Selection only fills the form: Create still runs `file.new`, and the document name is
independent of the preset name. Settings include pixel width/height, resolution in ppi,
mode, depth, background, and display `unit` (`px`, `in`, `cm`, `mm`, `pt`, `pica`) and
`resolutionUnit` (`in`, `cm`). The defaults match File › New. Background Color captures the
toolbox colour as `backgroundColor: [r,g,b]` (0..1), so reusing it does not follow later toolbox
changes. Up to 256 presets are kept. Invalid saved entries are skipped independently; other
presets and preferences still load. Automatic Recent configurations are separate follow-up work.

## Performance report

Help › Performance Report… (`ui.menu.invoke` with `help.performanceReport`, desktop only) times a fixed
set of operations and makes a JSON report the user can save, read and share. Without parameters it opens
the question that starts it. `{"start": true}` starts at once and replies `{"running": true}`; add
`"quick": true` for a short check whose times say little. `{"status": true}` replies `{running, report}`,
where `report` is the last finished report or `null`; starting a run clears it, so fetch it first (a run started with `start` opens no dialog at its end), and `{"cancel": true}` stops a run. A run is refused
while another runs or a cancelled one still finishes its last measurement, during an open edit or dialog,
while an action is recorded and while background jobs run. Closing the app stops it. While it times the window,
requests that could change a document or drive the pointer are refused. It opens a test document
in a tab, closes it again and gives back the active document, the tool, its options and the brushes.

`photocraft-cli perf-report [--out FILE] [--quick]` makes the report without a window: the machine, the
plug-ins loaded in that process and the engine's times, under default settings.

## Update checks

On desktop, Help › Check for Updates (`ui.menu.invoke` with `help.checkForUpdates`) starts a
background check; `ui.inspect` `updates` is `{supported, currentVersion, status}`, where `status`
is the update window's message (`null` while idle). No document is required and the check adds
no history or journal entries. Its reply is that of `updates.status`, which reads the check and takes no
parameters: `{supported, currentVersion, result}`. `result.status` is `idle`, `checking`, `upToDate`,
`available` (with `release`: `{version, url}`) or `failed` (with `message`). It answers while a dialog
is open, so a client can poll it. Headless and web sessions without a release transport report
`supported: false`.

Set `general.automaticallyCheckUpdates` with `prefs.set` to enable or disable the next
desktop startup's single check (enabled by default). Manual checks still work when automatic checks are off.
`ui.inspect` includes `updates` and `updatesOpen`; `ui.set {"updatesOpen": false}` closes
the non-modal update window.

## Snapping

With View › Snap on, tool gestures snap to the View › Snap To targets (guides and grid while they
are shown, layer edges and centres, document bounds and centre, selection edges) within 8 screen
pixels: Move tool drags (the moved layers' bounds), marquee, crop, shape, type-box and pen points,
Free Transform handles and drags inside the box, and guides. Distort corners snap to enabled
guides and their intersections, using the actual corner even when its handle is grabbed off-centre.
Guide targets are excluded when Guides, Canvas Guides or Extras is hidden, for all snapping gestures.
Ctrl/Cmd corner distortion in Free Transform does the same with its enabled snap targets. Holding
Ctrl disables snapping for other gestures; Ctrl used for an allowed corner distortion keeps snapping.
When dragging a new Horizontal Type paragraph box, only the moving corner snaps, using the raw drag
distance to distinguish paragraph boxes from point text; holding Ctrl during the drag suspends
snapping, while Cmd/Ctrl at the initial press invokes the Move stand-in once no text session is open.
With View › Show › Smart Guides on, the Move tool also snaps to other layers and draws
magenta alignment lines. `ui.pointer` drives the same code, so agents get identical results.

## MCP bridge

`photocraft-automation` provides an MCP server built on the official Rust SDK (`rmcp`). It runs in one of two modes:

- **Headless** (`photocraft-cli mcp --headless`, always an isolated session; or plain `mcp` without the suite's `AI-MCP` flag, while agents may not use the app, or while the window's agent folders lie outside the roots): an in-process `photocraft_engine::Session`. Without `--bridge`, `mcp` refuses to start unless both `--automation-read-root` and `--automation-write-root` are given (a usage error, exit 2), and the session keeps to them. There is no window. CPU composition is the default; `--gpu` or `PHOTOCRAFT_GPU=1` enables optional GPU rendering with automatic CPU fallback.
- **Bridge** (`photocraft-cli mcp --bridge 127.0.0.1:7878 --control-token-file <path>`): desktop tools are forwarded to a running `photocraft --control 7878 --control-token-file <path>` over this protocol, so agents see and drive the live app. It needs no roots: the app keeps every request to its own automation folders (its root flags, else the agent folders in its preferences). Explicit `--gpu` / `--no-gpu` flags are rejected with a usage error because the desktop controls rendering; `PHOTOCRAFT_GPU` is ignored in bridge mode. `--bridge 7878` is short for `--bridge 127.0.0.1:7878`. With no `--bridge`, `PHOTOCRAFT_CONTROL_PORT` selects the bridge port (`127.0.0.1:<port>`), and the CLI says so on standard error; with neither (or the variable empty), plain `mcp` uses the open window (below) or runs headless. A value that is not a port is a usage error naming the variable. `--automation-read-root` or `--automation-write-root` with the variable set is a usage error, since the bridge would drop the roots.

- **The open window** (plain `photocraft-cli mcp` with both roots): the bridge, with the address and token read before every tool call from `agent-connection.json` in the app's settings folder, with the suite's `AI-MCP` flag, while the person lets agents use the app and while the window's agent folders lie inside the command's roots (its read folder inside a read root, its write folder inside the write root; checked before every call). Once they don't, the session works headless inside the roots and stays headless. With agents allowed and the app closed, `integrations.whenAppClosed` decides (`launch`, the default: start it and wait up to 45 s; `headless`: headless, with `--automation-read-root` / `--automation-write-root` where given and the app's agent folder for each direction without one; `error`: fail with "PhotoCraft isn't running"), and `--when-closed` overrides it. Otherwise headless, as above (`--headless` forces that). The app publishes that file while agents may connect (the ArtCraft Launcher's switch; without the `AI-MCP` flag a saved Control Port), not with `--control`, and removes it when the connection stops; a file left by a crash fails the connection probe and counts as no app.

`ui.inspect` reports the connection as `agentLink`: `port` while agents can connect, `launchFlags` when `--control` manages it, `error`, `mcpFlag` and `launcher` (the ArtCraft Launcher's switch is on).

The bridge keeps one authenticated TCP connection open, and drops and reconnects before a call once the connection has been idle long enough that the app (which closes idle connections after 30s) may have dropped it. A transport failure while sending a request or waiting for its reply, including a reply timeout, drops the connection and reports that the operation may have completed (a call abandoned before its reply, such as a cancelled MCP wait, also drops it, so the next call never queues behind it); inspect the document before retrying an edit. Edits are never automatically resent (#1007); a connection that could not be established is reported as "the request was not sent" instead. The MCP server opts its pure-read tools (`ui_inspect`, `doc_inspect`, `command_list`, `jobs_list`, `session_list`, `ui_screenshot`) into one automatic retry on a fresh connection, since a read applies nothing; clients driving `BridgeClient` directly opt in per call with `call_read`. The next separate call reconnects and authenticates, and reply lines whose `id` does not match the request are skipped. The client's call timeout is 55s, strictly below the server's 60s reply deadline, so the bridge's error is the one callers see. A waited MCP `command_run` (or `command_batch` step) of an engine command is not bound by it (#8130): the bridge sends `engine.execute` once with `"wait": false` and, when the app starts a background job, polls `jobs.list` until the job ends and returns its result, forwarding progress and cancelling the job (`jobs.cancel`) when the request is cancelled, at once, even while a poll still waits on the app. Limits: a command that does not run as a job, a UI command (not an engine command; the app waits on it) and a lost reply to the start itself still fail at the timeout, the last with "operation may have completed" (look for the job in `jobs_list` before retrying); a failed poll of an uncancelled wait reports the job id and leaves the job running; and an unresponsive app still times out. Clients driving `BridgeClient` directly pass `"wait": false` and poll `jobs.list` themselves. It only accepts the literal loopback addresses `127.0.0.1:<port>` and `[::1]:<port>`, because the app only listens on loopback; `localhost:<port>` means `127.0.0.1:<port>` and is never looked up, since a lookup may return `[::1]` first and reach another process listening there. Every connection authenticates by challenge (see above), so the token is never sent, and a listener that cannot prove it holds the token is reported as such ("the control token was not sent"); an app too old for challenge authentication is refused the same way, so update the app with the CLI. Supply its bearer token with `--control-token-file`, `--control-token`, `PHOTOCRAFT_CONTROL_TOKEN_FILE`, or `PHOTOCRAFT_CONTROL_TOKEN`:

```sh
photocraft-cli mcp --bridge 127.0.0.1:7878 \
  --control-token-file /private/path/photocraft-control.token
```

How each MCP tool maps onto control methods in bridge mode:

| MCP tool | Control method |
|---|---|
| `command_run {id, params, wait?}` | `engine.execute {command: id, params, wait: false}`; when `wait` is true (the default), then `jobs.list` until a started job ends (`jobs.cancel` on cancellation), and with `wait: false` the `{job, pending}` reply is returned as is. A UI command id is sent with `wait` as given |
| `jobs_list` / `jobs_cancel {job?}` | `jobs.list` / `jobs.cancel {job?}` |
| `command_list {id?, compact?, filter?, enabled_only?}` | `engine.commands` (filtered by the MCP server, including exact `id` lookup). A bare array of full rows by default, or `{id, label, enabled}` rows with `compact: true`. See [Command list replies](#command-list-replies). |
| `doc_new {…}` | `engine.execute {command: "file.new", params}` |
| `doc_select {index}` | `engine.execute {command: "document.activate", params: {document: index}}` |
| `doc_close {index?}` | `engine.execute {command: "file.close", params: {document: index, save: "discard"}}`, defaulting to the active document |
| `doc_inspect` | `engine.execute {command: "document.inspect"}` |
| `doc_open {path}` | `app.open {path}` |
| `doc_place`, `doc_replace_smart_object`, `doc_import_data_sets`, `doc_export_layers`, `doc_export_data_sets` | Headless only. Bridge calls return a tool error. |
| `doc_save {path?, tgaBits?, ddsCompression?, ddsMipmaps?, maximizeCompatibility?}` / `doc_export {path, tgaBits?, ddsCompression?, ddsMipmaps?, maximizeCompatibility?}` | `app.save {path?, tgaBits?, ddsCompression?, ddsMipmaps?, maximizeCompatibility?}`; `doc_export` also sends `documentSave: false` (an export: no Content Credentials warning) |
| `render_preview {max_side?}` | `ui.screenshot`, returned directly as PNG image content |
| `session_list`, `ui_inspect` | `ui.inspect` |
| `ui_screenshot {max_side?}` | `ui.screenshot`, returned as PNG image content |
| `ui_pointer {events, modifiers?, button?}` | `ui.pointer` (other arguments are an error) |
| `ui_menu_invoke {id}` | `ui.menu.invoke` |
| `ui_set {fields}` | `ui.set` |
| `control_call {method, params}` | any method, passed through unchanged |

The `photocraft://document` resource reads the active document. Discover `photocraft://document/{index}`
through `resources/templates/list` to read any open document as the same JSON without activating it.
Use the zero-based `index` from `session_list`. Indices follow the current tab order, so refresh the
list after tabs are reordered or closed. Resource reads are live. PhotoCraft does not advertise
resource subscriptions because tab indices can be reused and the desktop bridge does not provide
document-change notifications. Read the resource again for an updated snapshot.

Bridge previews capture the app window. Passing `index` is an error. Headless `render_preview`
supports `index` without changing the active document. MCP lists only `render_preview`, and
direct calls using the older `doc_render_preview` name still work.

Desktop saves use the active document and select the format from the output path.
The MCP `quality` option reaches `app.save` as an exact JPEG or lossy WebP `qualityPercent`.
The `tiffLayers`, `tiffCompression`, `tiffTransparency` and `tiffPyramid` options also reach the app.
`format`, `index`, `pcraftFullComposite`, `dpxBits` and `pdfSpotPlates` require headless mode.

The five headless file tools are omitted from bridge catalogs and from plain MCP discovery until
it resolves to a headless session. Listing tools never starts the app or selects a session. Plain
MCP sends `notifications/tools/list_changed` when session resolution changes which tools are listed.

The `ui_*` tools and `control_call`
need a connection to the desktop app. An explicit headless server omits them from discovery
and returns an unknown-tool protocol error for direct calls. If a live session has fallen back
to headless, its tool error asks the user to save any headless work they want to keep, open
PhotoCraft with agent connections allowed, and restart the MCP session.

### MCP error codes

A failed tool reports `isError: true` with a stable `structuredContent.code` and a readable
`structuredContent.error`. Use the code for decisions and the message for display. The existing
text content remains available, including the message when a large reply has room only for the
code in structured content. JSON-RPC tool request errors retain their protocol error number and
include the application code in `error.data.code`.

| Code | Meaning |
|---|---|
| `unknown_command` | The tool or command name is unrecognized. |
| `command_disabled` | The command cannot run in the current state. The `reason` field explains a known refusal. |
| `no_document` | The operation requires an open document. |
| `invalid_parameters` | The arguments are missing, invalid, or unsupported in the active mode. |
| `path_not_authorized` | The session does not grant the requested file access. For a refused action step, `partialResult` contains the playback report and the number of steps that ran. |
| `file_not_found` | An authorized file or required directory was not found. |
| `cancelled` | A job was cancelled. A cancelled Batch can include completed output in `partialResult`. |
| `budget_exceeded` | An operation or its response exceeds a limit. PSD memory refusals retain their byte counts. |
| `internal_error` | The failure has no more specific category. |

The same code names apply in headless and bridge mode. Desktop control replies use `errorCode`
alongside the existing `error` field, including on terminal entries from `jobs.list`. Older
desktop replies without a known code use `internal_error`. A command batch reports a failed
step's code in that step's result.

**Security note:** TCP control uses a bearer token, not client identity or general per-method
authorization. A client that possesses the token receives the non-filesystem control surface,
including UI input, command execution, and application control. Keep token files private, do not
commit or log tokens, and do not pass a token directly on a shared system where process command
lines are visible. The protocol is unencrypted and must remain on loopback; do not tunnel or proxy
it to an untrusted host.

Filesystem access fails closed unless launch-time read and/or write roots are granted with
`--automation-read-root` and `--automation-write-root` (or, for the desktop app, Preferences ›
Integrations' `readRoot` / `writeRoot`, see [Without `--control`](#without---control-preferences--integrations);
each names one folder and is used only when no flag or variable names a root in that direction).
Repeat the read flag to grant an ordered
list of directories; both `--flag <dir>` and `--flag=<dir>` syntax are supported by desktop,
headless MCP and `serve`, and duplicate read roots are allowed. Headless reads try those roots
in launch order and select the first existing regular file. Only a missing file (`NotFound`)
falls through; directory, permission, path-escape and decoding errors are terminal.
Desktop `app.open` also accepts native directory `.pcraft` documents through the selected read
capability. It searches in the same order: a ZIP file in an earlier root wins over a directory
in a later root. Once a directory is selected, loading errors are terminal. Directory opens
never establish an implicit save target, even when the read and write capabilities match;
use an explicit layered Save As beneath the write root.
Every configured root must be an existing directory. An empty, missing or invalid root fails
startup rather than being dropped. There is exactly one optional write root; repeated
`--automation-write-root` flags are usage errors (exit 2), even when the values match.

The desktop `PHOTOCRAFT_AUTOMATION_READ_ROOT` environment variable supplies a single fallback
directory, not a path list. Any explicit read-root flags replace it, preserving CLI order.
One explicit write-root flag overrides `PHOTOCRAFT_AUTOMATION_WRITE_ROOT`. These environment
variables are not supported by headless `photocraft-cli mcp` or `serve`; supply flags explicitly.
In MCP bridge mode, configure roots on the desktop process. Supplying root flags to
`photocraft-cli mcp --bridge` is a usage error; a bridge client cannot grant filesystem access.
While agents may use the app, the folders chosen in Preferences › AI Integrations (`readRoot` /
`writeRoot`, the default agent folder for an empty one) are the agents' roots; `mcp` uses them for a headless session only when the app's
*When PhotoCraft is closed* choice (or `--when-closed headless`) asks for one. Without the
person's consent, `mcp` works headless with only the roots given to it, as before.

Request paths must be non-empty, forward-slash relative paths beneath the applicable root, or
absolute paths beneath a corresponding granted root. An absolute path is compared with the
configured roots as text and the remainder is checked like a relative path. The file is opened
through the held directory capability, without ambient filesystem canonicalization of the
request. Absolute paths outside all corresponding roots, parent traversal, alternate separators
in relative paths, drive/device/stream prefixes, malformed components, and link escapes are
rejected before file effects. Read and write authority are independent: a write root never
grants reads, and writes do not search read roots. The parent of a new output file must already
exist.

An automation-opened document retains an implicit save target only when its winning read root
and configured write root use the same held directory capability. Differently configured aliases
and nested roots conservatively require explicit Save As, even if they name the same underlying
file. An explicit successful layered save beneath the write root establishes its save target;
a flat export does not. Existing PSD/PSB/`.pcraft` restrictions on pathless saves still apply.
This automation safeguard leaves interactive file-picker access unchanged. Desktop document
identity for Cmd+S and Open Recent is a separate concern.

Engine commands that still use ambient filesystem paths are disabled for automation until they
are migrated to the same capability interface. Extra read roots do not enable ambient asset reads
or headless directory-bundle access. Desktop `app.open` supports directory `.pcraft` only through
its granted read capabilities. Interactive desktop file pickers retain normal user-selected access.

## Headless server

An unused TCP headless server exits after 30 minutes without a client connection, releasing
its listening port so a later session can reuse it (#3682). An active connection prevents
idle shutdown, including during a long command. Clients should reconnect by restarting
`photocraft-cli serve` if they need a server after the idle deadline.

`photocraft-cli serve` keeps one headless engine session (no window; CPU by default, optional GPU acceleration via `--gpu` or `PHOTOCRAFT_GPU=1`) and answers the same
JSON-lines envelope on stdio, or on `127.0.0.1:<port>` with `--port <port>` or, without the flag,
`PHOTOCRAFT_CONTROL_PORT` (loopback only; each
authenticated connection shares the session). TCP takes the same token options as desktop control,
but only challenge authentication (`auth.challenge`, then `auth {proof}`): a single `auth` frame
carrying the token is refused and the connection closed. A challenge client never sends the token; a client that still sends the
one-frame `auth {token}` has put it on the wire before the refusal, so it must move to the challenge flow. Stdio does not require this TCP handshake because access is
inherited from the process pipe. It is the fastest way for a script or agent to make many edits:
no MCP framing, no app start-up per command. Configure its file access with the same
`--automation-read-root` and `--automation-write-root` flags. When the
variable, not the flag, turns on TCP, `serve` says so on standard error; an empty value keeps
stdio, and a value that is not a port is a usage error naming the variable. Implementation:
`crates/automation/src/rpc.rs`.

| Method | Params |
|---|---|
| `engine.execute` | `{command, params?, wait?}`: any engine command (`wait: false` starts a long one as a background job: `{job, pending}`) |
| `jobs.list` / `jobs.cancel` | `{}` / `{job?}`: background jobs; cancel one or all (`{cancelled: n}`, plus `notCancelled: [{job, reason}]` for jobs left running, e.g. a save already writing its file). Every request (and MCP tool call) first applies the jobs that finished, so `doc.save`, `doc.inspect`, `doc.render` and `session.list` include a finished job's result without polling `jobs.list` first |
| `engine.commands` | `{filter?}`: registry with params docs and enablement (`enabled`, `disabledReason`, `needsDocument`); `result` is a bare array of command objects ([Command list replies](#command-list-replies)) |
| `session.list` | open documents and the active index |
| `doc.open` / `doc.new` | `{path, approveHighMemory? (false)}` / `file.new` params (`approveHighMemory` is the same one-shot PSD/PSB consent as the `file.openAs` command; see [development.md](development.md) for the structured refusal fields; `doc.new` opens no file, so it has no `documentFonts`) |
| `doc.open` / `file.openAs` / background open results | `documentFonts` (array): the families of a `Document Fonts` folder beside the opened file, which the open makes usable for the session. It is `[]` without such a folder. Files the open left out (over 512 files, 256 MiB a file, 1 GiB a folder or 2 GiB a session, unreadable, outside the document's folder or not a font) are named in the reply's `warnings`. The result of a background open job has it too, also when the open is held for a question |
| `doc.place` | `{path, scale? (percent), fit? (true), center? ([x, y]), approveHighMemory? (false), index?}`: places a file as a Smart Object layer above the active one and returns `{layer, scale, bounds, boundsLTRB}`. `path` resolves beneath the read root, so this is the capability-scoped `file.placeEmbedded` — that command itself still refuses an ambient path. `approveHighMemory` is refused unless it is a boolean |
| `doc.replaceSmartObject` | `{path, layer? (id or name; default the active layer), fit? ("contents"\|"cover"\|"contain"\|"none"; default "contents"), index?}` → the command's `{layer, instances, warnings}`: replaces a Smart Object's contents (one history step, filters kept), placed against the frame the old contents filled as `fit` says (`none` keeps the transform as it is); any other `fit` is refused. `path` resolves beneath the read root, so this is the capability-scoped `layer.smartObjects.replaceContents`, which itself still refuses an ambient path (#8061) |
| `doc.exportLayers` | `{dir, format? (png), prefix?, visibleOnly? (true), quality?, index?}` → `{files, skipped}` (plus `count` for workspace exports): one file per exported layer, named like `file.export.layersToFiles` names them: `<prefix>_<index>_<name>` at the top level and `<prefix>_<group index>s_<index>_<name>` inside a group (one `<index>s_` per group level), art layers and groups counted separately at each level. `count` is present only for workspace exports and counts written files only. `skipped` is always an array (empty when nothing is omitted), in top-to-bottom order, of `{layer, name, reason}`: the session layer id, original unsanitized name, and `"hidden by visibleOnly"` or, for formats other than PNG and JPEG, `"adjustment layer has no pixels of its own"`. Visibility takes precedence for hidden adjustments; `visibleOnly:false` exports hidden layers. For PNG and JPEG a top-level adjustment layer whose mask hides nothing is exported like an empty layer; one with a mask that hides something, a vector mask, or inside a group is still skipped. Groups are walked: a group gets no file, each layer in it does (inside its groups in the file), and with `visibleOnly` the layers of a hidden group are skipped as `"hidden by visibleOnly"`. `dir` resolves beneath the write root, so the ambient command stays refused. The bytes come from the command's own core, so both paths write the same files; the write capability refuses to overwrite an existing file. Encode/write failures are errors, not skips |
| `doc.exportDataSets` | `{dir, format? (default psd; another bare name such as png, jpg or psb), extension? (".psd" or ".PSD", PSD only), dataSets? (all), naming? ("{name}\|{index}\|{document}"), index?}` → `{files, count, warnings}`: one file per data set (a layered PSD by default), the capability-scoped `file.export.dataSetsAsFiles`, saved as Save As saves that format (the document's own encoding and the File Handling preferences for PSD/PSB and .pcraft apply; `warnings` lists the encoder's notes, such as flattened layers, per data set). Each requested name must match before any file is written. An exact match takes priority over the first 255 characters of a longer name. The batch preserves document order and rejects filename collisions before writing |
| `doc.importDataSets` | `{path, delimiter? (a tab in the header selects tab, else `,`), useFirstColumnForNames? (false), replace? (true; false appends), index?}` → `{imported}`: the capability-scoped `file.import.variableDataSets`; the CSV is read beneath the read root |
| `doc.save` | `{path?, format?, quality?, index?, tiffLayers?, tiffCompression?, tiffTransparency?, tiffPyramid?, tgaBits?, dpxBits?, ddsCompression?, ddsMipmaps?, pdfSpotPlates?, pdfStandard?, pdfOutputProfile?, pdfBleedMm?, pdfConvert?, pcraftFullComposite?, maximizeCompatibility?}` (`.pcraft` native, else export by extension; set `tiffLayers: true` to preserve TIFF layers rather than exporting a flattened TIFF; `tiffCompression` (`none`, `lzw`, `zip`), `tiffTransparency` (bool: Save Transparency; unset, kept unless the document has alpha or spot channels) and `tiffPyramid` (bool) are TIFF Options; `dpxBits` selects 8, 10, 12 or 16 bits per sample for DPX (unset: 8 for an 8-bit document, otherwise 16); `tgaBits` 24 or 32 sets a TGA's bits per pixel, `ddsCompression`/`ddsMipmaps` a DDS texture's compression and mip chain, and `maximizeCompatibility: false` writes a layered PSD/PSB with Photoshop's placeholder instead of the merged image, except for Bitmap, Indexed Color and Duotone documents, as `app.save` does; `pdfSpotPlates: false` leaves a PDF's spot plates out, which a plain PDF has by default (a PDF/X never has them: `true` with a PDF/X `pdfStandard` is an error, and unset, `warnings` names the spot channels left out), and refuses a Multichannel document, which has no image to write without them; the other `pdf…` params save PDF/X as `app.save` does and are read only when a PDF is written, so `doc.save` does not refuse an invalid combination of them for another format, as `app.save` does for any `path` (`pdfOutputProfile` may also name an ICC file the session may read); `pcraftFullComposite: true` also writes the flattened document at its canvas size into a `.pcraft` file as `composite/full.png`; the save may leave it out in the cases listed in [the format guide](../book/src/formats/pcraft.md), and the manifest's `full_composite` member names it when written). Without `path` only a PSD, PSB or `.pcraft` document is written back to its own file, in its own format; anything else is an error and the file is left unchanged. A successful layered save (PSD, PSB or `.pcraft`) records the current revision as saved and makes the file the document's path, so `session.list` reports `dirty: false`; a flat export is a copy and leaves the document dirty, and so is a save to a PSD or PSB that can't hold the whole document, such as one with video layers, which are written as their current frame: `warnings` says so, and without `path` the save is an error |
| `doc.inspect` | `{index?}`: same JSON as `document.inspect` |
| `doc.render` | `{index?, maxSide? (1024; 0 = full), path?}`: PNG to `path`, else `{mime, base64}` |
| `doc.select` / `doc.close` | `{index}` / `{index?}` |
| `batch` | `{steps: [{command, params?, wait?} \| {method, params?}], stopOnError? (true)}` → `{completed, failed, results}` (a step with `wait: false` starts a long command as a background job, like `engine.execute`) |
| `methods` | the list above |

`doc.place`, `file.placeEmbedded`, `file.placeLinked`, and `type.create` return `boundsLTRB` as
`[left, top, right, bottom]` in document pixels. For `type.create`, a text layer with a cached
surface and no rendered pixels returns `[0, 0, 0, 0]`. If the text layer has no surface,
the value is `null`. Their legacy `bounds` field holds the same value. The layer entries in `doc.inspect` and
`document.inspect` keep `bounds` as `[x, y, width, height]` or `null`.
Layer `bounds` are the layer's own pixels. A pixel layer counts those with any opacity: a fully transparent pixel is
not part of them, also when it still holds a colour (after the Eraser, or from a PNG), and a layer with no other pixels
has `null`. Layer effects (a drop shadow, a stroke), the layer's masks and a clipping base are not applied, so `bounds`
are not always the visible extent. `layer.list` gives a group the union of its
children's bounds; `layer.setPosition` places a layer by these bounds.

An `index` targets that one call: `doc.place`, `doc.exportLayers`, `doc.exportDataSets`,
`doc.importDataSets`, `doc.save`, `doc.inspect` and `doc.render` act on the document at `index`
without making it the active one, so the next call without `index` still runs on the document
that was active before (`doc.select` is the method that changes it).

`doc.render` treats omitted `params` and `"params": null` as `{}`. Pass a string `path`
for a file reply. An omitted or null `path` requests an inline PNG. Other parameter
container or path types return an error before rendering.

```sh
printf '%s\n' \
  '{"id":1,"method":"doc.open","params":{"path":"in.jpg"}}' \
  '{"id":2,"method":"batch","params":{"steps":[{"command":"image.adjustments.invert"},{"command":"filter.blur.gaussianBlur","params":{"radius":3}}]}}' \
  '{"id":3,"method":"doc.save","params":{"path":"out.png"}}' | \
  photocraft-cli serve --automation-read-root /work/project --automation-write-root /work/project
```

The MCP server has the same batching as the `command_batch` tool (`{steps:[{id, params, wait?}], stop_on_error}`),
in headless and bridge mode. A step with `wait: false` returns `{job, pending}` at once, as `command_run`
does; later steps that edit the same document fail with a message naming the job until it ends.

## Transport limits

The desktop and headless TCP listeners currently enforce:

- a 1 MiB maximum encoded request line;
- an 8 MiB maximum encoded JSON reply, including the newline;
- at most 16 simultaneously serviced connections per listener;
- a 30-second socket read/write timeout;
- at most 256 steps in a headless `batch` or MCP `command_batch` request.

An oversized line, excess connection, unauthenticated request, or unauthorized filesystem path is
rejected before command dispatch or file effects. The headless JSON-lines stdio server also
enforces the request and reply byte ceilings; MCP over stdio (`photocraft-cli mcp`) does not
cap request bytes, because the MCP SDK reads its own request lines (only MCP tool results are
checked). A TCP connection is closed after an oversized
line; on stdio an oversized or non-UTF-8 line gets one error reply (`id: null`), the rest of that
line is skipped without being dispatched, and the session and its open documents keep serving. MCP tool results are checked as encoded JSON,
including the text/image content envelope, and the MCP bridge bounds incoming desktop replies.
A `batch` or `command_batch` stops at the first step whose result no longer fits the reply budget
(that step may have run; later ones do not). MCP charges each result at its size escaped inside
the text content, so the reply still lists `completed`, `failed` and every result so far, ending
with the budget error.

Headless automation previews (`doc.render` / MCP `render_preview`) allow a maximum requested
edge of 2048 pixels and a source document of at most 67,108,864 pixels. `maxSide: 0` (MCP
`max_side: 0`) still means full size, but fails if the document's longest edge exceeds 2048.
PNG results are capped at 5 MiB before base64 encoding or writing a rendered file. Preview
dimension/source checks run before compositing; the encoded-PNG check runs after encoding.
Explicit trusted-local CLI rendering keeps its existing behavior.

Batch replies have an aggregate byte budget with space reserved for the outer reply and ID.
Exhausting it stops later steps even when `stopOnError` is false. A result can exceed the reply
budget after an edit has run: the error says the operation may have completed. Earlier steps
are not rolled back; inspect state before retrying. The MCP bridge drops an oversized incoming
reply without automatically retrying the operation. Bridged screenshots are decoded with
8192-pixel edge, 16,777,216-pixel, and 64 MiB allocation ceilings, even without downscaling.

These ceilings do not implement explicit JSON-depth policy, total session/document-memory
accounting, compositor scratch-space accounting, command cancellation/duration limits, or
general per-method capabilities. Desktop screenshot capture/encoding and document import/export
still need their own operation budgets; the desktop reply ceiling applies after the UI creates
its response. A bounded output does not imply bounded command cost.

### Rendering modes

`performance.renderingMode` accepts `auto`, `gpu`, or `cpu`. Automatic is the default for new
settings; older `useGpu: false` or `gpuBackend: cpu` preferences continue to select CPU mode
until an explicit mode is saved. Changes apply at the next launch. Automatic and GPU both
fall back on graphics errors rather than risk documents. CPU compatibility composites images
on the CPU and prefers software window adapters, when available. macOS still uses Metal for
the window. A failed window renderer initialization retries once in CPU compatibility mode;
a driver process crash is detected by the startup marker on the next launch.

### Camera Raw dialog

Camera Raw is a hosted full-window workspace over the main window: it is listed in `ui.inspect`'s `dialogs`, the main window takes no input while it is open, and closing it is Cancel. Drive it with `{ui: …}` requests (below) or with `ui.dialog.set {dialog, field, value}` on its field keys.

**Screenshots:** `ui.screenshot` captures the main window, which shows the workspace. Read the
dialog's state through `ui.inspect` (`cameraRaw`: params, histogram,
zoom, control rectangles) and drive it with the `ui` params below. To render offscreen
(`cargo run -p photocraft-ui-egui --example snapshot -- --script '[["ui.menu.invoke", {"id": "filter.cameraRaw"}]]'`
or an `egui_kittest` harness): those embed
viewports, so the dialog is drawn over the main window and appears in the image.

`ui.menu.invoke {"id":"filter.cameraRaw","params":{}}` opens Camera Raw on the active
RGB/Grayscale layer, or in gray on the targeted layer mask, alpha channel or Quick Mask, which OK then
edits. `params: {"smartFilter": {"layer": id, "index": i}}` opens it on an existing
Camera Raw smart filter instead (as double-clicking the filter in the Layers panel does): the
stored settings over the pixels below that filter, previewed through the filter mask; commit
then runs `layer.smartFilter.setParams` with every setting. `params.ui` accepts `set` (filter settings), `before`, `scope`, `view`, `auto` (true: the Light
sliders from the image's histogram, the panel's Auto button), `commit` and
`cancel`, and while a raw file opens also `demosaic` (below). All parts of one request are validated before any is applied; a rejected request
leaves the settings, view state, preferences and document unchanged (and closes a dialog it
opened). Unknown `ui` or settings properties, non-boolean `before` / `auto` / `commit` / `cancel`, and
`commit` together with `cancel` are errors. Point curves (`pointCurve`, `pointCurveRed`,
`pointCurveGreen`, `pointCurveBlue`) are empty or 2–16 finite points in 0–255 with inputs at
least one level apart. Commit dispatches one `filter.cameraRaw` engine command; a failed commit
keeps the dialog open for correction. Nothing else writes document history.

With **Always use sidecar XMP files** in Preferences › RAW Defaults › Sidecars, a raw file opened
from a path reads its sidecar (`IMG_0001.xmp` beside `IMG_0001.CR2`) and Open or Done writes changed
settings back. **Ignore sidecar XMP files** skips those reads and writes. Older settings with
`rawDefaults.writeXmpSidecars` off select Ignore. PhotoCraft cannot write embedded DNG XMP, and
does not write a sidecar beside a DNG, over another application's sidecar, or for a control or
MCP request.
Open also applies the other Camera Raw Defaults (Sharpen For as part of the Camera Raw step, then
colour space, bit depth and Open as Smart Object, so the step works on the pixels the dialog
previewed; Apply auto tone fills the dialog), reported as `defaults` in the commit's reply; the
resolution is set when the file opens. With "Open in Camera Raw" off the sidecar and the defaults
apply without the dialog. A sidecar's crop (`crs:HasCrop="True"` with `CropTop` / `CropLeft` /
`CropBottom` / `CropRight`, fractions of the raw as stored, before its Orientation) crops the
document as Open re-develops it, before the Camera Raw step; the dialog previews the whole frame.
A straightened crop (`CropAngle` not 0) is named as not supported and not applied.

**Opening a raw file.** An interactive open (File › Open, Open Recent, drag and drop, the
command line) of a camera raw developed from its sensor data shows this dialog first, titled
"Camera Raw (name)", with **Open** and **Cancel**, as Photoshop opens raws in Adobe Camera Raw.
`ui.inspect.cameraRaw.openingRaw` is then `{name, path, demosaic}`, `demosaic` being the method
the raw is to be opened with (`ahd`, `mhc` or `bilinear`): at first the one the open developed it
with, then whatever `ui.demosaic` or the Demosaic menu at the top of Detail chose. `ui.demosaic`
is accepted only while a raw file opens (an error otherwise) and an unknown method is refused.
Commit (Open) re-develops the raw when the demosaic method differs from the one the open used or
Temperature, Tint, Exposure, Shadows, Highlights, Clarity, Texture or Dehaze changed (as-shot
white-balance gains, develop exposure, and the other five in linear light before the camera's
tone curve, as Camera Raw does for raw files; without an as-shot white balance, or without the file's bytes, they stay RGB
adjustments), applies the remaining settings as one `filter.cameraRaw` step and leaves the
document unmodified; its result is `{document, redeveloped, filter?}`. The preview keeps the
method the file was opened with. Cancel closes the document. `app.open` and other automation
opens never show the dialog. The preference `rawDefaults.openInCameraRaw` (default `true`) turns
it off; `rawDefaults.demosaic` (`ahd` by default, `mhc`, `bilinear`; Preferences › Camera Raw)
is the method the app's raw opens develop with (interactive opens, `app.open` and Place).

Imported PSD Camera Raw filters whose processing settings are all mapped or neutral use this
same editor. `params.__cameraRawPsd` is reserved import/export metadata: preserve it when editing
stored parameters. Other processing fields or versions remain opaque Photoshop filters. See
[PSD Smart Filters](camera-raw-histogram.md#psd-smart-filters) for the supported settings and export
limits.

The response and `ui.inspect.cameraRaw` contain:

- `histogram`: `source` (`before` | `after`), `size`, `approximate`, 256-bin `red` / `green` /
  `blue`, `samples`, `transparent`, `invalid`, per-channel `underflow` / `overflow`, and exact
  endpoint counters `shadows` (≤0) / `highlights` (≥1). Counts describe the bounded preview
  proxy in its RGB sample domain, not full-resolution or ICC display-gamut statistics.
- `previewRevision` (advances only when the proxy is re-developed), `renderMs`, `histogramMs`
  (CPU only; zero on WebAssembly).
- `curveState` (`selected`, `drag`) and `curveRect: [left, top, right, bottom] | null` (null while
  the Curve section is closed). Changing `set.pointCurve` cancels a stale gesture.
- `scope` (the view state below), `hasScopeSelection`, `vectorscope` (`bins`, `samples`,
  `before`, `selectedRegion`) or null, `scopeMs`, `scopeRevision`, `overlayRevision`.
- `pointerReadout` and `samplerReadouts`: `position`, `space` (`rgb` 0–255 in the preview sample
  space, or `lab` through the document ICC profile → D50), `values`, `alpha`; null on invisible
  pixels.
- `hoverSample`: `position`, `rgb` (histogram domain) and `hueSaturation` (turns, 0–1; only
  while the vectorscope is shown), or null.
- `hoveredZone`, `previewRect`, `scopeRect`, `vectorscopeRect`.
- `view` (`zoom: null` for fit, or a numeric factor where 1 = 100%, `center: [u,v]`,
  `hand`), `zoom` (effective factor, null before layout), `sourceSize`, `viewportRect`.
  At 100%, one source pixel maps to one physical display pixel, including on HiDPI displays.
- `previewApproximate`, `detailPending`, `detailError`: whether the visible image still uses
  the proxy, whether full-resolution refinement is running, and any refinement error.

`params.ui.view` changes navigation only: `zoom: "fit" | 0.0001..=16`, `center: [u,v]`
(finite coordinates in 0..=1, clamped to keep the image within view), `hand: bool`. Fit recentres
and follows window resizing; navigation resets when opening a different Camera Raw dialog.
Invalid mixed requests are atomic, just like scope and filter settings. View requests do not
re-develop the proxy or change filter parameters/history.

With the Zoom tool (Z), click toggles Fit / 100%; click-drag right/left scrubs in/out.
Ctrl-drag (Command on macOS) fits a rectangular region. H selects Hand; Space temporarily pans,
including while placing colour samplers. Alt/Option + wheel zooms at the pointer; an unmodified
wheel pans. Pinch zooms. Ctrl/Command +/- zoom, 0 fits, and Alt/Option + Ctrl/Command + 0 shows
100%; Ctrl/Command+Shift-click also selects 100%. Right-click opens Fit / 100% / preset
percentages. Tool double-clicks fit the image.
Text fields retain their keys and wheel gestures over the settings panel still scroll it.

The proxy remains the fast path while changing settings. Where more source pixels are needed,
Camera Raw lazily refines with the **same engine Camera Raw pipeline** at pixelScale=1 and the
same selection/filter-mask coverage. Native refinement runs off the UI thread (one revision at
a time); stale results are discarded. Only a bounded visible crop is uploaded to the GPU, and
pan/zoom reuse developed pixels. Before and neutral settings read the original pixels directly.
Absurd proxy domains (over 512 MP, including distant sparse off-canvas pixels) are rejected
before reading pixels. Full-resolution refinement is capped at 64 MP to bound the existing full-image engine pipeline;
above that it explicitly reports unavailability and keeps the proxy. Oversized viewport crops
also retain the proxy. Without a browser worker, wasm explicitly retains the filtered proxy
rather than block its UI; Before and neutral settings still crop the original source pixels.
The histogram and vectorscope continue to analyse the bounded proxy; readouts and clipping
warnings use the full-resolution pixels once refinement is visible.

`params.ui.scope` changes presentation only: `shadows` / `highlights` (clipping warnings, U / O),
`lab`, `samplerTool` (S), `vectorscope`, `selectedRegion` (requires a document selection),
`redRight`, `hideSkinLine`, `floating`, `floatingRect: [left, top, right, bottom]` (200×150 to
4096×4096 points), `sample: [u,v] | null`, and the probe list: `samplers: [[u,v], …]` replaces it,
or `clearSamplers: true`, `removeSampler: index` and `addSampler: [u,v]` edit it, applied in that
order (the two forms can't be combined). Coordinates are normalized to the displayed proxy; at
most nine probes. `tone: {zone: "blacks|shadows|exposure|highlights|whites", delta}` adjusts the
same parameter as a histogram drag (`reset: true` sets it to 0); Exposure clamps to ±5 stops, the
others to ±100.

Hover, probe movement, theme changes and panel resizing never re-develop the image; Before/After
and region changes rebuild only the dependent analysis. Display options and the floating panel
geometry persist in preferences `dialogs["filter.cameraRaw.scope"]`; probes and vectorscope
visibility reset when the dialog opens. HDR scopes are not implemented. See
[camera-raw-histogram.md](camera-raw-histogram.md).

### Editing and composing actions

Newly recorded Select Layer steps store the layer name instead of a document-specific ID,
and the Actions panel shows `Select Layer (Background)`. Duplicate names include a zero-based
`occurrence` in document walk order (including layers inside groups); keep that order consistent
between source and target documents. A missing name or occurrence stops playback; a name without
an occurrence is rejected when ambiguous. Names are captured at selection time, so a later
rename in the action does not change the earlier target. Numeric `layer` IDs remain supported
for direct commands and older recordings, which the panel labels `Select Layer (ID 26)`.
String-valued `layer` targets from imported Photoshop actions keep main's topmost-name matching
and show the same named label; `remove` selection mode is supported for either target form.
Re-record old Select Layer steps: their original names cannot be recovered from an ID alone.

Creating an action scrolls its row into view; newly recorded steps are revealed immediately.
Drag a step above or below another step in the same action to reorder it. Drag an action header
to reorder the action list. The insertion line marks the drop position; dragging near the rows'
top or bottom scrolls the list. Reordering is saved with the actions and does not undo image edits.

While recording, press a function key assigned to another action (or play it from the panel).
The recorder adds **Play Action: <name>** as one step, and the called action still executes.
Playback resolves the name each time, so editing or moving the called action does not freeze or
retarget the caller. Reassigning F6 later does not change an already recorded named call.
Missing actions, recursive calls and nesting beyond 16 levels fail visibly; a child failure stops
the parent before its next step. Every nested command retains the normal automation permission check.
Existing recordings containing expanded commands remain unchanged; remove those steps and record
the named call again if desired.

Actions sit in **set folders** (`set` on `actions.list` / `actions.get`, filled by Load Actions,
written by Save Actions, changed with `actions.assignSet`): the panel shows loose actions first,
then each set as a collapsible folder (`ui.actions.collapsedSets`); dropping an action among
another set's rows moves it into that set. Each step has Photoshop's two toggles: the check
(`actions.toggle`, skipped when off) and the **dialog** toggle (`actions.dialog`). Playing a
step with its dialog on opens that command's dialog seeded with the recorded values and pauses:
the play result carries `paused: {step, id, dialog}`, OK runs the dialog's values and continues
from the next step, Cancel stops the action. Agents (`automation_input`) play headlessly with the
recorded values. The panel menu's **Insert Stop…** adds an `actions.stopMessage` step after the
selected step (`actions.insert` takes any command id and params). `actions.conditional {if, then,
else}` is Photoshop's Insert Conditional as a step: it tests the document or active layer
(`always`, `landscape`, `modeIsRGB`, `hasLayers`, `isBackground`, `hasPixelMask`… see its params)
and plays the matching action by name, failing the caller when that action fails.

Layer-panel **Quick Export as PNG** exports each selected layer or group with exportable pixels
as a separate PNG. Each PNG uses its source name with unsafe filename characters replaced.
For several outputs, desktop asks for one folder and the web downloads each file. Duplicate
names get numbered alternatives, as do occupied filenames on desktop. A single output uses
a Save dialog that lets you confirm replacing an existing file.
Multiple selected sources are captured before opening the picker.

## Shared panel docking

Panel arrangements support tab grouping and reordering, horizontal and vertical splits,
and movable, resizable floating groups. Drag a panel tab or a group's drag bar, or use its
context menu. On the desktop a floating group opens in its own OS window; on Wayland, in the
web build and for the Studio Properties card it stays inside the application window.

The shared layout begins with the existing workspace on the first docking operation.
Workspace saves keep its groups, active tabs, split sizes, floating geometry, and the
positions of hidden panels. Resetting a built-in workspace restores its default dock.

The docking commands are craft-ui's shared vocabulary (`DockCommand`). Panels may be named
by ID or label, and `onto` is accepted for `anchor`.

- `window.panel.move {panel, anchor, zone?, before?, group?, placement?}` moves a panel into the
  target group. `zone` is `tab` (default), `center`, `left`, `right`, `top`, `bottom`, `above`
  or `below`; `before` reorders tabs by panel ID; `group: true` moves the panel's whole group.
  `placement: {"Edge":"Start"}` or `"End"` puts a panel in a dock column at that side of the documents. While a split
  stands between that edge and the dock beside it, the same placement makes another split there, not a column. A split
  stands there when an earlier version saved one, and after `zone: "left"` or `"right"` with the documents as `anchor`.
- `window.panel.float {panel, x?, y?, width?, height?, group?, column?}` detaches a panel (at
  400, 140 and 300x400 by default) or its group.
- `window.panel.dock {panel, anchor?, zone?, before?, group?, side?}` returns a floating panel to
  the dock place it floated from when possible, or to the supplied destination.
- `window.panel.activate {panel}` reveals and selects a panel, restoring its saved
  position when possible. `window.panel.close {panel}` hides it; `window.panel.closeGroup` and
  `window.panel.closeOthers` close its group or the group's other panels.
- `window.panel.minimize {panel, minimized?}` minimizes the panel's group to its tab strip, or restores it.
- `window.panel.iconic {panel, iconic?}` collapses the column holding the panel, docked or floating, to icons,
  or expands it; without `iconic` it toggles. The Toolbar never collapses. A hidden panel is an error, and so is a
  panel in a split of the docked tree (not in a dock column or a floating window). `window.panel.<id>` on a panel in a
  collapsed column opens or closes its flyout and leaves the layout as it is. Brush Settings, Paragraph Styles and
  Character Styles are the exception: without `show`, the command hides the one that is in front, as choosing its
  Window menu entry does. `{show:false}` closes only its flyout.
- `window.panel.window {panel, native?}` floats a docked panel's group and gives its floating
  window its own OS window. On the desktop every floating window has one, except the Studio
  themes' Properties card, which stays over the canvas, and on Wayland, where floating windows
  stay in the main window. The web refuses the command: floating panels stay in the page.
- `window.optionsBar.float {x?, y?}` floats the options bar over the document area with its top-left corner at `x`,
  `y` (document-area coordinates; pass both or neither, without them it floats where it last floated), or moves a
  floating bar. `window.optionsBar.dock` docks it under the menu bar again. Both reply `{floating, at}`. The place
  belongs to the current workspace and is kept across restarts; Window › Workspace › Reset docks the bar. Lock
  Workspace refuses floating a docked bar, but a floating bar still moves and docks. `ui.inspect` reports
  `optionsBar: {enabled, floating, at, gripEnabled}`, `at` being null until the bar was first placed.
- `ui.dock {operation, …}` takes the shared `ui.dock` operations (`open`, `close`, `activate`,
  `float`, `moveFloating`, `move`, `setStackOpen`, `resizeStack`, `resizeSplit`) or `{action}`.
- The Window › Workspace commands:
  - `window.workspace.select {name}` makes a built-in or saved workspace current, by its name or id.
    `window.workspace.<id>` does the same for that id.
  - `window.workspace.newWorkspace {name, keyboardShortcuts?, menus?, toolbar?}` saves the layout under `name`.
    The three capture flags are `true` or `false` (default `false`) and count only together with `name`. Any
    other value, or any other field, is an error and nothing is saved.
  - `window.workspace.deleteWorkspace {name}` deletes a saved or built-in workspace other than the current one,
    without a question. The changed layout of a built-in one is discarded.
  - In the Delete Workspace… dialog (the same id without `name`), `ui.dialog.confirm` replies `{dialog}`, a Yes/No
    question to answer with `ui.dialog.confirm {dialog, choice: "yes"|"no"}`; `no` (or `ui.dialog.cancel`) replies
    with the `{dialog}` of the reopened Delete Workspace… dialog, or of the message shown when nothing is left to
    delete by then. That first confirm is refused while another
    question is open; `yes` is judged as `window.workspace.deleteWorkspace`, and refused once the workspace is the
    current one or deleted.
  - `window.workspace.resetWorkspace` returns the current workspace to its saved layout.
  - `window.workspace.lockWorkspace` toggles Lock Workspace, takes no parameters and replies `{locked}`.
  - `workspace.restoreDefaults` (no parameters) lists every deleted built-in workspace again and replies
    `{restored: [id, …]}`, each with its original layout; saved workspaces, the current one and changed layouts of
    the other built-in ones stay as they are. When another running instance deletes the current workspace, it stays
    listed and in use until it is left, and loses its changed layout then; restored before that, it keeps it.
    `prefs.get` shows the deleted ones as `deletedWorkspaces`; `prefs.set` and `prefs.reset` refuse to change
    them, and a full reset keeps them.

  Without `name`, `newWorkspace` and `deleteWorkspace` open their dialogs (`deleteWorkspace` a message when there
  is no workspace to delete); a `name` that is not a string (`null` included) is an error. `newWorkspace`,
  `deleteWorkspace`, `resetWorkspace` and `lockWorkspace` also run as `workspace.new`, `workspace.delete`,
  `workspace.reset` and `workspace.lock`, with the same replies and errors. While a modal
  dialog is open or a Perspective Crop has all four corners they do not run, and the reply is a
  `command_disabled` error.

Panel IDs are stable across themes. Invalid IDs, non-finite or invalid geometry, and
invalid destinations return an error without changing the arrangement.

Lock Workspace prevents moving, detaching, and closing panels (`window.panel.close`); activating a panel and
hiding or showing it with its toggle (`window.panel.<panel>`, `window.toggle.<panel>`) remain available.

`window.panel.layout {action}` also accepts the shared, externally tagged action schema.
For example, `{"action":{"MoveFloating":{"panel":"properties","rect":[44,66,360,450]}}}`
updates a floating group's position and size; `{"action":{"ResizeSplit":{"path":[],"size":{"Ratio":0.35}}}}`
resizes the root divider (`false`/`true` path entries select first/second children).
`Move` with `placement: {"Tab":{"before":"swatches"}}` reorders tabs, and
`SetStackOpen {panel,open}` / `ResizeStack {panel,height}` control accordion entries.
The UI dispatches these same commands. Unknown panel IDs, invalid geometry, and stale
split paths return an error without changing the workspace.

The `docking` object in `ui.state` and in saved workspaces is craft-ui's `Workspace`:
`version` (2), `layout`, `hidden` (each closed panel with its return place), `saved` and
`locked`. That one workspace holds every panel's place, return place and collapsed state;
`ui.inspect` derives `panels` and `dockTabs` from it for older readers. Any other saved
`docking` value, such as a bare layout with `dockingHidden`, loads as the default layout.

The existing `ui.set` panel visibility, `dockTabs` selection and `dockWidth` controls
remain available after customization; one request's `panels`, `dockTabs`, `dock` and
`dockWidth` run as one list of workspace actions. Width requests use the window-dependent range
250..max(520, window width − 400), with achieved widths subject to column minimums
and iconic caps; constrained dock-edge rendering still reserves canvas space. Named
`dock.hidden_tabs` and intact native-group collapse settings are also preserved. A
legacy `dock` replacement that changes flat group order or heights is rejected after
customization: use `window.panel.layout` to change a custom split tree. A replacement
that changes legacy collapse settings is also rejected when a custom root group mixes
panels from different native groups; use `window.panel.group` to collapse or expand
that group. Validation is atomic across mixed `ui.set` requests.

`window.panel.group {panel, operation}` applies `close`, `collapse`, `expand`, `up`,
or `down` to the panel's entire current group. With `operation:"move"`, provide
`anchor` and optional `zone`/`before` (as for panel.move), or a serialized `placement`,
to transfer all members atomically while preserving their order and selecting the
requested `panel`.
A floating window is one column, so a floating group's drag bar or its column bar transfers
the whole column when dropped on a dock target. The panel menu remains available in custom
workspaces. The Toolbar (`toolbar`, labelled Tools) is a panel of its own column, as many tool
columns wide as `window.panel.layout {SetColumnSteps}` or `ui.set {toolbarColumns}` say; it takes
no tabs, no other group and no collapse, and moves like any panel. `window.panel.<id> {show:true}` always reveals, selects
and expands the panel, including when another tab is selected. Workspace snapshots
retain custom collapse settings and Timeline visibility.

### Frame Tool controls

`ui.set {"tool":"frame","frameShape":"rectangle|ellipse|triangle|polygon|custom","frameSides":5,"frameTarget":"frame|content|both"}` selects creation options or the target inside the active frame. `ui.inspect` includes `frameTool`. `layer.frame.info {"layer":id}` queries geometry, stroke, and content without adding history. Frame edits use `layer.frame.set`, `layer.frame.fit`, `layer.frame.convert` and `layer.frame.setContent`; placement accepts `frame: id` to target an explicit frame or `frame: false` to place outside frames. See [Frame Tool behavior and persistence limits](frame-tool.md).

### Select the layer under the pointer

Assign **Select Layer Under Cursor** in Keyboard Shortcuts to choose the topmost visible, pickable layer beneath the canvas pointer. Empty pixels and points outside the document leave the selection unchanged; dialogs, strokes and brush-resize gestures block it. The command follows zoom, pan, view rotation and horizontal flipping. Agents can invoke `ui.menu.invoke {"id":"layer.selectUnderCursor"}` after moving the screen pointer with `ui.move {"x": ..., "y": ...}`. The command has no default shortcut.
