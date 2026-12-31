# Feature naming

PhotoCraft names its own raw-processing workspace **RAW Develop**, the adjustment **RAW Develop Filter**, and its raw preferences **RAW Defaults**. All 34 shipped non-English catalogs use the new keys and localized labels.

## Compatibility boundary

The `filter.cameraRaw` command, raw preference IDs, Rust type names and serialized settings remain stable. Existing documents retain their own saved filter names. New filters get the neutral display name.

Adobe Camera Raw PSD/action descriptor class names, XMP namespaces and the settings-file compatibility descriptions are unchanged. Import/export mapping code and attribution are unchanged.

A Photoshop action's step name is stored in the action file, so a saved Camera Raw step keeps Photoshop's "Camera Raw Filter" wording and a loaded action round-trips unchanged. Only PhotoCraft's own step labels, menus and windows say RAW Develop Filter.

## Validation before readiness

Review menu and dialog layout in the supported interfaces, run the engine/UI tests and the existing PSD/action/XMP round-trip tests, and complete the normal platform gates. This is a feature naming change, not a legal determination.

The catalog cleanup removes 136 dormant rows for branded composer labels, PDF presets, old Photoshop defaults and the unused raw-opening label. No active non-localization call sites use those keys. Current PhotoCraft defaults and required compatibility descriptions remain intact. Regression guards cover production Rust display literals and catalog keys; explicit exceptions document interchange descriptions and identifiers.

## Outline Fill (paint.outlineFill)

The tool that fills or strokes a freehand, Alt-click, rectangle or ellipse outline, instead of selecting it, is the **Outline Fill Tool**. It sits in the Paint Bucket's group (key G).

Check of 2026-12-05 (standards/naming.md rule 4):

- *Owners' lists and web search:* no software trademark found for "Outline Fill". The phrase appears elsewhere only as an ordinary description, for example of a digitizing method in embroidery software.
- *Registers, 2026-12-08:* no mark named "Outline Fill" in any class. USPTO Trademark Search (`CM:"outline fill"`): no results. EUIPO TMview ("outline fill"): four figurative marks whose descriptions mention an outline and a fill; none is named Outline Fill. WIPO Global Brand Database (brand name "outline fill"): the closest matches are marks named "Outline" in unrelated classes.

This is a naming record, not a legal determination.

## Filter layers

A filter that stands in the layer stack on its own, applied to the layers beneath it, is a **filter
layer** (Layer › New Filter Layer, `docs/filter-layers.md`). The name describes the feature in
plain words and uses no other product's name for it.

## Agent (window.panel.agent)

Window › Agent is the panel where the person's own command-line agent works on the open document
with PhotoCraft's tools. The label is the shared panel's (craft-libs `craft-agent`), which FigCraft
uses too.

Check of 2026-12-20 (standards/naming.md rule 4): "Agent" is an ordinary descriptive word for a
program that acts for the person. Several unrelated editors and development tools name a panel or
mode that runs such a program "Agent" or "Agent panel" in this descriptive sense. No register search
was run for this single common word. This is a naming record, not a legal determination.

## Clarity and dehaze (layer.newAdjustmentLayer.clarityDehaze)

