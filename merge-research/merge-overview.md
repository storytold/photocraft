# PhotoCraft picker integration — merge brief

## Target

Integrate the substantial PhotoCraft-specific picker and asset-browser implementation from `feature/picker-gradients-parity` into current `main`, working on `feature/picker-merge`. Treat this as a near-term, large-scale integration: move coherent subsystems and get the application running, rather than reducing the feature to a sequence of isolated helper-function ports.

The feature picker implementation is the primary source for asset-browser behavior and picker UX. Main remains the source of truth for all behavior already implemented there, and for the current engine, application, workspace, panel, and framework architecture. The integration must retain both sets of behavior.

## Non-negotiable integration rules

1. Keep the feature branch's substantial PhotoCraft-specific browser architecture wherever it represents required product behavior: mixed item/group hierarchy, nested groups, path identity, custom order, multi-selection, exact drop positions, menus, dialogs, rename flows, recents, search, display modes, previews, and asset adapters.
2. Do not replace those semantics with a simpler framework preset browser when its model cannot represent them. Use framework components where they fit; extend or host the custom browser where they do not.
3. Preserve every main-only behavior and its tests. Main's existing preset and brush pickers, brush panel behavior, swatches behavior, panel commands, saved workspace behavior, and current engine contracts are regression requirements.
4. Remove the feature branch's `vendor/craft-ui` folder. Use the external Craft UI dependency, with the window-style support required by the current application. Keep main's current framework-backed docking/workspace and panel-host architecture; adapt the feature browser to it.
5. Preserve main's engine split and facade. Port feature-only engine semantics only into the corresponding current engine crates and APIs; never restore the old monolithic engine tree.
6. Keep the work PhotoCraft-specific and coherent. Large file/tree replacements are expected where the feature implementation is the right foundation. Make compatibility adaptations at integration boundaries instead of fragmenting the browser into unrelated one-off ports.
7. Research documents contain findings and execution guidance only. Open questions and decisions belong in the chat, not in these files.

## Branch and scope facts

- Integration branch: `feature/picker-merge`, based on `main`.
- Source branch inspected: `feature/picker-gradients-parity`, tip `58ebc8d28e17db9c93e1c5ebffe06947e1dec93d`.
- Merge base: `d95fdf3181c01ad41e95456091a394b105a9afb2`.
- Branch history counts: `main` has 18,762 commits not in the feature branch; the feature has 131 commits not in main.
- Three-way changed-path counts from the merge base: 5,080 paths on main, 146 on the feature branch, 79 overlapping paths.
- Feature picker tree: 40 Rust files, 22,855 lines, including 3,984 lines in explicitly named test files and approximately 18,871 lines of non-test picker implementation.
- Feature vendored Craft UI: 23 files and 5,639 lines. This folder is not part of the target integration.
- Local Craft source checkout: `C:\Users\Manuel\Documents\GitHub\craft-libs`, on `main` at `55ce4428befed485269e463db4d0494982e5768f` (2026-12-06), tracking `origin/main`; working tree was clean when inspected.
- Main's Craft dependency pin remains `fa00c191092c35b8ce355801a48cdc611d02e817`. The local checkout is newer and available for direct API/source inspection, but its existence does not itself justify changing PhotoCraft's dependency revision.

## Ownership boundaries

| Area | Target ownership |
|---|---|
| PhotoCraft asset browser, hierarchy, identity, selection, ordering, drag/drop, picker state and asset adapters | Feature implementation, moved as coherent units and adapted to main |
| Main-only picker and panel behavior | Main implementation, retained and regression-tested |
| Engine internals, command registration, document model and current preset APIs | Main architecture; narrowly extend for proven feature-only behavior |
| Craft UI dependency, window styles, docking, workspace and panel hosting | External Craft dependency plus main's current integration; no vendored feature copy or old docking stack |
| Icons, theme and app styling | Main baseline, with required picker-specific additions adapted into it |
| Tests | Retain main tests; port feature behavior tests to the integrated architecture |

## Architectural decision already supported by code inspection

The feature browser's hierarchy and ordering model is not equivalent to the framework preset-library model. The feature supports mixed peers (cards and groups) at each hierarchy level, path-based identity, and distinct before/after/prepend/append destinations. The framework model inspected at main's pinned Craft revision uses a more constrained preset/group model and does not encode all of those distinctions. Therefore, the custom PhotoCraft browser remains the owner of those semantics. Craft remains valuable for its existing document-window API and styles, docking, panel hosting, and compatible UI primitives, but its preset browser must not silently become the data or behavior model for the custom asset browser.

## Expected change size

The feature picker subtree alone is 22.9k lines across 40 files. A reasonable planning range for the complete picker integration is:

| Change class | Expected scale |
|---|---:|
| Picker/browser/adapters/state implementation brought in or substantially rewritten | 17k–21k added/rewritten lines |
| Feature picker tests retained/adapted | 3k–5k added/rewritten lines |
| Main integration, state/persistence, panel registration, Craft/window-style and icon/theme adapters | 1k–3k changed lines |
| Main picker code removed or substantially replaced | 2k–5k deleted/rewritten lines, depending on how much existing UI is retained as adapters |
| Likely overall diff | roughly 20k–27k insertions and 3k–7k deletions; net growth roughly 13k–24k lines |

These are planning estimates, not measured patch statistics. They assume the feature browser is carried over substantially intact, main's existing behaviors are preserved, and tests are adapted rather than copied blindly. Engine model extensions and external Craft dependency changes are additional and are not reliably estimable until their exact APIs and scope are pinned.

## Execution sequence

1. Use `feature/picker-gradients-parity` as the source ref. Inspect Craft APIs against the local sibling `craft-libs` checkout when useful, but keep main's current external Craft pin unless integration reveals a specific missing API; the pinned revision already contains `DocumentWindow` and `DocumentWindowStyle`.
2. Freeze a main-only regression inventory for every affected picker, panel, command, preference, and workspace behavior.
3. Port the feature browser tree as a coherent subsystem, retaining its data models and internal test coverage; adapt imports, app state access, commands, rendering, and framework boundaries to main.
4. Integrate each asset adapter and panel surface while preserving existing main behavior. Do not route a feature panel through a less expressive framework model merely to avoid retaining the custom browser.
5. Integrate the Craft dependency/window-style support and main workspace/panel host. Remove `vendor/craft-ui` and all stale imports from the feature implementation.
6. Reconcile persistence and engine contracts, including the identified Styles model delta, without overwriting main's engine architecture.
7. Port missing regression invariants, then run focused test batches with `-j 2` and the single `target/` directory.

## Current implementation status

This is a research and planning update only. No application code has been merged or changed; no build or test has been run. The working tree contains only the `merge-research/` planning documents.

See [merge-research.md](merge-research.md) for the source map, behavioral boundaries, migration order, risk controls, and diff-sizing basis.
