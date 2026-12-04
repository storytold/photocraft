# Feature naming

PhotoCraft names its own raw-processing workspace **RAW Develop**, the adjustment **RAW Develop Filter**, and its raw preferences **RAW Defaults**. All 34 shipped non-English catalogs use the new keys and localized labels.

## Compatibility boundary

The `filter.cameraRaw` command, raw preference IDs, Rust type names and serialized settings remain stable. Existing documents retain their own saved filter names. New filters get the neutral display name.

Adobe Camera Raw PSD/action descriptor class names, XMP namespaces and the settings-file compatibility descriptions are unchanged. Import/export mapping code and attribution are unchanged.

A Photoshop action's step name is stored in the action file, so a saved Camera Raw step keeps Photoshop's "Camera Raw Filter" wording and a loaded action round-trips unchanged. Only PhotoCraft's own step labels, menus and windows say RAW Develop Filter.

## Validation before readiness

Review menu and dialog layout in the supported interfaces, run the engine/UI tests and the existing PSD/action/XMP round-trip tests, and complete the normal platform gates. This is a feature naming change, not a legal determination.

The catalog cleanup removes 136 dormant rows for branded composer labels, PDF presets, old Photoshop defaults and the unused raw-opening label. No active non-localization call sites use those keys. Current PhotoCraft defaults and required compatibility descriptions remain intact. Regression guards cover production Rust display literals and catalog keys; explicit exceptions document interchange descriptions and identifiers.

## Grain (adjustment layer, #1748)

Layer › New Adjustment Layer › Grain… and the Grain layer's Properties rows (Amount, Size, Roughness, Monochrome) use plain descriptive words. Checked on 2026-12-02 under `standards/naming.md` rule 4:

- Owner's list: Adobe's trademark list for general distribution (as of May 21, 2026, linked from adobe.com/legal/permissions/trademarks.html) has no mark named or containing "Grain".
- Common use, three unrelated products naming their own feature with the word: darktable's *grain* processing module, Adobe Camera Raw's Effects › Grain and Boris FX Optics' Grain filter. PhotoCraft already ships the word for the Filter Gallery's Grain filter.
- Not run: the USPTO, EUIPO/TMview and WIPO Global Brand Database searches.

Decision: keep "Grain", a description of what the layer adds. This is a naming record, not a legal determination.
