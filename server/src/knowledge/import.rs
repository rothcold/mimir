//! ZIP import preview (PRD 3.2): the same D4 rules as the Git hook, D12 import limits, and no
//! silent overwrite. Nothing is written until the user confirms the preview.
use super::content;
use rothcold_noise_protocol::v1::{KnowledgeImportAction as Action, KnowledgeRule as Rule};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{Cursor, Read},
};

pub const MAX_ARCHIVE: u64 = 32 * 1024 * 1024;
pub const MAX_EXPANDED: u64 = 64 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 5000;
pub const MAX_RATIO: u64 = 100;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The archive breaks an import limit; nothing is previewed.
    Limit,
    /// Not a readable ZIP archive.
    Invalid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub action: Action,
    pub rule: Option<Rule>,
}

#[derive(Debug)]
pub struct Preview {
    /// Text files that the confirmation adds, in path order.
    pub files: Vec<(String, Vec<u8>)>,
    pub entries: Vec<Entry>,
}

impl Preview {
    pub fn added(&self) -> u32 {
        self.files.len() as u32
    }

    pub fn skipped(&self) -> u32 {
        self.entries
            .iter()
            .filter(|e| e.action == Action::Skip)
            .count() as u32
    }
}

/// Builds the preview. `existing` holds every file path of the target's formal tree.
pub fn preview(archive: &[u8], existing: &BTreeSet<String>) -> Result<Preview, Error> {
    if archive.len() as u64 > MAX_ARCHIVE {
        return Err(Error::Limit);
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|_| Error::Invalid)?;
    if zip.len() > MAX_ENTRIES {
        return Err(Error::Limit);
    }
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    let mut texts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut directories = BTreeSet::new();
    let mut expanded = 0u64;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|_| Error::Invalid)?;
        let Ok(raw) = std::str::from_utf8(file.name_raw()).map(str::to_owned) else {
            let name = String::from_utf8_lossy(file.name_raw()).into_owned();
            entries.insert(
                name.clone(),
                Entry {
                    path: name,
                    action: Action::Skip,
                    rule: Some(Rule::Path),
                },
            );
            continue;
        };
        let name = raw.trim_end_matches('/').to_owned();
        let skip = |rule| Entry {
            path: name.clone(),
            action: Action::Skip,
            rule: Some(rule),
        };
        if name.is_empty() {
            continue;
        }
        if file.is_dir() {
            directories.insert(name);
            continue;
        }
        let size = file.size();
        expanded += size;
        if expanded > MAX_EXPANDED || size > MAX_RATIO * file.compressed_size().max(1) {
            return Err(Error::Limit);
        }
        let entry = if content::path(&name).is_err() || raw.contains('\\') {
            skip(Rule::Path)
        } else if file.is_symlink() {
            skip(Rule::Symlink)
        } else if file.encrypted() {
            skip(Rule::Binary)
        } else if size > content::MAX_FILE as u64 {
            skip(Rule::TooLarge)
        } else {
            // Executable bits are not imported: every file becomes mode 100644.
            let mut bytes = Vec::with_capacity(size as usize);
            (&mut file)
                .take(content::MAX_FILE as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Error::Invalid)?;
            match content::text(&bytes) {
                Err(rule) => skip(rule),
                Ok(_) if existing.contains(&name) => skip(Rule::Collision),
                Ok(_) => {
                    texts.insert(name.clone(), bytes);
                    Entry {
                        path: name.clone(),
                        action: Action::Add,
                        rule: None,
                    }
                }
            }
        };
        entries.insert(name, entry);
    }
    // A file and a directory, or two names that differ only in case or normalization,
    // cannot both be checked out on every client.
    let mut folded: HashMap<String, Vec<String>> = HashMap::new();
    for path in texts.keys().chain(existing.iter()) {
        let mut prefix = String::new();
        for (i, part) in path.split('/').enumerate() {
            if i > 0 {
                prefix.push('/');
            }
            prefix.push_str(part);
            let key = content::fold(&prefix);
            let names = folded.entry(key).or_default();
            if !names.contains(&prefix) {
                names.push(prefix.clone());
            }
        }
    }
    let colliding: BTreeSet<String> = folded
        .values()
        .filter(|names| names.len() > 1)
        .flatten()
        .cloned()
        .collect();
    let parents = |path: &str| -> bool {
        let mut prefix = String::new();
        path.split('/').any(|part| {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            colliding.contains(&prefix)
        })
    };
    let file_dirs = |path: &str, set: &BTreeMap<String, Vec<u8>>| {
        let prefix = format!("{path}/");
        set.range(prefix.clone()..)
            .next()
            .is_some_and(|(k, _)| k.starts_with(&prefix))
            || existing
                .range(prefix.clone()..)
                .next()
                .is_some_and(|k| k.starts_with(&prefix))
            || path_parents(path).any(|p| existing.contains(p) || set.contains_key(p))
    };
    let names: Vec<String> = texts.keys().cloned().collect();
    for name in names {
        let rule = if parents(&name) {
            Some(Rule::CaseCollision)
        } else if file_dirs(&name, &texts) {
            Some(Rule::Collision)
        } else {
            None
        };
        if let Some(rule) = rule {
            texts.remove(&name);
            entries.insert(
                name.clone(),
                Entry {
                    path: name,
                    action: Action::Skip,
                    rule: Some(rule),
                },
            );
        }
    }
    for directory in directories {
        let prefix = format!("{directory}/");
        if !entries.keys().any(|k| k.starts_with(&prefix)) && !entries.contains_key(&directory) {
            entries.insert(
                directory.clone(),
                Entry {
                    path: directory,
                    action: Action::Skip,
                    rule: Some(Rule::EmptyDirectory),
                },
            );
        }
    }
    let known: BTreeSet<&str> = texts
        .keys()
        .map(String::as_str)
        .chain(existing.iter().map(String::as_str))
        .collect();
    for (path, bytes) in &texts {
        if let Ok(text) = std::str::from_utf8(bytes)
            && links(text)
                .any(|target| resolve(path, target).is_none_or(|t| !known.contains(t.as_str())))
            && let Some(entry) = entries.get_mut(path)
        {
            entry.rule = Some(Rule::UnresolvedLink);
        }
    }
    Ok(Preview {
        files: texts.into_iter().collect(),
        entries: entries.into_values().collect(),
    })
}

