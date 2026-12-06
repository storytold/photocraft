# Picker map (Phase 0.1)

| Surface | Drawing entrypoint | Shared browser? | Data and action provider |
|---|---|---|---|
| Styles | `pickers/panels.rs::styles_panel` | Yes: `BrowserAdapter` + `picker_shell` + `browser_with_root_sequence` | Inline Styles projection from `session.presets.styles`; inline adapter paints `style_texture` and dispatches `style.presets.*` commands. |
| Gradients | `pickers/adapters/gradients.rs::gradients_panel` (forwarded by `pickers/panels.rs`) | Yes: shared shell/browser | Gradients adapter projects `session.presets.gradients`, paints gradient previews, and dispatches `gradient.presets.*` commands. |
| Swatches | `pickers/adapters/swatches.rs::panel` | Yes: shared shell/browser | Swatches adapter projects the swatch library, paints swatches, and dispatches swatch/preset commands; specialized import/export remains in the adapter. |
| Patterns | `pickers/adapters/patterns.rs::patterns_panel` (forwarded by `pickers/panels.rs`) | Yes: shared shell/browser | Patterns adapter projects pattern groups, paints pattern textures, and dispatches `pattern.presets.*` commands. Compact pattern views also have adapter-owned render/action paths. |
| Shapes | `pickers/panels.rs::shapes_panel` | Yes: `BrowserAdapter` + `picker_shell` + `browser_with_root_sequence` | Inline Shapes projection from `presets::shapes::all_groups`; inline adapter paints `shape_texture` and dispatches `shape.presets.*` commands. |
| Brushes (panel) | `brushes_tab.rs::show` | Yes: `adapters/brushes.rs::preset_list` -> shared browser/shell | Brush adapter projects `session.tools.presets` through `brush_engine_adapter.rs`, paints brush previews, and maps browser actions to brush preset actions/commands. |
| Brushes (right-click) | `adapters/brush_picker.rs::body` | Yes: calls `adapters/brushes.rs::picker_browser_with_shell`, which uses the shared browser/shell | Same brush engine projection and action mapping as the docked panel; popup-specific controls and lifecycle live in `brush_picker.rs`. |

Styles and Shapes are not separate browser implementations: both use the shared browser directly, but their adapters are currently inline in `pickers/panels.rs` rather than under `pickers/adapters/`.
