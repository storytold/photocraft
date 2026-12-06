# Development log

- 2026-12-06: Completed picker fixes through Phase 2. Brush picker dialog key handling, shared deletion confirmation wording, and new-brush placement rules are covered by focused regression tests. Phase 1.5 (Styles/Shapes New action) was deferred at the user's request. No merge with `main` performed.
- 2026-12-06: Fixed an egui widget-layer identity collision when the floating Brushes panel and right-click brush picker render together. Scoped picker search and drag-preview overlay identities to their egui surface; preset architecture and swatch storage remain unchanged.
- 2026-12-06: Finished the clarified Phase 2 picker leftovers: Styles recents arranging; Swatches-only 11px Tiny Thumbnail with top/left borders; black Shapes previews and no footer New action; plain white numeric Brush size; shared New Group placement with brush hierarchy adaptation. Focused picker regressions pass. Deferred drop-outside behaviours remain untouched; branch is unmerged.

- Picker follow-up: disable Patterns footer plus, remove Styles footer plus, order Swatches Tiny Thumbnail before Small Thumbnail, restore full 11px Tiny swatch content with top/left-only edges, and route Shapes Recents canvas drops through BrowserAction::Drop.
