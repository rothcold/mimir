//! D4 content rules shared by the editor, the ZIP importer and the Git pre-receive hook.
use rothcold_noise_protocol::v1::KnowledgeRule as Rule;
use std::collections::HashMap;
use unicode_normalization::{UnicodeNormalization, is_nfc};

pub const MAX_FILE: usize = 512 * 1024;
pub const MAX_FILES: usize = 10_000;
pub const MAX_TREE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_SEGMENT: usize = 255;
pub const MAX_PATH: usize = 1024;
pub const MAX_DEPTH: usize = 16;
pub const MAX_MESSAGE: usize = 64 * 1024;

pub const MODE_FILE: &str = "100644";
pub const MODE_TREE: &str = "040000";

/// Strict UTF-8 text with an optional leading BOM and no control characters except TAB, LF, CR
/// and FF. Classified by content, never by file name.
pub fn text(bytes: &[u8]) -> Result<&str, Rule> {
    if bytes.len() > MAX_FILE {
        return Err(Rule::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Rule::Encoding)?;
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    if body
        .chars()
        .any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{e}'..='\u{1f}' | '\u{7f}'))
    {
        return Err(Rule::Binary);
    }
    Ok(text)
}

/// Tree entry modes: only regular non-executable files and directories.
pub fn mode(mode: &str) -> Result<(), Rule> {
    match mode {
        MODE_FILE | MODE_TREE | "40000" => Ok(()),
        "120000" => Err(Rule::Symlink),
        "160000" => Err(Rule::Submodule),
        _ => Err(Rule::Mode),
    }
}

/// One path segment (a file or directory name).
pub fn segment(name: &str) -> Result<(), Rule> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > MAX_SEGMENT
        || !is_nfc(name)
        || name.starts_with(' ')
        || name.ends_with(' ')
        || name.ends_with('.')
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '/' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
        || name
            .get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case(".git"))
        || reserved(name)
    {
        return Err(Rule::Path);
    }
    Ok(())
}

fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

/// A slash-separated relative path inside a library.
pub fn path(path: &str) -> Result<(), Rule> {
    if path.is_empty() || path.len() > MAX_PATH {
        return Err(Rule::Path);
    }
    let mut depth = 0;
    for name in path.split('/') {
        segment(name)?;
        depth += 1;
    }
    if depth > MAX_DEPTH {
        return Err(Rule::Path);
    }
    Ok(())
}

/// NFC plus Unicode lowercase: two names in one directory with the same key collide on
/// case-insensitive file systems.
pub fn fold(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).collect()
}

/// Rejects two names in the same directory that fold to the same key.
pub fn collisions<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<(), Rule> {
    let mut seen = HashMap::new();
    for name in names {
        if let Some(previous) = seen.insert(fold(name), name)
            && previous != name
        {
            return Err(Rule::CaseCollision);
        }
    }
    Ok(())
}

/// Checks every directory of a full file list for case-fold collisions, including the case
/// where a file and a directory fold to the same name.
pub fn tree_collisions<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<(), Rule> {
    let mut entries: HashMap<&str, HashMap<String, &str>> = HashMap::new();
    for path in paths {
        let mut parent = "";
        let mut end = 0;
        for name in path.split('/') {
            let key = fold(name);
            let children = entries.entry(parent).or_default();
            match children.get(&key) {
                Some(existing) if *existing != name => return Err(Rule::CaseCollision),
                Some(_) => (),
                None => {
                    children.insert(key, name);
                }
            }
            end += name.len();
            parent = &path[..end];
            end += 1;
        }
    }
    Ok(())
}

/// Commit messages are display text with a size limit.
pub fn message(message: &[u8]) -> Result<(), Rule> {
    if message.len() > MAX_MESSAGE {
        return Err(Rule::TooLarge);
    }
    Ok(())
}

pub fn rule_name(rule: Rule) -> &'static str {
    match rule {
        Rule::Binary => "binary content",
        Rule::Encoding => "not UTF-8",
        Rule::Mode => "file mode",
        Rule::Symlink => "symbolic link",
        Rule::Submodule => "submodule",
        Rule::Path => "path",
        Rule::CaseCollision => "case collision",
        Rule::Collision => "collision",
        Rule::TooLarge => "too large",
        Rule::EmptyDirectory => "empty directory",
        Rule::UnresolvedLink => "unresolved link",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_accepts_utf8_with_bom_and_layout_controls() {
        assert!(text("发布规范\r\n\tデプロイ\x0c".as_bytes()).is_ok());
        assert!(text("\u{feff}title\n".as_bytes()).is_ok());
        assert!(matches!(text(b"a\0b"), Err(Rule::Binary)));
        assert!(matches!(text(b"a\x1bb"), Err(Rule::Binary)));
        assert!(matches!(text(b"a\x7f"), Err(Rule::Binary)));
        assert!(matches!(text(b"\xff\xfe"), Err(Rule::Encoding)));
        assert!(matches!(text(b"\xc3"), Err(Rule::Encoding)));
        assert!(matches!(
            text(&vec![b'a'; MAX_FILE + 1]),
            Err(Rule::TooLarge)
        ));
        assert!(text(&vec![b'a'; MAX_FILE]).is_ok());
    }

    #[test]
    fn modes_allow_only_plain_files_and_directories() {
        assert!(mode("100644").is_ok());
        assert!(mode("040000").is_ok());
        assert!(matches!(mode("100755"), Err(Rule::Mode)));
        assert!(matches!(mode("120000"), Err(Rule::Symlink)));
        assert!(matches!(mode("160000"), Err(Rule::Submodule)));
    }

    #[test]
    fn paths_follow_the_portable_segment_rules() {
        for valid in [
            "README.md",
            "work/README.md",
            "发布/规范.md",
            "notes/.hidden",
            "a.b/c",
            "COM0.txt",
            "CONSOLE.md",
        ] {
            assert!(path(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "",
            "/abs",
            "a//b",
            "a/./b",
            "../x",
            "a/..",
            "trailing/",
            "back\\slash",
            "q?",
            "co:lon",
            " lead",
            "trail ",
            "dot.",
            ".git",
            ".GIT/config",
            ".gitmodules",
            ".gitattributes",
            "CON",
            "con.txt",
            "Lpt9.md",
            "nul",
            "ctl\u{1}",
            "e\u{301}.md",
        ] {
            assert!(matches!(path(invalid), Err(Rule::Path)), "{invalid:?}");
        }
        assert!(path(&"a".repeat(MAX_SEGMENT)).is_ok());
        assert!(path(&"a".repeat(MAX_SEGMENT + 1)).is_err());
        assert!(path(&vec!["d"; MAX_DEPTH].join("/")).is_ok());
        assert!(path(&vec!["d"; MAX_DEPTH + 1].join("/")).is_err());
        assert!(path(&vec!["a".repeat(200); 6].join("/")).is_err());
    }

    #[test]
    fn collisions_fold_case_and_normalization_per_directory() {
        assert!(collisions(["README.md", "readme.md"]).is_err());
        assert!(collisions(["Ä.md", "ä.md"]).is_err());
        assert!(collisions(["a.md", "b.md"]).is_ok());
        assert!(tree_collisions(["work/README.md", "archive/README.md"]).is_ok());
        assert!(tree_collisions(["work/README.md", "Work/notes.md"]).is_err());
        assert!(tree_collisions(["docs", "Docs/a.md"]).is_err());
        assert!(tree_collisions(["docs/a.md", "docs/b.md"]).is_ok());
    }
}
