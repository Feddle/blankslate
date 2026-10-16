//! Invariant 2 (docs/invariants.md): OS-specific code lives only in `crates/core/src/platform/`.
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

/// Scans `root/crates` and `root/app/src-tauri`, skipping the platform module and this scanner.
fn scan(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("app/src-tauri"), &mut files);
    let platform = root.join("crates/core/src/platform");
    let scanner = root.join("crates/core/tests/cfg_guard.rs");
    files.sort();
    files
        .iter()
        .filter(|f| !f.starts_with(&platform) && **f != scanner)
        .flat_map(|f| {
            let source = fs::read_to_string(f).unwrap_or_default();
            let relative = f.strip_prefix(root).unwrap_or(f);
            violations_in(relative, &source)
        })
        .collect()
}

fn workspace_root() -> PathBuf {
    // Read at run time: env!() would bake in the path of whichever worktree first built this binary, and the
    // shared target dir lets cargo reuse that binary in another worktree.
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
        Self(root)
    }
    fn write(&self, relative: &str, contents: &str) {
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