Layer › New Adjustment Layer › Clarity and dehaze… (#3470, #22746) and its Properties rows (Clarity, Dehaze) use plain descriptive words for local contrast and for removing haze. RAW Develop's Effects already names the same two controls so.

No trademark list or register was searched for these words. This is a naming record, not a legal determination.

## Light (layer.newAdjustmentLayer.light)

Layer › New Adjustment Layer › Light… (#6543) and its Properties rows (Exposure, Contrast, Highlights, Shadows, Whites, Blacks) use plain descriptive words for how bright a picture and its parts are. RAW Develop already names the same six controls so, under the same heading.

No trademark list or register was searched for these words. This is a naming record, not a legal determination.

## Grain (layer.newAdjustmentLayer.grain)

Layer › New Adjustment Layer › Grain… (#1748) and its Properties rows (Amount, Size, Roughness) use plain descriptive words for the film grain the layer adds.

Check of 2026-12-02 (standards/naming.md rule 4): no mark named or containing "Grain" on the reference application owner's published trademark list. Several unrelated photo editors use the word for the same effect, and PhotoCraft already uses it for a Filter Gallery filter. The USPTO, EUIPO/TMview and WIPO registers were not searched. This is a naming record, not a legal determination.

## Dynamic Text (type.dynamicText)

Type that is sized line by line to fill its text box is **Dynamic Text**, with the layouts Block,
Circle, Arch and Bow. The words describe what the type does: it follows its box as the text or the
box changes.

Check of 2026-12-22 (standards/naming.md rule 4):

- *Owner's trademark list:* the public trademark database of the company whose editor also uses the
  words doesn't list "Dynamic Text".
- *Web search:* no registration of the exact words was found; other products use "dynamic text"
  descriptively for text that changes or fits its area.
- *Registers:* USPTO, TMview and the WIPO Global Brand Database were not searched directly.

This is a naming record, not a legal determination.

## AI Fill (edit.generativeFill)

Edit › AI Fill… and its row in the selection tools' right-click menus (#17084) use the name the suite's
names list gives this feature (standards/naming.md). Both are greyed until the command exists (#41).

Check of 2026-12-22 (standards/naming.md rule 4): the names list marks "AI Fill" as US-checked on
2026-11-16 (the owner's trademark list and a US register search). The WIPO Global Brand Database
search the list still asks for was not run: its result page could not be read without a browser. This
is a naming record, not a legal determination.

## Host menu (`--host-menu`)

The one extra menu that the program which starts PhotoCraft adds to the menu bar (`--host-menu <file>`,
`PHOTOCRAFT_HOST_MENU`, the control method `host.events`, the row ids `host.menu.<id>`) is the **host
menu**; the notices about it and the reasons a menu file is refused call it that. The menu's own title
and labels come from that program's file and are not PhotoCraft's names.

"Host" already has other meanings in this repository. Code comments use it loosely for the machine
PhotoCraft runs on and for whatever holds a tool or a window. Two uses are close to this one, and this
is a third, distinct one:

- a comment in `crates/ui-egui/src/dock.rs` says "the embedding host" for the application PhotoCraft is
  embedded in, which owns the menu-bar flag of a saved layout;
- `docs/plugins.md` says "the host" for PhotoCraft's own side of the plug-in interface, the code that
  runs a WebAssembly plug-in;
- here the host is the program that launched PhotoCraft and drives it over the control channel.

Check of 2026-12-24 (standards/naming.md rule 4), for "host menu", "Host Menu", `--host-menu` and
`host.events`:

- *Owner's trademark list:* none to check. The name was not taken from another product's interface and
  names no company or product.
- *Web search:* no registration of "Host Menu" was found; the nearest results were marks that hold only
  one of the two words. Three unrelated products use "Host menu" descriptively for a menu of their own,
  none with ™ or ®: the documentation of two monitoring systems by different makers (in one a menu of
  shortcuts for a monitored host, in the other the menu of a host's views), and an installation guide
  that sends its reader to the Host menu of a hypervisor's host client. In all three the host is a
  machine, not a launching program. The search also showed that the
  documentation of two production-pipeline frameworks uses "host" for the application an integration
  runs in, the reverse of the use here: to their users PhotoCraft would be the host.
- *Registers:* USPTO Trademark Search, word mark holding the phrase, live or dead: no results for
  "host menu", "hostmenu", "host menus" or "host events". EUIPO eSearch, verbal element holding the
  words: no results for "host menu", "hostmenu" or "menu host". Both were asked through the data
  endpoint their search page calls, since neither page renders without a browser; the same query finds
  a mark known to be registered in both, so an empty answer is a real one. TMview was not searched: it rejected the request.
  The WIPO Global Brand Database was not searched: its result page stands behind an automated-access
  check.
- *Decision:* kept, as two ordinary descriptive words. The TMview and WIPO searches are still open, and
  whether "host" is the right word beside its other meanings is an open question of the feature
  request.

## Compare with Original (view.compareWithOriginal)

View › Compare with Original (#28252) shows the image as it was opened beside the current one, with a
line between them that can be moved. The words say what it does. The line is the **Comparison Line**
and the options bar's button that ends the mode is **Close Comparison**. Its View dropdown (#28253) offers
**Split Left/Right**, **Split Top/Bottom** and **Original Only**, which describe what each one shows.

Check of 2026-12-24 (standards/naming.md rule 4):

- *Web search:* no product was found that uses the exact words as a feature name. Many photo tools use
  "compare", "original" and "before and after" as plain words for the same kind of view.
- *Decision:* the reference application's own name for its mode is not used.
- *Registers:* the owner's trademark list, USPTO, TMview and the WIPO Global Brand Database were not
  searched.

This is a naming record, not a legal determination.

## Plugins Panel and Manage Plugins (window.panel.plugins, plugin.manage)

The Plugins menu's **Plugins Panel** and **Manage Plugins…** are plain descriptions: a panel of the installed plug-ins, and
a window to manage them.

No trademark list or register was searched for these words. This is a naming record, not a legal determination.

## Performance Report (help.performanceReport)

Help › Performance Report… times PhotoCraft on the user's computer and writes the result to a file. The name is a plain
description of what it makes.

No trademark list or register was searched for these words. This is a naming record, not a legal determination.
