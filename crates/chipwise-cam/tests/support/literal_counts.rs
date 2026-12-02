use std::{
    collections::{BTreeMap, BTreeSet},
    str::Chars,
};

// Walk string tokens, skipping comments and characters so quoted documentation,
// JSON inside raw strings, and escaped quotes cannot create allowances.
pub fn literal_counts(source: &str, watched: &BTreeSet<&str>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        let value = match c {
            '/' if chars.as_str().starts_with('/') => {
                chars.by_ref().find(|&c| c == '\n');
                continue;
            }
            '/' if chars.as_str().starts_with('*') => {
                chars.next();
                let mut depth = 1;
                while depth > 0 {
                    match chars.next().expect("unterminated block comment") {
                        '/' if chars.as_str().starts_with('*') => {
                            chars.next();
                            depth += 1;
                        }
                        '*' if chars.as_str().starts_with('/') => {
                            chars.next();
                            depth -= 1;
                        }
                        _ => {}
                    }
                }
                continue;
            }
            '\'' => {
                // Only quote characters inside a character literal can open a
                // spurious string. A lone apostrophe also introduces lifetimes.
                for quote in ["\"'", "\\\"'"] {
                    if let Some(rest) = chars.as_str().strip_prefix(quote) {
                        chars = rest.chars();
                        break;
                    }
                }
                continue;
            }
            'r' => {
                let rest = chars.as_str();
                let opener = rest.trim_start_matches('#');
                let Some(body) = opener.strip_prefix('"') else {
                    continue;
                };
                let hashes = &rest[..rest.len() - opener.len()];
                let (value, rest) = body.split_once(&format!("\"{hashes}")).unwrap();
                chars = rest.chars();
                value.to_owned()
            }
            '"' => cooked_string(&mut chars),
            _ => continue,
        };
        if watched.contains(value.as_str()) {
            *counts.entry(value).or_default() += 1;
        }
    }
    counts
}

fn cooked_string(chars: &mut Chars<'_>) -> String {
    let mut value = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return value,
            '\\' => match chars.next().unwrap() {
                'x' => {
                    let hex: String = chars.take(2).collect();
                    value.push(u8::from_str_radix(&hex, 16).unwrap() as char);
                }
                'u' => {
                    assert_eq!(chars.next(), Some('{'));
                    let hex: String = chars
                        .take_while(|&c| c != '}')
                        .filter(|&c| c != '_')
                        .collect();
                    value.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                }
                '\n' => {
                    *chars = chars
                        .as_str()
                        .trim_start_matches([' ', '\t', '\r', '\n'])
                        .chars()
                }
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                '0' => value.push('\0'),
                escaped => value.push(escaped),
            },
            other => value.push(other),
        }
    }
    panic!("unterminated string");
}

pub fn check_allowlist(actual: &BTreeMap<String, usize>, allowed: &BTreeMap<String, usize>) {
    let mut errors = Vec::new();
    for key in actual.keys().chain(allowed.keys()).collect::<BTreeSet<_>>() {
        let count = actual.get(key).copied().unwrap_or_default();
        let allowance = allowed.get(key).copied().unwrap_or_default();
        if count < allowance {
            errors.push(format!(
                "{key}: {count} < {allowance}; shrink the allowlist"
            ));
        } else if count > allowance {
            errors.push(format!("{key}: {count} > {allowance} allowed"));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