fn path_parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(i, _)| &path[..i])
}

/// Relative Markdown link and image targets: `[text](target)`.
fn links(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("](").filter_map(move |(at, _)| {
        let rest = &text[at + 2..];
        let end = rest.find([')', ' ', '\n'])?;
        let target = rest[..end].trim_start_matches('<').trim_end_matches('>');
        let target = target.split(['#', '?']).next().unwrap_or("");
        (!target.is_empty() && !target.contains(':') && !target.starts_with('/')).then_some(target)
    })
}

fn resolve(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{CompressionMethod, write::SimpleFileOptions};

    fn archive(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut out = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in entries {
            if name.ends_with('/') {
                zip.add_directory(*name, options)?;
            } else {
                zip.start_file(*name, options)?;
                zip.write_all(bytes)?;
            }
        }
        zip.finish()?;
        Ok(out.into_inner())
    }

    fn rule(preview: &Preview, path: &str) -> Option<(Action, Option<Rule>)> {
        preview
            .entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| (e.action, e.rule))
    }

    #[test]
    fn preview_keeps_same_named_files_and_skips_binary_with_reasons()
    -> Result<(), Box<dyn std::error::Error>> {
        let bytes = archive(&[
            (
                "work/README.md",
                "见[归档](../archive/README.md)\n".as_bytes(),
            ),
            ("archive/README.md", b"old\n"),
            ("work/missing.md", b"see [x](nowhere.md)\n"),
            ("images/logo.png", b"\x89PNG\r\n\x1a\n\0\0\0"),
            ("empty/", b""),
            ("../escape.md", b"x\n"),
            ("CON.md", b"x\n"),
            ("existing.md", b"new\n"),
            ("Case.md", b"a\n"),
            ("case.md", b"b\n"),
        ])?;
        let existing = BTreeSet::from(["existing.md".to_owned()]);
        let preview = preview(&bytes, &existing).map_err(|e| format!("{e:?}"))?;
        assert_eq!(rule(&preview, "work/README.md"), Some((Action::Add, None)));
        assert_eq!(
            rule(&preview, "archive/README.md"),
            Some((Action::Add, None))
        );
        assert_eq!(
            rule(&preview, "work/missing.md"),
            Some((Action::Add, Some(Rule::UnresolvedLink)))
        );
        assert_eq!(
            rule(&preview, "images/logo.png"),
            Some((Action::Skip, Some(Rule::Encoding)))
        );
        assert_eq!(
            rule(&preview, "empty"),
            Some((Action::Skip, Some(Rule::EmptyDirectory)))
        );
        assert_eq!(
            rule(&preview, "../escape.md"),
            Some((Action::Skip, Some(Rule::Path)))
        );
        assert_eq!(
            rule(&preview, "CON.md"),
            Some((Action::Skip, Some(Rule::Path)))
        );
        assert_eq!(
            rule(&preview, "existing.md"),
            Some((Action::Skip, Some(Rule::Collision)))
        );
        assert_eq!(
            rule(&preview, "Case.md"),
            Some((Action::Skip, Some(Rule::CaseCollision)))
        );
        assert_eq!(
            rule(&preview, "case.md"),
            Some((Action::Skip, Some(Rule::CaseCollision)))
        );
        assert_eq!(
            preview
                .files
                .iter()
                .map(|(p, _)| p.as_str())
                .collect::<Vec<_>>(),
            ["archive/README.md", "work/README.md", "work/missing.md"]
        );
        assert_eq!((preview.added(), preview.skipped()), (3, 7));
        Ok(())
    }

    #[test]
    fn limits_and_invalid_archives_are_refused_whole() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            preview(b"not a zip", &BTreeSet::new()).err(),
            Some(Error::Invalid)
        );
        let many: Vec<(String, Vec<u8>)> = (0..=MAX_ENTRIES)
            .map(|i| (format!("f{i}.md"), b"x\n".to_vec()))
            .collect();
        let refs: Vec<(&str, &[u8])> = many
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        let exact = preview(&archive(&refs[..MAX_ENTRIES])?, &BTreeSet::new())
            .map_err(|error| format!("{error:?}"))?;
        assert_eq!(exact.added(), MAX_ENTRIES as u32);
        assert_eq!(
            preview(&archive(&refs)?, &BTreeSet::new()).err(),
            Some(Error::Limit)
        );
        // A highly compressible entry over the ratio limit.
        let mut out = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        zip.start_file(
            "bomb.md",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )?;
        zip.write_all(&vec![b'a'; 400 * 1024])?;
        zip.finish()?;
        assert_eq!(
            preview(&out.into_inner(), &BTreeSet::new()).err(),
            Some(Error::Limit)
        );
        Ok(())
    }

    fn stored_text_archive_with_size(target: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let empty: Vec<(String, Vec<u8>)> = (0..64)
            .map(|index| (format!("f{index:02}.txt"), Vec::new()))
            .collect();
        let empty_refs: Vec<(&str, &[u8])> = empty
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        let overhead = archive(&empty_refs)?.len();
        let payload = target
            .checked_sub(overhead)
            .ok_or("target below ZIP overhead")?;
        let each = payload / empty.len();
        let remainder = payload % empty.len();
        if each > content::MAX_FILE || (each == content::MAX_FILE && remainder > 0) {
            return Err("target requires files larger than the file limit".into());
        }
        let files: Vec<(String, Vec<u8>)> = empty
            .iter()
            .enumerate()
            .map(|(index, (name, _))| {
                let size = each + usize::from(index < remainder);
                (name.clone(), vec![b'x'; size])
            })
            .collect();
        let refs: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        archive(&refs)
    }

    fn deflated_ascii_archive_with_sizes(
        sizes: &[usize],
    ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut out = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(6));
        let mut pattern = vec![0u8; 8192];
        let mut state = 0x9e37_79b9_u32;
        for byte in &mut pattern {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *byte = b' ' + (state % 95) as u8;
        }
        for (index, size) in sizes.iter().enumerate() {
            zip.start_file(format!("f{index}.txt"), options)?;
            let mut remaining = *size;
            while remaining > 0 {
                let count = remaining.min(pattern.len());
                zip.write_all(&pattern[..count])?;
                remaining -= count;
            }
        }
        zip.finish()?;
        Ok(out.into_inner())
    }

    #[test]
    fn import_zip_archive_and_expansion_limits_accept_boundary_and_reject_plus_one()
    -> Result<(), Box<dyn std::error::Error>> {
        let exact_archive = stored_text_archive_with_size(MAX_ARCHIVE as usize)?;
        assert_eq!(exact_archive.len() as u64, MAX_ARCHIVE);
        let exact_preview =
            preview(&exact_archive, &BTreeSet::new()).map_err(|error| format!("{error:?}"))?;
        assert_eq!(exact_preview.files.len(), 64);
        assert_eq!(exact_preview.skipped(), 0);
        assert!(
            exact_preview
                .files
                .iter()
                .all(|(_, text)| text.len() <= content::MAX_FILE)
        );

        let over_archive = stored_text_archive_with_size(MAX_ARCHIVE as usize + 1)?;
        assert_eq!(over_archive.len() as u64, MAX_ARCHIVE + 1);
        assert_eq!(
            preview(&over_archive, &BTreeSet::new()).err(),
            Some(Error::Limit)
        );

        let at_expanded = deflated_ascii_archive_with_sizes(&vec![content::MAX_FILE; 128])?;
        assert!(at_expanded.len() as u64 <= MAX_ARCHIVE);
        let at_preview =
            preview(&at_expanded, &BTreeSet::new()).map_err(|error| format!("{error:?}"))?;
        assert_eq!(at_preview.files.len(), 128);
        assert_eq!(at_preview.skipped(), 0);
        assert!(
            at_preview
                .files
                .iter()
                .all(|(_, text)| text.len() == content::MAX_FILE)
        );

        let mut over_sizes = vec![content::MAX_FILE; 128];
        over_sizes.push(1);
        let over_expanded = deflated_ascii_archive_with_sizes(&over_sizes)?;
        assert_eq!(
            preview(&over_expanded, &BTreeSet::new()).err(),
            Some(Error::Limit)
        );
        Ok(())
    }

    #[test]
    fn accepts_exactly_one_hundred_to_one() -> Result<(), Box<dyn std::error::Error>> {
        // Measure the actual entry rather than assuming a specific Deflate encoding.
        for compressed in 8..=64 {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(
                "ratio.txt",
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )?;
            zip.write_all(&vec![b'a'; 100 * compressed])?;
            let bytes = zip.finish()?.into_inner();
            let mut archive = zip::ZipArchive::new(Cursor::new(&bytes))?;
            if archive.by_index(0)?.compressed_size() == compressed as u64 {
                let exact = preview(&bytes, &BTreeSet::new()).map_err(|e| format!("{e:?}"))?;
                assert_eq!(exact.added(), 1);
                return Ok(());
            }
        }
        Err("could not construct a 100:1 entry".into())
    }

    #[test]
    fn a_file_cannot_replace_an_existing_directory() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = archive(&[("docs", b"x\n"), ("notes/a.md/b.md", b"y\n")])?;
        let existing = BTreeSet::from(["docs/a.md".to_owned(), "notes/a.md".to_owned()]);
        let preview = preview(&bytes, &existing).map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            rule(&preview, "docs"),
            Some((Action::Skip, Some(Rule::Collision)))
        );
        assert_eq!(
            rule(&preview, "notes/a.md/b.md"),
            Some((Action::Skip, Some(Rule::Collision)))
        );
        assert!(preview.files.is_empty());
        Ok(())
    }
}
