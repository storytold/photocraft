# What gets PRs sent back (December 2026)

Source: the 2,302 review comments that CodeRabbit and AutoCraft left on 1,135 pull requests of 12-25 December 2026 (those about
the craft-libs pin left out). About 1,425 of them led to a fix. What the numbers say:

- **40 % of the findings came in round 2 or later** (915 of 2,302). A fix is new code: it brings its own bugs, or covers
  one path and leaves the sibling. So the loop in SKILL.md matters as much as the first review.
- **Size decides.** PRs with a finding: 8 % under 50 added lines, 33 % at 50-149, 61 % at 150-399, 86 % at 400-999,
  84 % above. Keep a PR to one issue and split what stands alone.
- Refusals and gates, gestures, cancel and error paths, and caches come up most.

The author walks this list over the diff before the first push. The reviewer walks it for every changed function.
Each line is a question; the answer is file:line, not "looks fine".

## 1. One rule, two places
The UI decides with its own copy of a rule the engine has, and the copies differ.
- A new `if` in the shell about layer kind, lock, visibility, mode, depth or selection: does the engine already have
  that function? Call it. (Properties said "not a whole-layer move" where the engine's `moves_whole` said yes, 27415.)
- Greyed or live, menu row, shortcut, panel button, right-click menu, `ui.*` call and the command's own refusal: same
  answer for the same target? Include mask, vector mask, channel, Quick Mask, several layers, a group's inherited
  lock. A row greyed while the command still runs is a regression as much as the reverse (28139).
- The order of refusals: with two reasons at once (hidden and locked), which text shows on each path?
- **A new way into old code** (a command, menu row or automation call that reaches a function which had one caller): the guards stood in the
  old caller. List them and find each on the new path.

## 2. A refusal must leave everything as it was
- Read what runs **before** the refusal: dropping a floating selection, ending a text edit, closing a dialog,
  `set_active`, clearing redo, a message, an egui temp value (29954: a refused New Document dropped the floating selection).
- Validate all params first, then the first side effect.
- The opposite: something ends or closes only after the operation it belongs to really succeeded (29798: a refused
  Close ended the comparison).
- A failed or cancelled step restores what the gesture found at its start, not a default.
- Success means it happened. Out-of-range or unknown automation input is refused, never clamped, dropped or ignored
  under an `ok`; a command that did nothing says so.

## 3. Cache keys and late results
For each cache, memo, texture, `shown` value or pending job, write down **everything the result depends on** and find
each in the key: document instance (not index or name), revision, layer, target (pixels/mask/channel), zoom, rotation,
pixel aspect, view, pixels per point, colour profile, proof and channel view, tip shape, preference, scratch-read state.
- A result that arrives after its document closed, its entry was refreshed or its dialog ended: dropped?
- Entry evicted when the panel or canvas is not drawn any more?
- Is the check and the write under one lock?
- **The same thing under two names**: a path as asked for against the path really written, an index against an id, a title against a document.
  Compare the resolved one (33430: a scripted save compared the request path).

## 4. What you see is what you commit
- Preview, drag picture, cursor outline, options-bar readout, committed pixels, export, Navigator and second views use
  the same rounding, resampling, clip, profile, order and default. Compare the two code paths line by line.
- During a drag: Proof Colors, Gamut Warning, channel views, masks, clipping, blend modes above, content past the
  canvas, fractional edges, zoom below 50 %.
- A fast path: list every condition under which it is wrong, and check the guard names each.

## 5. Modes, depths, profiles
Take each formula through 8/16/32-bit, Grayscale, CMYK, Lab, Indexed, Bitmap, Duotone, Multichannel, spot channels,
mask, Quick Mask; with a document profile, untagged, and with alpha between 0 and 1.
- 32-bit is linear and may be below 0 or above 1. Resampling and mixing of alpha needs premultiplied colour.
- Inks stay inks: a trip through RGB re-separates them (28499, 29789). F32 Lab gets no RGB transfer curve.
- Gray: which gray (working profile, dot gain, linear)?

## 6. History and actions
- Undo, redo, rollback, a jump in the History panel: is state beside the document (view, targets, sampler positions,
  live values) carried along? Redo across a crop or resize?
- At the History States limit and with coalesced or consolidated steps: still one step, and is the right step relabelled?
- No step when nothing changed. No step left from a cancelled gesture.
- Recording: does the step hold what was chosen, with and without its dialog? Playback on **another** document: does it
  overwrite more than the user recorded (31011)? Both players (UI and engine).

## 7. The gesture belongs to its press
- Tool, modifiers, target, document, view and button are decided at the press and kept until its end. What if the tool,
  tab, zoom, preference or modifier changes in between; the pointer is lost; a dialog opens; the middle button pans?
- Several events in one frame (press + release, Enter + arrow, key + click): processed in their order, none swallowed?
- A flag set at press is consumed once and by the press that set it.
- Ctrl/Alt/Shift while held: AltGr on Windows, NumLock keys, Command on macOS, latched modifiers from the panel,
  `ui.pointer` modifiers from automation (it holds no keyboard key).

## 8. The other document, window, layout
- An open field, popover, name edit, dialog or pick bound to document A when B becomes active, and back.
- Same document in two views, floating window, other monitor with another scale, hidden dock, Full Screen, Tab and
  Shift+Tab, panel in a flyout or bottom row, title or tab in the overflow menu, saved layout from an older version.

## 9. Special layers
Background, group (Pass Through, inherited lock and hiding), clipped layers, artboard and nested, type (on a path, in a
box, warped), shape past the canvas, smart object (linked, filters, filter mask), fill and adjustment, video, generative,
frame; mask unlinked or disabled, vector mask; empty layer; several selected.

## 10. Sibling paths of the fix
- Who else writes or reads this value? `git grep` for the old function, the field, one sibling value.
- Existing data: presets, prefs and files saved before the change still load and still work (26634).
- After merging main: `git diff <remote>/main...HEAD` holds only our change (`<remote>` is the one that points at storytold/photocraft: `upstream` in a fork's clone, where `origin` is the fork). A merge that takes our side of a conflict
  brings back what main fixed and drops its tests (27774, 27803).
- **Hand-offs**: one part of the change writes a value, another reads it. Same unit, space, rounding, default and "nothing" value on both sides?
  The bots name these as "architecture"; each half looks right alone.

- **What the change plugs into.** Late findings often stood in code the author never opened, because the new line looked complete:
  - An entry added to a shared list or match: read who uses the list. Which depths, modes and kinds does it now let in, also those the issue calls
    not measured (34979: filters added to a list ran in 16 and 32 bit as well)?
  - A flag or default of a shared dialog, prompt or job: what else does it switch on (33593: a dialog's Preview flag also started a filter job)?
    What do Escape, the close button and automation's cancel do in a box that has only OK (33776)?
  - A new option: is it saved, restored and reset where its neighbours are, and does it survive a restart (33943)?
  - A condition on the current tool or dialog: who changes it for a moment (an open colour picker, a held key; 33421)?
  - A new error: can the user do what it asks for (34915: the dialog could not change the value the message named)?

## 11. Cost
- Work per frame, per pointer event or per layer: a clone, a whole-document render, hashing or file access on the UI
  thread, a full-canvas pass for an empty layer.
- Memory: bounded by what? Give the number for a 30,000 x 30,000 px document.
- A cache switched off by the change (a new caller that clears it each frame).

## 12. Tests
- **Would it compile and run?** Eight blocking findings (six confirmed, none refuted) were code or test targets that did not build: a missing import, a private
  path, a wrong tuple or error type. Build every touched test target on the last commit, after the last merge.
- Mutation check, plus: does the fixture really reach the branch (it was at the default already, the hole was not a
  hole, the value never hit the clamp)?
- Assert the result itself: the text and not only that an alert exists, which pixels and not only how many, that focus
  moved and not only that nothing broke. The control and the case differ in the setting under test.
- An existing test changed to fit: say why main's expectation was wrong.
- **A tolerance wider than the bound** the PR, the comment or the message states, or a comparison of only a part (count, first item, one channel):
  a wrong result passes.
- **Trimming tests**: which branch did only the removed case reach? Name the test that still reaches it (33450: the zero angle has its own path).

## 13. Words
- Title, PR body, doc comments, `docs/control-protocol.md`, parity rows, params docs: true for the **last** commit.
  About 80 confirmed findings were about text that did not match the code. Re-read it after the last fix, not before.
- State what the PR leaves out and which behaviour of main it changes on purpose.
- Every number or case the issue states ("measured", "not measured") against the code. Not measured keeps today's
  behaviour, unless the issue or the PR text says otherwise for it (32178: "They follow the same rule here"): follow each of those cases through the change and compare the result with before.
- In `ui-egui` a text the user sees goes through `tl!`, also the text of an `Err` that ends in the status bar.
- Accessibility (AGENTS.md 21): role, translated name, state, keyboard focus, contrast in every theme, announcement of
  a change away from focus.

## Not worth reporting
- The craft-libs pin at the head of an open craft-libs PR (190 threads, all answered "intended"): the two merge as a
  pair. Check only that the pin is that PR's **current** head, every manifest and the lock file agree, egui-family patches
  match, and the PR body names the pair.
- Behaviour that is the same on main and that the PR does not make reachable or worse: name it in one line, no fix here.
- A wish to limit or widen behaviour against the measured reference. Look for the measurement in the issue first.
