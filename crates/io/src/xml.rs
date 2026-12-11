//! Which internal DTD subsets an SVG may carry: usvg parses with DTDs on, and a subset's
//! entities can expand into markup the nesting count never sees.

/// Deepest element nesting accepted, the same as for SVG drawings: real files stay far below.
#[cfg(test)]
const MAX_DEPTH: usize = crate::svg::MAX_XML_DEPTH;

/// Largest internal DTD subset accepted, in bytes. Real exports declare a handful of namespace
/// entities (a kilobyte or two).
pub(crate) const MAX_SUBSET_BYTES: usize = 16 << 10;

/// Does the text hold an internal DTD subset (`<!DOCTYPE x [ … ]>`) that could expand into
/// markup or grow without bound? Such a subset is refused; one that only declares plain-text
/// entities (an SVG 1.1 export's `<!ENTITY ns_extend "http://…">`) is fine.
///
/// Every `<!DOCTYPE` in the text is checked, not only the one a walk over the prolog reaches: a
/// quoted `?>` in the XML declaration must not hide it. One inside a comment may be refused
/// needlessly; that fails safe.
///
/// Each `<!DOCTYPE` starts a scan over what follows: the name and the quoted public/system ids
/// come first, a `[` outside quotes opens the subset, a `>` ends a DOCTYPE without one. Scans in
/// the same quote state go on alike, so one pass keeps just three flags (outside quotes, in `"`,
/// in `'`) and stays linear however many `<!DOCTYPE`s a comment holds. A subset is then read by
/// [`safe_subset_end`], and the pass goes on after it.
pub(crate) fn internal_subset(xml: &[u8]) -> bool {
    const DOCTYPE: &[u8] = b"<!DOCTYPE";
    let (mut bare, mut double, mut single) = (false, false, false);
    let mut at = 0;
    while let Some(&b) = xml.get(at) {
        if at.checked_sub(DOCTYPE.len()).and_then(|start| xml.get(start..at)) == Some(DOCTYPE) {
            bare = true;
        }
        if bare && b == b'[' {
            match safe_subset_end(xml, at.saturating_add(1)) {
                Some(end) => {
                    (bare, double, single) = (false, false, false);
                    at = end;
                    continue;
                }
                None => return true,
            }
        }
        (bare, double, single) = (
            (bare && !matches!(b, b'"' | b'\'' | b'>')) || (double && b == b'"') || (single && b == b'\''),
            (double && b != b'"') || (bare && b == b'"'),
            (single && b != b'\'') || (bare && b == b'\''),
        );
        at = at.saturating_add(1);
    }
    false
}

/// Reads an internal subset from `from` (just after its `[`) the way roxmltree does: comments,
/// processing instructions, and `<!ENTITY`, `<!ELEMENT`, `<!ATTLIST` and `<!NOTATION`
/// declarations. Returns the index after its `]`, or `None` when it is unterminated, holds
/// anything else, is longer than [`MAX_SUBSET_BYTES`], or declares an entity whose quoted value
/// contains `<` or a reference other than the five predefined ones (`&lt;` stays text, but
/// `&#60;` or `&other;` could put markup or a growing expansion in).
fn safe_subset_end(xml: &[u8], from: usize) -> Option<usize> {
    let limit = from.saturating_add(MAX_SUBSET_BYTES).min(xml.len());
    let xml = xml.get(..limit)?;
    let after = |from: usize, pat: &[u8]| -> Option<usize> {
        let at = xml.get(from..)?.windows(pat.len()).position(|w| w == pat)?;
        Some(from.saturating_add(at).saturating_add(pat.len()))
    };
    let mut i = from;
    loop {
        while xml.get(i)?.is_ascii_whitespace() {
            i = i.saturating_add(1);
        }
        let rest = xml.get(i..)?;
        if rest.starts_with(b"]") {
            return Some(i.saturating_add(1));
        } else if rest.starts_with(b"<!--") {
            i = after(i.saturating_add(4), b"-->")?;
        } else if rest.starts_with(b"<?") {
            i = after(i.saturating_add(2), b"?>")?;
        } else if rest.starts_with(b"<!ELEMENT") || rest.starts_with(b"<!ATTLIST") || rest.starts_with(b"<!NOTATION") {
            i = after(i, b">")?;
        } else if rest.starts_with(b"<!ENTITY") {
            // Up to the first `>` outside quotes; each quoted literal is checked.
            i = i.saturating_add(8);
            loop {
                match *xml.get(i)? {
                    b'>' => break,
                    q @ (b'"' | b'\'') => {
                        let end = i.saturating_add(1).saturating_add(xml.get(i.saturating_add(1)..)?.iter().position(|&b| b == q)?);
                        if !plain_text(xml.get(i.saturating_add(1)..end)?) {
                            return None;
                        }
                        i = end;
                    }
                    _ => {}
                }
                i = i.saturating_add(1);
            }
            i = i.saturating_add(1);
        } else {
            return None;
        }
    }
}

