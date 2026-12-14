use super::*;
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn catalogs_have_same_keys_and_placeholders() {
    CATALOGS.validate().unwrap();
}

/// Clés citées dans le code par `tr!("…")`.
fn used_keys() -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut keys = BTreeSet::new();
    let mut stack = vec![crates.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                if !p.ends_with("target") && !p.ends_with("target-tests") {
                    stack.push(p);
                }
            } else if p.extension().is_some_and(|e| e == "rs") && !p.starts_with(crates.join("i18n")) {
                let text = std::fs::read_to_string(&p).unwrap();
                // Les commentaires (exemples dans la doc) ne comptent pas.
                for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                    for (i, _) in line.match_indices("tr!(") {
                        if let Some(rest) = line[i + 4..].trim_start().strip_prefix('"') {
                            keys.insert(rest[..rest.find('"').unwrap()].to_owned());
                        }
                    }
                }
            }
        }
    }
    keys
}

#[test]
fn every_used_key_exists_and_every_key_is_used() {
    let en: BTreeSet<_> = CATALOGS.keys("en").collect();
    let used = used_keys();
    let missing: Vec<_> = used.iter().filter(|k| !en.contains(k.as_str())).collect();
    assert!(missing.is_empty(), "clés absentes de en.json : {missing:?}");
    let unused: Vec<_> = en.iter().filter(|k| !used.contains(**k)).collect();
    assert!(unused.is_empty(), "clés inutilisées : {unused:?}");
}

#[test]
fn resolve_like_lbm() {
    let r = |t| resolve(t).tag;
    assert_eq!(r("fr-CA"), "fr");
    assert_eq!(r("fr_FR.UTF-8"), "fr");
    assert_eq!(r("de_DE@euro"), "de");
    assert_eq!(r("pt-PT"), "pt-BR");
    assert_eq!(r("zh-Hant-TW"), "zh-CN");
    assert_eq!(r("zh"), "zh-CN");
    assert_eq!(r("ja-JP"), "ja");
    assert_eq!(r("ko"), "ko");
    assert_eq!(r("ru-RU"), "en");
    assert_eq!(r(""), "en");
}

#[test]
fn fill_named_parameters() {
    assert_eq!(fill("{a} × {b} px", &[("a", &3), ("b", &"4")]), "3 × 4 px");
}

#[test]
fn inserted_values_are_not_expanded_again() {
    let args: &[(&str, &dyn std::fmt::Display)] = &[("nom", &"Piste {n}"), ("n", &2)];
    assert_eq!(fill("{nom} — {n}", args), "Piste {n} — 2");
}
