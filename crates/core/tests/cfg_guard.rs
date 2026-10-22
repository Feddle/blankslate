//! Invariant 2 (docs/invariants.md): OS-specific code lives only in `crates/core/src/platform/` and the
//! helper's `crates/helper/src/raw/`. The same scanner enforces where `unsafe` may appear: only in
//! `crates/helper/src/raw/linux.rs`, with every crate on the workspace lint `unsafe_code = "deny"`.
//!
//! `scan` flags target-dependent `cfg` in Rust sources outside that module. Comments and string literals
//! are blanked first (so docs and messages may mention the rule), and whitespace is ignored, so
//! `cfg( target_os = "x" )` and `cfg!(target_os="x")` both match. This file is the scanner and is skipped
//! by name; raw strings are not understood, so do not put cfg text in one.

use std::fs;
use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &[
    "target_os",
    "target_family",
    "cfg(unix",
    "cfg(windows",
    "cfg!(unix",
    "cfg!(windows",
    "all(unix",
    "all(windows",
    "any(unix",
    "any(windows",
    "not(unix",
    "not(windows",
];

/// Replaces comments and string/char literal contents with spaces, keeping newlines.
fn blank(source: &str) -> String {
    #[derive(PartialEq)]
    enum State {
        Code,
        Line,
        Block(u32),
        Str,
    }
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut state = State::Code;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let keep_newline = |c: char| if c == '\n' { '\n' } else { ' ' };
        match state {
            State::Code => match (c, next) {
                ('/', Some('/')) => {
                    state = State::Line;
                    out.push_str("  ");
                    i += 1;
                }
                ('/', Some('*')) => {
                    state = State::Block(1);
                    out.push_str("  ");
                    i += 1;
                }
                ('"', _) => {
                    state = State::Str;
                    out.push(' ');
                }
                ('\'', Some('\\')) => {
                    // Escaped char literal such as '\'' or '\u{22}': blank through the closing quote.
                    let end = (i + 3..chars.len())
                        .find(|&j| chars[j] == '\'')
                        .unwrap_or(chars.len() - 1);
                    out.extend(std::iter::repeat_n(' ', end - i + 1));
                    i = end;
                }
                ('\'', Some(_)) if chars.get(i + 2) == Some(&'\'') => {
                    // Plain char literal such as '"'; a lifetime like 'a has no closing quote there.
                    out.push_str("   ");
                    i += 2;
                }
                _ => out.push(c),
            },
            State::Line => {
                if c == '\n' {
                    state = State::Code;
                }
                out.push(keep_newline(c));
            }
            State::Block(depth) => match (c, next) {
                ('/', Some('*')) => {
                    state = State::Block(depth + 1);
                    out.push_str("  ");
                    i += 1;
                }
                ('*', Some('/')) => {
                    state = if depth == 1 {
                        State::Code
                    } else {
                        State::Block(depth - 1)
                    };
                    out.push_str("  ");
                    i += 1;
                }
                _ => out.push(keep_newline(c)),
            },
            State::Str => match (c, next) {
                ('\\', Some(n)) => {
                    out.push(' ');
                    out.push(keep_newline(n));
                    i += 1;
                }
                ('"', _) => {
                    state = State::Code;
                    out.push(' ');
                }
                _ => out.push(keep_newline(c)),
            },
        }
        i += 1;
    }
    out
}

/// Returns `path:line: text` for every offending line in `source`.
fn violations_in(path: &Path, source: &str) -> Vec<String> {
    let blanked = blank(source);
    let original: Vec<&str> = source.lines().collect();
    blanked
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let squashed: String = line.chars().filter(|c| !c.is_whitespace()).collect();
            FORBIDDEN.iter().any(|pattern| squashed.contains(pattern))
        })
        .map(|(n, _)| {
            format!(
                "{}:{}: {}",
                path.display(),
                n + 1,
                original.get(n).map_or("", |l| l.trim())
            )
        })
        .collect()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some("target" | "node_modules")
            ) {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The only directories allowed OS-specific `cfg`, as exact paths below the workspace root.
const OS_DIRS: &[&str] = &["crates/core/src/platform", "crates/helper/src/raw"];
/// The only file allowed `unsafe`.
const UNSAFE_FILE: &str = "crates/helper/src/raw/linux.rs";

fn all_rust_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("app/src-tauri"), &mut files);
    files.sort();
    files
}

