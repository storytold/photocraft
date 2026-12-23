# PostScript font resolution

PSD text may identify a face by its PostScript name as well as a family/style.
The PostScript prefix need not match the family name, and the family stored with
a run can be a guess made from that name.

## Resolution

`FontDb::resolve_postscript` first looks for an installed face with that exact
PostScript name (families that share the guessed prefix are read first). When no
face has it, it preserves the existing lookup for literal and then loosely matched
PostScript names of variable-font instances. If no instance matches, a face whose
PostScript name differs only in spaces, punctuation or case (`ML-TT Karthika`,
`MLTTKarthika`), or is given by another of its name records, is taken; then a
face with that full name. Equally ranked alternate-name matches are ambiguous
and are not accepted as an exact face. Only then does it fall back
to a heuristic split of the name. The heuristic splits at the last hyphen, except
in the Indic "TT" names (`ML-TTKarthika`), where the hyphen belongs to the
family. A name without a hyphen loses a trailing capitalised style word
(`GmarketSansBold` → Gmarket Sans, 700; `ExampleSansSemiBoldItalic` → Example
Sans, 600, italic). A lowercase ending is not a style (`Daylight`), and a style
word after the vendor tag `MT` stays in the family (`ArialRoundedMTBold` →
Arial Rounded MT Bold).

The heuristic also gives the family, weight and slant stored on PSD import when
the exact face is absent. A legacy family whose name ends in a style word and
has no `MT` tag before it (`CooperBlack`) is then stored as the shorter family
(Cooper, 900) until the face is installed.

## Missing fonts

Opening a PSD or Affinity file already replaces a run's guessed family with the
installed family its PostScript name resolves to. A guess still stays on a run
when the face was absent at import and the document is reopened from `.pcraft`
after the font is installed, when fonts are registered after opening, or when a
command sets `font` and `postscriptName` together.

Missing-font detection (`missing_fonts` and `missing_fonts_in_layer`) and Replace
Missing Fonts use the same available-family and PostScript resolution as layout.
When the stored family is absent, the run is missing if neither the resolved face
nor a heuristic family is installed. When a family is installed but lacks the
requested face, the existing face-specific warning remains; a genuine alternate
PostScript name now resolves and avoids a false warning. A run that resolves is
not replaced because an unresolved run shares its family label.

A font file whose family name is only in a language fontique does not read (English
of India, for one) is registered under the family the font Catalog lists, so it
does not count as missing.

## Cost

Detection resolves the PostScript name when the stored family is unavailable or
the requested face needs to be checked. Alternate names are cached alongside
face info and invalidated with it when font data is registered or refreshed.
