# Development log

- 2026-12-06: Completed picker fixes through Phase 2. Brush picker dialog key handling, shared deletion confirmation wording, and new-brush placement rules are covered by focused regression tests. Phase 1.5 (Styles/Shapes New action) was deferred at the user's request. No merge with `main` performed.
- 2026-12-06: Fixed an egui widget-layer identity collision when the floating Brushes panel and right-click brush picker render together. Scoped picker search and drag-preview overlay identities to their egui surface; preset architecture and swatch storage remain unchanged.
