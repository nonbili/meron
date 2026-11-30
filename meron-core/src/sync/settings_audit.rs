//! Audit the source declarations that supply keys to the free-form prefs APIs.
//! User-supplied MCP names and backup keys are dynamic and use the default.
use std::{collections::BTreeMap, fs, path::Path};

use regex::Regex;

use super::{SettingLabel, settings::explicit_setting_label};

fn matches<'a>(pattern: &str, source: &'a str) -> Vec<&'a str> {
    Regex::new(pattern)
        .unwrap()
        .captures_iter(source)
        .map(|capture| capture.get(1).unwrap().as_str())
        .collect()
}

fn sources(root: &Path, extensions: &[&str]) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            if !matches!(name, "generated" | "tests" | "testdata" | "migrations") {
                files.extend(sources(&path, extensions));
            }
        } else if extensions.contains(&path.extension().unwrap_or_default().to_str().unwrap())
            && !name.contains(".test.")
            && !name.ends_with("_tests.rs")
            && name != "tests.rs"
        {
            let mut source = fs::read_to_string(&path).unwrap();
            // Tests embedded at the end of a Rust module use arbitrary fixture keys.
            if let Some(index) = source.find("#[cfg(test)]\nmod ") {
                if source[index..].contains(" {")
                    && source[index..]
                        .lines()
                        .nth(1)
                        .is_some_and(|l| l.ends_with('{'))
                {
                    source.truncate(index);
                }
            }
            files.push((path.display().to_string(), source));
        }
    }
    files
}

fn rust_keys(source: &str) -> Vec<&str> {
    let mut keys = matches(r#"\bsetting_(?:get|set)\(\s*[^,]+,\s*"([^"]+)""#, source);
    // Constant declarations used for individual prefs and for settings_get arrays.
    keys.extend(matches(
        r#"\bconst\s+(?:[A-Z_]*(?:SETTING_KEY|SETTINGS_KEY)|RULES_KEY|REMOTE_IMAGE_SENDERS_KEY|REPARSE_MARK|REFETCH_MARK|MARK)\s*:\s*&str\s*=\s*"([a-z][a-z0-9_:]*)""#,
        source,
    ));
    for array in matches(r"\bsettings_get\(\s*[^,]+,\s*&\[([^\]]+)\]", source) {
        keys.extend(matches(r#""([a-z][a-z0-9_:]*)""#, array));
    }
    keys
}

fn desktop_keys(source: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    for map in matches(r"(?s)\bconst DB_KEY = \{(.*?)\n\}", source) {
        keys.extend(matches(r":\s*'([^']+)'", map));
    }
    keys.extend(matches(r"\bpersistedField\(\s*[^,]+,\s*'([^']+)'", source));
    keys.extend(matches(r"\bpersistNav\(\s*'([^']+)'", source));
    keys.extend(matches(
        r"['\x22]app\.prefsSet['\x22]\s*,\s*\{\s*key:\s*['\x22]([^'\x22]+)",
        source,
    ));
    for array in matches(
        r"['\x22]app\.prefsGet['\x22]\s*,\s*\{\s*keys:\s*\[([^\]]+)\]",
        source,
    ) {
        keys.extend(matches(r"['\x22]([^'\x22]+)['\x22]", array));
    }
    // Contact notes pass an address-derived key through the desktop bridge.
    if source.contains("contacts.noteSet") {
        keys.extend(matches(r"`([a-z_]+:)\$\{", source));
    }
    keys
}

fn mobile_keys<'a>(source: &'a str, constants: &BTreeMap<&str, &str>) -> Vec<String> {
    let registry_entry =
        Regex::new(r#"MobileSetting\(\s*PrefStore\.(App|Kanban),\s*("[^"]+"|\w+)\s*,"#).unwrap();
    let mut keys = registry_entry
        .captures_iter(source)
        .map(|entry| {
            let store = entry[1].to_ascii_lowercase();
            let key = entry[2]
                .strip_prefix('"')
                .and_then(|literal| literal.strip_suffix('"'))
                .unwrap_or_else(|| constants[&entry[2]]);
            format!("mobile.{store}.{key}")
        })
        .collect::<Vec<_>>();
    keys.extend(
        matches(
            r#"\b(?:getPrefs|setPref|AppPrefsSetParams)\(\s*"([a-z][a-z0-9_:]*)"#,
            source,
        )
        .into_iter()
        .map(str::to_owned),
    );
    for array in matches(r"AppPrefsGetParams\(listOf\(([^)]+)\)", source) {
        for key in array
            .split(',')
            .map(str::trim)
            // ContactsUiState.getPrefs forwards its argument. The callers of
            // that wrapper are audited by the pattern immediately above.
            .filter(|key| !matches!(*key, "" | "key"))
        {
            keys.push(
                constants
                    .get(key)
                    .copied()
                    .unwrap_or(key.trim_matches('"'))
                    .to_owned(),
            );
        }
    }
    keys.extend(
        matches(r#"\bconst val \w+_SETTING_KEY\s*=\s*"([^"]+)""#, source)
            .into_iter()
            .map(str::to_owned),
    );
    for body in matches(
        r#"(?s)"app\.prefsSet",\s*buildJsonObject\s*\{(.*?)\}"#,
        source,
    ) {
        keys.extend(
            matches(r#"put\("key",\s*"([^"]+)""#, body)
                .into_iter()
                .map(str::to_owned),
        );
    }
    keys
}

#[test]
fn settings_used_in_core_desktop_and_mobile_have_explicit_labels() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut missing = Vec::new();
    let mut check = |path: &str, key: &str| {
        if explicit_setting_label(key).is_none() {
            missing.push(format!("{key} in {path}"));
        }
    };

    for (path, source) in sources(&root.join("meron-core/src"), &["rs"]) {
        if path.ends_with("settings_audit.rs") {
            continue;
        }
        for key in rust_keys(&source) {
            check(&path, key);
        }
    }
    for (path, source) in sources(&root.join("desktop/frontend/src"), &["ts", "tsx"]) {
        for key in desktop_keys(&source) {
            check(&path, key);
        }
    }
    let mobile = [
        "mobile/ui/src/commonMain",
        "mobile/ui/src/androidMain",
        "mobile/ui/src/iosMain",
        "mobile/shared/src/commonMain",
        "mobile/android/src/main",
    ]
    .iter()
    .flat_map(|path| sources(&root.join(path), &["kt"]))
    .collect::<Vec<_>>();
    let declaration = Regex::new(r#"\bconst val (\w+)\s*=\s*"([^"\n]+)""#).unwrap();
    let constants = mobile
        .iter()
        .flat_map(|(_, source)| declaration.captures_iter(source))
        .map(|capture| {
            (
                capture.get(1).unwrap().as_str(),
                capture.get(2).unwrap().as_str(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    for (path, source) in &mobile {
        for key in mobile_keys(source, &constants) {
            check(path, &key);
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "Unlabelled settings:\n{}",
        missing.join("\n")
    );
    assert_eq!(
        super::setting_label("new_unclassified_key"),
        SettingLabel::Local
    );
}