/// Is an entity value free of `<` and of references other than the five predefined entities?
fn plain_text(value: &[u8]) -> bool {
    const PREDEFINED: [&[u8]; 5] = [b"&amp;", b"&lt;", b"&gt;", b"&quot;", b"&apos;"];
    value.iter().enumerate().all(|(at, &b)| match b {
        b'<' => false,
        b'&' => PREDEFINED.iter().any(|p| value.get(at..).is_some_and(|rest| rest.starts_with(p))),
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested(levels: usize) -> String {
        format!("<a>{}{}</a>", "<g>".repeat(levels), "</g>".repeat(levels))
    }

    #[test]
    fn nesting_past_the_cap_is_an_error_not_a_stack_overflow() {
        let deep = nested(20_000);
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || assert!(crate::svg::nesting_depth(deep.as_bytes(), MAX_DEPTH).unwrap() > MAX_DEPTH))
            .unwrap()
            .join()
            .unwrap();
        // The root plus MAX_DEPTH - 1 levels is exactly MAX_DEPTH deep.
        assert_eq!(crate::svg::nesting_depth(nested(MAX_DEPTH - 1).as_bytes(), MAX_DEPTH).unwrap(), MAX_DEPTH);
        assert!(crate::svg::nesting_depth(nested(MAX_DEPTH).as_bytes(), MAX_DEPTH).unwrap() > MAX_DEPTH);
    }

    #[test]
    fn markup_in_comments_cdata_pis_and_attributes_adds_no_depth() {
        let g = "<g>".repeat(2 * MAX_DEPTH);
        let xml = format!("<?xml version=\"1.0\"?><!-- {g} --><a t=\"&lt;&gt; /&gt; >\"><![CDATA[ {g} ]]><?pi {g} ?><b/></a>");
        assert!(crate::svg::nesting_depth(xml.as_bytes(), MAX_DEPTH).unwrap() <= MAX_DEPTH);
    }

    /// The scan per `<!DOCTYPE` that [`internal_subset`] folds into one pass.
    fn internal_subset_per_doctype(xml: &[u8]) -> bool {
        const DOCTYPE: &[u8] = b"<!DOCTYPE";
        xml.windows(DOCTYPE.len()).enumerate().filter(|(_, w)| *w == DOCTYPE).any(|(at, _)| {
            let mut quote = None;
            for &b in &xml[at + DOCTYPE.len()..] {
                match quote {
                    Some(q) if b == q => quote = None,
                    Some(_) => {}
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    None if b == b'[' => return true,
                    None if b == b'>' => return false,
                    None => {}
                }
            }
            false
        })
    }

    #[test]
    fn the_one_pass_doctype_scan_agrees_with_a_scan_per_doctype() {
        let parts: [&[u8]; 7] = [b"<!DOCTYPE", b"\"", b"'", b"[", b">", b"a", b"<!-- "];
        // Every sequence of up to six parts, so the scans overlap in each quote state.
        let mut checked = 0;
        for len in 0..=6u32 {
            for mut code in 0..parts.len().pow(len) {
                let mut xml = Vec::new();
                for _ in 0..len {
                    xml.extend_from_slice(parts[code % parts.len()]);
                    code /= parts.len();
                }
                assert_eq!(internal_subset(&xml), internal_subset_per_doctype(&xml), "{}", String::from_utf8_lossy(&xml));
                checked += 1;
            }
        }
        assert!(checked > 100_000);
    }

    #[test]
    fn many_doctypes_in_a_comment_scan_in_linear_time() {
        // A scan per `<!DOCTYPE` reads on to the end from each of the ~1.9 million here, some
        // 10^13 steps; one pass reads the 16 MiB once.
        let xml = format!("<!-- {} --><a/>", "<!DOCTYPE".repeat((16 << 20) / 9));
        let started = std::time::Instant::now();
        assert!(!internal_subset(xml.as_bytes()));
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
    }

    #[test]
    fn an_internal_subset_is_refused_an_external_doctype_parses() {
        let krita = "<?xml version=\"1.0\"?>\n<!-- c --><!DOCTYPE DOC PUBLIC '-//KDE//DTD krita 2.0//EN' 'http://www.calligra.org/DTD/[krita].dtd'>\n<DOC/>";
        assert!(!internal_subset(krita.as_bytes()));
        let g = ("<g>".repeat(20_000), "</g>".repeat(20_000));
        let big = "x".repeat(MAX_SUBSET_BYTES);
        let with = |decls: &str| format!("<!DOCTYPE a [{decls}]><a>&e;</a>");
        let (lt, amp) = ('\u{3c}', '\u{26}');
        for xml in [
            with(&format!("<!ENTITY e \"{lt}b/>\">")),
            with(&format!("<!ENTITY e '{lt}b/>'>")),
            with(&format!("<!ENTITY e \"{amp}#60;b/>\">")),
            with(&format!("<!ENTITY e \"{amp}#38;#60;b/>\">")),
            with(&format!("<!ENTITY e \"{amp}y;\">")),
            // a quote in a comment must not hide the markup entity after it
            with(&format!("<!-- \" --><!ENTITY e \"{lt}b/>\"><!-- \" -->")),
            with("<!ENTITY e \"x\"><!FOO>"),
            with("<!ENTITY e \"x\""),
            with(&format!("<!ENTITY e \"{big}\">")),
            with(&format!("<!-- {big} -->")),
            // a later DOCTYPE is checked too
            format!("{}<!DOCTYPE b [<!ENTITY e \"{lt}b/>\">]><a/>", with("<!ENTITY e \"x\">")),
            format!("\u{feff}<?xml version=\"1.0\"?><!-- ' --> <!DOCTYPE a [<!ENTITY e \"{lt}b/>\">]><a/>"),
            format!("<!DOCTYPE a [<!ENTITY e \"{}{}\">]><a>&e;</a>", g.0, g.1),
            // roxmltree reads the declaration's values as quoted attributes, so they may hold `?>`.
            format!("<?xml version=\"?>\"?><!DOCTYPE a [<!ENTITY e \"{}{}\">]><a>&e;</a>", g.0, g.1),
        ] {
            assert!(internal_subset(xml.as_bytes()), "accepted {xml:.60}");
        }
    }

    /// A drawing app's SVG 1.1 export declares its namespaces as entities in an internal subset.
    #[test]
    fn a_subset_of_plain_text_entities_parses() {
        let export = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Generator: a drawing app -->\n\
            <!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\" [\n\
            \t<!ENTITY ns_extend \"http://ns.example.com/Extensibility/1.0/\">\n\
            \t<!ENTITY ns_graphs 'http://ns.example.com/Graphs/1.0/?a=1&amp;b=2'>\n\
            \t<!ENTITY lt2 \"&lt;\">\n\
            \t<!ATTLIST svg x CDATA #IMPLIED>\n\
            \t<?pi \"?>\n\
            ]>\n<svg xmlns:x=\"&ns_extend;\"/>";
        assert!(!internal_subset(export.as_bytes()));
    }
}