/// Scans `root/crates` and `root/app/src-tauri`, skipping the OS directories and this scanner.
fn scan(root: &Path) -> Vec<String> {
    let files = all_rust_files(root);
    let os_dirs: Vec<PathBuf> = OS_DIRS.iter().map(|d| root.join(d)).collect();
    let scanner = root.join("crates/core/tests/cfg_guard.rs");
    files
        .iter()
        .filter(|f| !os_dirs.iter().any(|d| f.starts_with(d)) && **f != scanner)
        .flat_map(|f| {
            let source = fs::read_to_string(f).unwrap_or_default();
            let relative = f.strip_prefix(root).unwrap_or(f);
            violations_in(relative, &source)
        })
        .collect()
}

/// Returns `path:line: text` for every use of `unsafe`, and every `allow`/`expect`/`warn` of the
/// `unsafe_code` lint (also inside `cfg_attr`), in `source`. Comments and strings are blanked first.
fn unsafe_violations_in(path: &Path, source: &str) -> Vec<String> {
    let blanked = blank(source);
    let original: Vec<&str> = source.lines().collect();
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut lines = Vec::new();
    for (n, line) in blanked.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let word = "unsafe".chars().collect::<Vec<_>>();
        let found = (0..chars.len()).any(|i| {
            chars[i..].starts_with(&word)
                && (i == 0 || !is_ident(chars[i - 1]))
                && chars.get(i + word.len()).is_none_or(|c| !is_ident(*c))
        });
        if found {
            lines.push(n);
        }
    }
    // The lint can sit in an attribute that spans lines, so look at the squashed attribute text.
    let squashed: Vec<(char, usize)> = blanked
        .lines()
        .enumerate()
        .flat_map(|(n, l)| l.chars().filter(|c| !c.is_whitespace()).map(move |c| (c, n)))
        .collect();
    let text: String = squashed.iter().map(|(c, _)| *c).collect();
    let mut from = 0;
    while let Some(at) = text[from..].find("unsafe_code") {
        let idx = from + at;
        let attr_start = text[..idx].rfind("#[").max(text[..idx].rfind("#![")).unwrap_or(0);
        let before = &text[attr_start..idx];
        if ["allow(", "expect(", "warn("].iter().any(|w| before.contains(w)) {
            let chars_before = text[..idx].chars().count();
            lines.push(squashed[chars_before].1);
        }
        from = idx + "unsafe_code".len();
    }
    lines.sort_unstable();
    lines.dedup();
    lines
        .into_iter()
        .map(|n| {
            format!(
                "{}:{}: {}",
                path.display(),
                n + 1,
                original.get(n).map_or("", |l| l.trim())
            )
        })
        .collect()
}

/// `unsafe` outside `UNSAFE_FILE`, in every crate's sources (this scanner excepted).
fn scan_unsafe(root: &Path) -> Vec<String> {
    let allowed = root.join(UNSAFE_FILE);
    let scanner = root.join("crates/core/tests/cfg_guard.rs");
    all_rust_files(root)
        .iter()
        .filter(|f| **f != allowed && **f != scanner)
        .flat_map(|f| {
            let source = fs::read_to_string(f).unwrap_or_default();
            let relative = f.strip_prefix(root).unwrap_or(f);
            unsafe_violations_in(relative, &source)
        })
        .collect()
}

/// Every member manifest must opt into the workspace lints and must not set lints of its own; no manifest
/// may mention `unsafe_code`, and the workspace root must deny it.
fn scan_manifests(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut manifests = vec![root.join("app/src-tauri/Cargo.toml")];
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        manifests.extend(
            entries
                .flatten()
                .map(|e| e.path().join("Cargo.toml"))
                .filter(|p| p.exists()),
        );
    }
    manifests.sort();
    for manifest in manifests {
        let text = fs::read_to_string(&manifest).unwrap_or_default();
        let name = manifest.strip_prefix(root).unwrap_or(&manifest).display().to_string();
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .collect();
        let opted_in = lines
            .iter()
            .position(|l| *l == "[lints]")
            .and_then(|i| lines.get(i + 1))
            .is_some_and(|l| l.replace(' ', "") == "workspace=true");
        if !opted_in {
            found.push(format!("{name}: must contain [lints] workspace = true"));
        }
        if lines
            .iter()
            .any(|l| l.starts_with("[lints.") || l.starts_with("[lints.rust"))
        {
            found.push(format!("{name}: crate-level [lints.*] tables are not allowed"));
        }
        if text.contains("unsafe_code") {
            found.push(format!("{name}: mentions unsafe_code"));
        }
    }
    let root_manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    if !root_manifest
        .lines()
        .any(|l| l.replace(' ', "") == "unsafe_code=\"deny\"")
    {
        found.push("Cargo.toml: [workspace.lints.rust] must set unsafe_code = \"deny\"".into());
    }
    found
}

