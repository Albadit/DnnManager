//! The five layers, as rules that fail the build's tests (.docs/architecture.md): which crate may depend on which, and
//! what the window's crates may not reach for themselves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Every crate with the workspace crates it may use. A new crate, or a new dependency, is a decision made here.
const ALLOWED: &[(&str, &[&str])] = &[
    // Data.
    ("dnnm-domain", &[]),
    ("dnnm-infrastructure", &["dnnm-application", "dnnm-domain"]),
    // Process: the use cases, and the contracts the services keep.
    ("dnnm-application", &["dnnm-domain"]),
    // Services.
    ("dnnm-sql", SERVICE),
    ("dnnm-dnn", SERVICE),
    ("dnnm-system", SERVICE),
    ("dnnm-keepwarm", SERVICE),
    ("dnnm-logs", SERVICE),
    // SSMS and the editors open with a site's connection (sql), and only from a trusted place (system).
    ("dnnm-openwith", &["dnnm-domain", "dnnm-application", "dnnm-infrastructure", "dnnm-sql", "dnnm-system"]),
    ("dnnm-diagnostics", SERVICE),
    // Integration: the one place that sees them all.
    ("dnnm-remote", SERVICE),
    ("dnnm-wiring", ADAPTERS),
    // Interaction.
    // The theme and the density are settings; their types come from the application.
    ("dnnm-ui", &["dnnm-application"]),
    // An Administrator terminal starts only a shell the one trust check lets through (infrastructure).
    ("dnnm-terminal", &["dnnm-ui", "dnnm-infrastructure"]),
    ("dnnm-tray", &["dnnm-ui"]),
    ("dnnm-dialogs", &["dnnm-domain", "dnnm-application", "dnnm-wiring", "dnnm-terminal", "dnnm-ui"]),
    (
        "dnnmanager",
        &["dnnm-domain", "dnnm-application", "dnnm-wiring", "dnnm-dialogs", "dnnm-terminal", "dnnm-tray", "dnnm-ui"],
    ),
];
const SERVICE: &[&str] = &["dnnm-domain", "dnnm-application", "dnnm-infrastructure"];
const ADAPTERS: &[&str] = &[
    "dnnm-domain",
    "dnnm-application",
    "dnnm-infrastructure",
    "dnnm-sql",
    "dnnm-dnn",
    "dnnm-system",
    "dnnm-keepwarm",
    "dnnm-logs",
    "dnnm-openwith",
    "dnnm-diagnostics",
    "dnnm-remote",
];

/// Libraries that belong to the layers below the window.
const NOT_IN_THE_WINDOW: &[&str] = &["rusqlite", "tiberius", "ureq", "russh", "suppaftp", "windows", "windows-sys"];
/// Work the window asks a lower layer for, never does itself.
const NOT_IN_WINDOW_SOURCE: &[&str] = &["std::fs", "fs::", "Command::new", "rusqlite", "TcpStream"];

fn crates_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("crates/").to_path_buf()
}

/// Each crate's folder and the names under its `[dependencies]` and `[target.….dependencies]` - not the ones for tests
/// or the build.
fn crates() -> BTreeMap<String, (PathBuf, BTreeSet<String>)> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(crates_folder()).unwrap() {
        let folder = entry.unwrap().path();
        let Ok(manifest) = std::fs::read_to_string(folder.join("Cargo.toml")) else { continue };
        let (mut section, mut name, mut uses) = (String::new(), String::new(), BTreeSet::new());
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line.trim_matches(['[', ']']).to_string();
                // `[dependencies.name]`
                if let Some((_, dependency)) = section.split_once("dependencies.")
                    && !section.contains("dev-")
                    && !section.contains("build-")
                {
                    uses.insert(dependency.to_string());
                }
            } else if let Some((key, value)) = line.split_once('=')
                && !line.starts_with('#')
            {
                let key = key.trim().trim_end_matches(".workspace").trim_matches('"').to_string();
                if section == "package" && key == "name" {
                    name = value.trim().trim_matches('"').to_string();
                } else if section == "dependencies" || section.ends_with(".dependencies") {
                    uses.insert(key);
                }
            }
        }
        found.insert(name, (folder, uses));
    }
    found
}

/// Whether `line` has `word` as a name of its own: `Command::new`, not `ShortcutCommand::new`.
fn has_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(at, _)| !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
}

fn is_interaction(name: &str) -> bool {
    matches!(name, "dnnmanager" | "dnnm-dialogs" | "dnnm-ui")
}

fn sources(folder: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

#[test]
fn a_crate_depends_only_on_the_layers_it_may() {
    let allowed: BTreeMap<_, _> = ALLOWED.iter().copied().collect();
    let crates = crates();
    let mut wrong = Vec::new();
    for (name, (_, uses)) in &crates {
        let Some(may) = allowed.get(name.as_str()) else {
            wrong.push(format!("{name} has no layer yet - add it to ALLOWED"));
            continue;
        };
        for used in uses.iter().filter(|u| u.starts_with("dnnm") && !may.contains(&u.as_str())) {
            wrong.push(format!("{name} may not use {used}"));
        }
    }
    for name in allowed.keys().filter(|n| !crates.contains_key(**n)) {
        wrong.push(format!("{name} is in ALLOWED but not in crates/"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_windows_crates_use_no_library_of_a_lower_layer() {
    for (name, (_, uses)) in crates().iter().filter(|(name, _)| is_interaction(name)) {
        let wrong: Vec<_> = uses.iter().filter(|u| NOT_IN_THE_WINDOW.contains(&u.as_str())).collect();
        assert!(wrong.is_empty(), "{name} uses {wrong:?}");
    }
}

#[test]
fn the_windows_code_leaves_files_programs_and_databases_to_the_layers_below() {
    let mut wrong = Vec::new();
    for (_, (folder, _)) in crates().iter().filter(|(name, _)| is_interaction(name)) {
        let mut files = Vec::new();
        sources(&folder.join("src"), &mut files);
        assert!(!files.is_empty(), "no source in {}", folder.display());
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            // A file's tests are at its end; they may set up files of their own.
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            for (i, line) in code.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//")) {
                for word in NOT_IN_WINDOW_SOURCE.iter().filter(|w| has_word(line, w)) {
                    wrong.push(format!("{}:{}: {word}", file.display(), i + 1));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_word_is_found_only_on_its_own() {
    assert!(has_word("let c = Command::new(x);", "Command::new"));
    assert!(has_word("std::process::Command::new(x)", "Command::new"));
    assert!(!has_word("ShortcutCommand::new(x)", "Command::new"));
}
