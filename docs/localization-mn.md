# Mongolian Cyrillic interface

PhotoCraft registers Mongolian as `mn`; the picker reads **Монгол** from the shared catalog's
`@id language.name` row. Tags `mn-MN`, `mn-Cyrl-MN` and `mn_MN.UTF-8` resolve through the
existing locale matcher. This catalog uses Cyrillic. Traditional vertical Mongolian script is
not implemented; other `mn-*` tags currently fall back to Cyrillic.

## Catalog dependency

Translations belong in [storytold/craft-i18n](https://github.com/storytold/craft-i18n):
`locales/mn/common.tsv` and `locales/mn/photocraft.tsv`. They are a separate contribution;
`craft-i18n.rev` must be updated to a merged catalog commit before this language ships.
Until then, the PhotoCraft change is a draft. The registry sets `complete_menus: true`
based on the proposed catalog's coverage. New strings without translations fall back to English.

As with other languages, `CRAFT_I18N_DIR` embeds the catalogs at build time. A build without
catalogs remains English-only. Local validation uses the proposed shared catalogs; the
unchanged release pin does not contain Mongolian yet. No catalog TSV files are restored in
this repository.

## Terminology and review

| English | Mongolian |
|---|---|
| Layer | Давхарга |
| Brush | Багс |
| Selection | Сонголт |
| Layer mask | Давхаргын маск |
| Quick Mask | Шуурхай маск |
| Layer comp | Давхаргын хувилбар |
| Brush stroke | Багсны зураас |
| Stroke (outline) | Хүрээ / хүрээлэх |
| Path | Зам |
| Artboard | Ажлын самбар |
| Preset | Бэлэн тохиргоо |
| Pattern | Хээ |
| Opacity | Тунгалаг бус байдал |
| Hue / saturation | Өнгөний туяа / ханалт |

CLDR provides `one` and `other`. Both catalog forms use the same counted noun, for example
`1 давхарга` and `3 давхарга`; the shared runtime owns the plural rules. The English source
keys, command IDs, placeholders, escapes and trailing dialog ellipses retain their meaning.

The catalog was prepared from public PhotoCraft English labels, using Google Translate for
drafts and AI-assisted revisions to terminology, commands and help text. No proprietary
localization resources were consulted or copied. The shared repository records provenance
and the MIT OR Apache-2.0 license. Native-speaker and image-editor terminology review remains
pending, especially for long help strings and rare filters. Key coverage is not a measure of
linguistic quality. Engine errors and parameter help can still appear in English.

## Verification

The locale tests cover the picker, regional and system locale matching, counted nouns,
fallback, language switching and persistence through the settings store. The live test
checks the File menu in the model shared by the native and in-window menus and verifies
default-font coverage of Mongolian Cyrillic, including Өө and Үү. The RAW Develop test
changes exposure, switches from English to Mongolian and back, and checks the visible
exposure label and the retained edits.

Set `CRAFT_I18N_DIR` to the absolute path of the proposed catalog checkout and
`CRAFT_I18N_REQUIRED=1` to require the catalogs. Run the focused checks with:

```sh
cargo test --locked -p photocraft-ui-egui --lib --test it -- mongolian bundled_catalogs_are_consistent picker_lists_english_first_then_names_alphabetically
cargo xtask i18n-report
```

The proposed catalog resolves all 3,366 source keys measured at PhotoCraft revision
`1617701d6d`. The 52 entries that match the source include product names, file formats,
units and placeholder-only labels. The report covers a changing set of UI strings.
Run the shared catalog checker in craft-i18n.
