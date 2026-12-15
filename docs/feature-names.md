# Feature naming

PhotoCraft names its own raw-processing workspace **RAW Develop**, the adjustment **RAW Develop Filter**, and its raw preferences **RAW Defaults**. All 34 shipped non-English catalogs use the new keys and localized labels.

## Compatibility boundary

The `filter.cameraRaw` command, raw preference IDs, Rust type names and serialized settings remain stable. Existing documents retain their own saved filter names. New filters get the neutral display name.

Adobe Camera Raw PSD/action descriptor class names, XMP namespaces and the settings-file compatibility descriptions are unchanged. Import/export mapping code and attribution are unchanged.

A Photoshop action's step name is stored in the action file, so a saved Camera Raw step keeps Photoshop's "Camera Raw Filter" wording and a loaded action round-trips unchanged. Only PhotoCraft's own step labels, menus and windows say RAW Develop Filter.

## Validation before readiness

Review menu and dialog layout in the supported interfaces, run the engine/UI tests and the existing PSD/action/XMP round-trip tests, and complete the normal platform gates. This is a feature naming change, not a legal determination.

The catalog cleanup removes 136 dormant rows for branded composer labels, PDF presets, old Photoshop defaults and the unused raw-opening label. No active non-localization call sites use those keys. Current PhotoCraft defaults and required compatibility descriptions remain intact. Regression guards cover production Rust display literals and catalog keys; explicit exceptions document interchange descriptions and identifiers.

## Clear Haze

**Filter › Clear Haze…** (`filter.clearHaze`) removes haze, fog and thin smoke. Checked on 2026-12-15 by web search only:

- "Remove Haze" is not used: Photoshop Elements has an Enhance › Remove Haze menu item, so our menu would copy its wording.
- "Dehaze" is not used as our label: it is the slider name in Adobe's raw tools. RAW Develop keeps its existing Dehaze slider.
- "Clear Haze" was not found as another product's feature name. It appears only as descriptive text (Evoto's "Clear Haze, Reveal Depth" page title). Other products name the same feature Haze Removal (Affinity Photo, Corel PaintShop Pro) or Dehaze (Luminar).

The USPTO, EUIPO and WIPO register searches in standards/naming.md rule 4 have not been run yet.
