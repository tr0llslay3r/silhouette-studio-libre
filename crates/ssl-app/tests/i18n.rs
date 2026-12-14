//! Every interface text has a German translation, and the table holds
//! nothing that's no longer used (as the Qt translation workflow ensured).

use std::collections::BTreeSet;
use std::path::Path;

use regex::Regex;

fn sources(dir: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(std::fs::read_to_string(path).unwrap());
        }
    }
}

fn used_texts() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    sources(&root.join("ssl-app/src"), &mut files);
    sources(&root.join("ssl-core/src"), &mut files);
    let call = Regex::new(r#"\b(?:tr|tr_args|tr_noop)\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
    let mut texts = BTreeSet::new();
    for file in files {
        // Leave out the modules' own tests.
        let code = file.split("#[cfg(test)]").next().unwrap();
        for capture in call.captures_iter(code) {
            let text = capture[1]
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
            texts.insert(text);
        }
    }
    texts
}

#[test]
fn every_text_has_a_german_translation() {
    let german: BTreeSet<String> = ssl_core::i18n::german_keys().cloned().collect();
    let missing: Vec<String> = used_texts()
        .into_iter()
        .filter(|t| !german.contains(t))
        .collect();
    assert!(missing.is_empty(), "missing German for: {missing:#?}");
}

#[test]
fn no_unused_translations() {
    let used = used_texts();
    let unused: Vec<&String> = ssl_core::i18n::german_keys()
        .filter(|k| !used.contains(*k))
        .collect();
    assert!(unused.is_empty(), "unused German entries: {unused:#?}");
}
