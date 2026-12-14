//! Interface translations. The English text is the key; German texts come
//! from `i18n/de.toml`, embedded at build time. Missing entries fall back
//! to English (a test makes sure none are missing).

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

pub const LANGUAGES: [&str; 2] = ["en", "de"];

static GERMAN_SOURCE: &str = include_str!("../i18n/de.toml");

static GERMAN: LazyLock<HashMap<String, String>> = LazyLock::new(|| parse_table(GERMAN_SOURCE));

static CURRENT: RwLock<&'static str> = RwLock::new("en");

/// Switch the interface language ("en" or "de"); unknown codes mean English.
pub fn set_language(code: &str) {
    let code = LANGUAGES.into_iter().find(|c| *c == code).unwrap_or("en");
    *CURRENT.write().unwrap() = code;
}

pub fn language() -> &'static str {
    *CURRENT.read().unwrap()
}

/// `text` in the current language.
pub fn tr(text: &str) -> String {
    if language() == "de"
        && let Some(translated) = GERMAN.get(text)
    {
        return translated.clone();
    }
    text.to_string()
}

/// Marks text that is translated later (with `tr`), e.g. in a table of
/// menu entries or as an undo label: lets the completeness test find it.
pub const fn tr_noop(text: &str) -> &str {
    text
}

/// `tr` with `{name}` placeholders filled in afterwards.
pub fn tr_args(text: &str, args: &[(&str, &str)]) -> String {
    let mut out = tr(text);
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// Every English key of the German table.
pub fn german_keys() -> impl Iterator<Item = &'static String> {
    GERMAN.keys()
}

/// The table format: `"English" = "Deutsch"` per line, `#` comments,
/// TOML basic-string escapes (`\"`, `\\`, `\n`, `\t`, `\u00e4`).
pub fn parse_table(source: &str) -> HashMap<String, String> {
    let mut table = HashMap::new();
    for (number, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parsed = (|| {
            let (key, rest) = parse_string(line)?;
            let rest = rest.trim_start().strip_prefix('=')?.trim_start();
            let (value, rest) = parse_string(rest)?;
            rest.trim().is_empty().then_some((key, value))
        })();
        match parsed {
            Some((key, value)) => {
                table.insert(key, value);
            }
            None => panic!("i18n table, line {}: cannot parse {line:?}", number + 1),
        }
    }
    table
}

fn parse_string(input: &str) -> Option<(String, &str)> {
    let mut chars = input.strip_prefix('"')?.char_indices();
    let mut out = String::new();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((out, &input[index + 2..])),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'u' => {
                    let hex: String = (0..4)
                        .filter_map(|_| chars.next().map(|(_, c)| c))
                        .collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_escapes() {
        let table = parse_table("# comment\n\"Say \\\"hi\\\"\" = \"Sag \\\"hallo\\\"\\n\"\n");
        assert_eq!(table["Say \"hi\""], "Sag \"hallo\"\n");
    }
}
