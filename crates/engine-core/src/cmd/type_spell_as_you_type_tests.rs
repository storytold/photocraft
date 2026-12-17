//! #8204: spell check as you type leaves out words in all caps, URLs and e-mail addresses, and
//! names the languages it has no dictionary for. `edit.checkSpelling`'s `list` takes the same
//! rules (`skipAllCaps`, `skipUrls`) and reports those languages (`unchecked`), so automation
//! sees what the underline shows. Check Spelling itself keeps flagging every word.

use serde_json::{Value, json};

use crate::Session;

const CMD: &str = "edit.checkSpelling";

fn session(text: &str) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 100, "background": "white"})).unwrap();
    let r = s.execute("type.create", json!({"x": 10, "y": 50, "text": text, "size": 12})).unwrap();
    (s, r["layer"].as_u64().unwrap())
}

fn words(r: &Value) -> Vec<String> {
    r["misspellings"].as_array().unwrap().iter().map(|m| m["word"].as_str().unwrap().to_string()).collect()
}

#[test]
fn as_you_type_rules_leave_out_all_caps_urls_and_mail_addresses_only_when_asked() {
    let (mut s, id) = session("Teh ZQXV sale at www.zqxvshop.com or https://zqxv.example/brwon and zqxv@mailhost.org");
    let all = words(&s.execute(CMD, json!({"layer": id})).unwrap());
    for flagged in ["Teh", "ZQXV", "zqxvshop", "brwon", "mailhost"] {
        assert!(all.iter().any(|w| w == flagged), "Check Spelling still flags {flagged}: {all:?}");
    }
    let r = s.execute(CMD, json!({"layer": id, "skipAllCaps": true, "skipUrls": true})).unwrap();
    assert_eq!(words(&r), ["Teh"], "only the typo outside the acronym, the URLs and the address");
    assert_eq!(r["count"], 1);
    // Each rule on its own leaves out only its own words.
    let caps = words(&s.execute(CMD, json!({"layer": id, "skipAllCaps": true})).unwrap());
    assert!(!caps.iter().any(|w| w == "ZQXV") && caps.iter().any(|w| w == "zqxvshop"), "{caps:?}");
    let links = words(&s.execute(CMD, json!({"layer": id, "skipUrls": true})).unwrap());
    assert!(links.iter().any(|w| w == "ZQXV") && !links.iter().any(|w| w == "zqxvshop" || w == "brwon" || w == "mailhost"), "{links:?}");
}

#[test]
fn a_single_capital_and_mixed_case_words_are_still_checked() {
    let (mut s, id) = session("Zqxv I teH");
    let r = s.execute(CMD, json!({"layer": id, "skipAllCaps": true, "skipUrls": true})).unwrap();
    let found = words(&r);
    assert!(found.iter().any(|w| w == "Zqxv") && found.iter().any(|w| w == "teH"), "{found:?}");
}

#[test]
fn languages_without_a_dictionary_are_named_and_not_checked() {
    let (mut s, id) = session("Teh bonjuor zqxv");
    let r = s.execute(CMD, json!({"layer": id})).unwrap();
    assert!(r.get("unchecked").is_none(), "every word is English here: {r}");
    // "bonjuor zqxv" in French, which has no bundled dictionary.
    s.execute("type.setStyle", json!({"layer": id, "range": [4, 16], "language": "fr"})).unwrap();
    let r = s.execute(CMD, json!({"layer": id})).unwrap();
    assert_eq!(words(&r), ["Teh"], "the French words are not flagged");
    assert_eq!(r["unchecked"], json!(["fr"]));
}

#[test]
fn only_words_a_check_would_examine_name_their_language() {
    let (mut s, id) = session("2024 PARIS www.zqxvshop.com bonjuor");
    s.execute("type.setStyle", json!({"layer": id, "range": [0, 28], "language": "fr"})).unwrap();
    let r = s.execute(CMD, json!({"layer": id, "skipAllCaps": true, "skipUrls": true})).unwrap();
    assert!(r.get("unchecked").is_none(), "no French word is left unchecked: {r}");
    let r = s.execute(CMD, json!({"layer": id})).unwrap();
    assert_eq!(r["unchecked"], json!(["fr"]), "Check Spelling alone skips none of them: {r}");
    // A French word makes the language count.
    s.execute("type.setStyle", json!({"layer": id, "range": [28, 35], "language": "fr"})).unwrap();
    let r = s.execute(CMD, json!({"layer": id, "skipAllCaps": true, "skipUrls": true})).unwrap();
    assert_eq!(r["unchecked"], json!(["fr"]));
}

#[test]
fn an_empty_language_tag_names_no_language() {
    let (mut s, id) = session("zqxv bonjuor");
    s.execute("type.setStyle", json!({"layer": id, "range": [0, 12], "language": ""})).unwrap();
    let r = s.execute(CMD, json!({"layer": id})).unwrap();
    assert!(r.get("unchecked").is_none(), "{r}");
}

#[test]
fn a_skip_option_that_is_not_a_boolean_is_refused() {
    let (mut s, id) = session("Teh");
    for key in ["skipAllCaps", "skipUrls"] {
        for value in [json!("true"), json!(1)] {
            assert!(s.execute(CMD, json!({"layer": id, key: value})).is_err(), "{key}");
        }
    }
}

#[test]
fn a_word_joined_to_an_address_by_punctuation_is_still_checked() {
    let (mut s, id) = session("teh,zqxv@mailhost.org (brwon:zqxv@mailhost.org)");
    let r = s.execute(CMD, json!({"layer": id, "skipUrls": true})).unwrap();
    let found = words(&r);
    assert!(found.iter().any(|w| w == "teh") && found.iter().any(|w| w == "brwon"), "{found:?}");
    assert!(!found.iter().any(|w| w == "zqxv" || w == "mailhost"), "the addresses stay out: {found:?}");
}