fn workspace_root() -> PathBuf {
    // Read at run time: env!() would bake in the path of whichever worktree first built this binary, and a
    // target dir shared between checkouts (ad-hoc runs) lets cargo reuse that binary in another worktree.
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR for tests");
    Path::new(&manifest_dir)
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

struct TempTree(PathBuf);

impl TempTree {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("blankslate-cfg-guard-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("crates/core/src/platform")).unwrap();
        fs::create_dir_all(root.join("crates/cli/src")).unwrap();
        fs::create_dir_all(root.join("crates/helper/src/raw")).unwrap();
        fs::create_dir_all(root.join("crates/core/src/raw")).unwrap();
        Self(root)
    }
    fn write(&self, relative: &str, contents: &str) {
        if let Some(parent) = Path::new(relative).parent() {
            fs::create_dir_all(self.0.join(parent)).unwrap();
        }
        fs::write(self.0.join(relative), contents).unwrap();
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_workspace_has_no_os_specific_cfg_outside_the_platform_module() {
    let found = scan(&workspace_root());
    assert!(
        found.is_empty(),
        "OS-specific cfg outside core::platform (invariant 2):\n{}",
        found.join("\n")
    );
}

#[test]
fn a_cfg_outside_the_platform_module_is_reported() {
    let tree = TempTree::new("red");
    for (i, line) in [
        "#[cfg(target_os = \"linux\")]",
        "#[cfg(target_os=\"linux\")]",
        "#[cfg( target_os = \"linux\" )]",
        "if cfg!(target_os = \"linux\") {}",
        "#[cfg_attr(target_os = \"linux\", allow(dead_code))]",
        "#[cfg(target_family = \"unix\")]",
        "#[cfg(unix)]",
        "#[cfg(all(unix, test))]",
        "#[cfg(not(windows))]",
    ]
    .iter()
    .enumerate()
    {
        tree.write("crates/cli/src/main.rs", &format!("{line}\nfn main() {{}}\n"));
        let found = scan(&tree.0);
        assert_eq!(found.len(), 1, "case {i} not caught: {line}");
        assert!(found[0].starts_with("crates/cli/src/main.rs:1:"), "{}", found[0]);
    }
}

#[test]
fn the_platform_module_may_use_cfg() {
    let tree = TempTree::new("green-platform");
    tree.write(
        "crates/core/src/platform/linux.rs",
        "#[cfg(target_os = \"linux\")]\nfn x() {}\n",
    );
    let found = scan(&tree.0);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn comments_and_strings_may_mention_the_rule() {
    let tree = TempTree::new("green-text");
    tree.write(
        "crates/cli/src/main.rs",
        "//! Never write cfg(target_os) here.\n/// target_os is banned\n/* cfg(unix)\n   nested /* cfg(windows) */ */\nfn main() {\n    println!(\"cfg(target_os) \\\" cfg(unix)\");\n}\n",
    );
    assert!(scan(&tree.0).is_empty(), "{:?}", scan(&tree.0));
}

#[test]
fn a_char_literal_quote_does_not_hide_a_later_violation() {
    let tree = TempTree::new("red-char");
    tree.write(
        "crates/cli/src/main.rs",
        "fn main() {\n    let _ = ('\"', '\\'', '\\\\', 'a');\n}\n#[cfg(target_os = \"linux\")]\nfn x() {}\n",
    );
    let found = scan(&tree.0);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("main.rs:4:"), "{}", found[0]);
}

#[test]
fn a_cfg_in_a_gen_directory_of_a_crate_is_reported() {
    let tree = TempTree::new("red-gen");
    fs::create_dir_all(tree.0.join("crates/cli/src/gen")).unwrap();
    tree.write("crates/cli/src/gen/mod.rs", "#[cfg(unix)]\nfn x() {}\n");
    assert_eq!(scan(&tree.0).len(), 1);
}

#[test]
fn the_helper_raw_module_may_use_cfg_but_not_any_directory_named_raw() {
    let tree = TempTree::new("raw-cfg");
    tree.write(
        "crates/helper/src/raw/mod.rs",
        "#[cfg(target_os = \"linux\")]\nfn x() {}\n",
    );
    assert!(scan(&tree.0).is_empty(), "{:?}", scan(&tree.0));
    tree.write("crates/core/src/raw/mod.rs", "#[cfg(unix)]\nfn x() {}\n");
    assert_eq!(scan(&tree.0).len(), 1);
    tree.write("crates/helper/src/engine.rs", "#[cfg(unix)]\nfn x() {}\n");
    assert_eq!(scan(&tree.0).len(), 2);
}

#[test]
fn the_workspace_confines_unsafe_to_the_one_linux_file() {
    let root = workspace_root();
    let found = scan_unsafe(&root);
    assert!(found.is_empty(), "unsafe outside {UNSAFE_FILE}:\n{}", found.join("\n"));
    let manifests = scan_manifests(&root);
    assert!(manifests.is_empty(), "{}", manifests.join("\n"));
}

#[test]
fn unsafe_in_the_one_linux_file_is_allowed() {
    let tree = TempTree::new("unsafe-green");
    tree.write(UNSAFE_FILE, "#![allow(unsafe_code)]\nfn f() { unsafe { g() } }\n");
    assert_eq!(scan_unsafe(&tree.0).len(), 0);
}

#[test]
fn unsafe_anywhere_else_is_reported_in_every_spelling() {
    let tree = TempTree::new("unsafe-red");
    for (i, source) in [
        "fn f() { unsafe { g() } }",
        "unsafe fn f() {}",
        "unsafe impl Send for X {}",
        "#![allow(unsafe_code)]",
        "#![ allow ( unsafe_code ) ]",
        "#![expect(unsafe_code)]",
        "#![warn(unsafe_code)]",
        "#[allow(dead_code, unsafe_code)]\nfn f() {}",
        "#![cfg_attr(test, allow(unsafe_code))]",
        "#[allow(\n    unsafe_code,\n)]\nfn f() {}",
        "extern \"C\" { fn g(); }\nfn f() { unsafe { g() } }",
    ]
    .iter()
    .enumerate()
    {
        for file in [
            "crates/cli/src/main.rs",
            "crates/helper/src/raw/mod.rs",
            "crates/core/src/platform/linux.rs",
        ] {
            tree.write(file, source);
            assert!(
                !scan_unsafe(&tree.0).is_empty(),
                "case {i} in {file} not caught: {source}"
            );
            tree.write(file, "fn main() {}\n");
        }
    }
}

#[test]
fn comments_strings_and_stricter_lints_may_mention_unsafe() {
    let tree = TempTree::new("unsafe-text");
    tree.write(
        "crates/cli/src/main.rs",
        "//! no unsafe here\n#![forbid(unsafe_code)]\n#![deny(unsafe_code)]\n/// unsafe { }\nfn main() { let _ = \"unsafe { }\"; let unsafe_count = 1; let _ = unsafe_count; }\n",
    );
    assert!(scan_unsafe(&tree.0).is_empty(), "{:?}", scan_unsafe(&tree.0));
}

#[test]
fn manifests_must_use_the_workspace_lints_and_not_mention_unsafe_code() {
    let tree = TempTree::new("manifests");
    tree.write("Cargo.toml", "[workspace.lints.rust]\nunsafe_code = \"deny\"\n");
    tree.write("app/src-tauri/Cargo.toml", "[lints]\nworkspace = true\n");
    tree.write(
        "crates/cli/Cargo.toml",
        "[package]\nname = \"x\"\n\n[lints]\nworkspace = true\n",
    );
    assert!(scan_manifests(&tree.0).is_empty(), "{:?}", scan_manifests(&tree.0));

    for (i, bad) in [
        "[package]\nname = \"x\"\n",
        "[lints]\nworkspace = true\n[lints.rust]\nunsafe_code = \"allow\"\n",
        "[lints.rust]\nunsafe_code = \"allow\"\n",
        "[lints]\nworkspace = false\n",
        "[lints]\nworkspace = true\n# unsafe_code\n",
    ]
    .iter()
    .enumerate()
    {
        tree.write("crates/cli/Cargo.toml", bad);
        assert!(!scan_manifests(&tree.0).is_empty(), "case {i} not caught");
    }

    tree.write("crates/cli/Cargo.toml", "[lints]\nworkspace = true\n");
    tree.write("Cargo.toml", "[workspace.lints.rust]\nunsafe_code = \"allow\"\n");
    assert!(
        !scan_manifests(&tree.0).is_empty(),
        "a root that no longer denies unsafe_code"
    );
}
