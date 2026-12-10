//! Line-level three-way merge for conflict resolution (contract D11). The server finds the
//! conflict regions and applies the owner's choice for each; every change outside a region is
//! kept from whichever side made it. Clients never build a resolved file themselves.

use std::{collections::BTreeSet, ops::Range};

use similar::{MergeResolution, TextMerge};

use super::repo::{Edit, Oid, Repo, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Current,
    Candidate,
}

/// Zero-based, end-exclusive line ranges of one conflict region in each version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub base: Range<usize>,
    pub current: Range<usize>,
    pub candidate: Range<usize>,
}

/// The conflict regions, in file order. Changes that touch at a line boundary form one region.
pub fn regions(base: &str, current: &str, candidate: &str) -> Vec<Region> {
    TextMerge::from_lines(base, current, candidate)
        .conflicts()
        .map(|r| Region {
            base: r.base_range(),
            current: r.ours_range(),
            candidate: r.theirs_range(),
        })
        .collect()
}

/// The merged file with one choice per conflict region, in order. `None` when the number of
/// choices does not match the number of regions.
pub fn apply(base: &str, current: &str, candidate: &str, choices: &[Side]) -> Option<String> {
    let merge = TextMerge::from_lines(base, current, candidate);
    if merge.conflict_count() != choices.len() {
        return None;
    }
    let mut choices = choices.iter();
    let mut out = String::with_capacity(current.len().max(candidate.len()));
    for region in merge.regions() {
        let side = match region.resolution() {
            MergeResolution::Unchanged => None,
            MergeResolution::Theirs => Some(Side::Candidate),
            MergeResolution::Conflict => Some(*choices.next()?),
            // `Ours`, `Both` and any later kind of agreed change: the current side.
            _ => Some(Side::Current),
        };
        for index in match side {
            None => region.base_range(),
            Some(Side::Current) => region.ours_range(),
            Some(Side::Candidate) => region.theirs_range(),
        } {
            out.push_str(match side {
                None => merge.base_line(index)?,
                Some(Side::Current) => merge.ours_line(index)?,
                Some(Side::Candidate) => merge.theirs_line(index)?,
            });
        }
    }
    Some(out)
}

/// The tree to publish: `merged` (the server's three-way merge tree) with each conflicting
/// file replaced by its resolved text, or removed for `None`.
pub async fn tree(repo: &Repo, merged: &Oid, files: &[(String, Option<Vec<u8>>)]) -> Result<Oid> {
    let present: BTreeSet<String> = repo
        .files(merged.as_str())
        .await?
        .into_iter()
        .map(|f| f.path)
        .collect();
    let edits: Vec<Edit<'_>> = files
        .iter()
        .filter_map(|(path, bytes)| match bytes {
            Some(text) => Some(Edit::Write { path, text }),
            None if present.contains(path) => Some(Edit::Delete { path }),
            None => None,
        })
        .collect();
    Ok(repo
        .edit_tree(Some(merged.as_str()), &edits)
        .await?
        .unwrap_or_else(|| merged.clone()))
}

/// Whether `preview` is exactly the merge of `current` and `candidate` with `tree`: the commit
/// the owner reviewed is still the one that publishing would make.
pub async fn reviewed(
    repo: &Repo,
    preview: &Oid,
    current: &Oid,
    candidate: &Oid,
    tree: &Oid,
) -> Result<bool> {
    Ok(repo.is_commit(preview).await?
        && repo.parents(preview).await? == [current.clone(), candidate.clone()]
        && repo.tree_of(preview).await? == *tree)
}

#[cfg(test)]
mod tests {
    use super::{Side, apply, regions};

    fn numbered(changes: &[(usize, &str)]) -> String {
        (1..=18)
            .map(|n| {
                changes
                    .iter()
                    .find(|(line, _)| *line == n)
                    .map_or(format!("line {n}\n"), |(_, text)| format!("{text}\n"))
            })
            .collect()
    }

    /// Both sides change line 5; only the Agent changes line 10. Line 10 is not a conflict and
    /// must survive whichever side the owner picks for line 5.
    #[test]
    fn keeps_changes_outside_the_region() {
        let base = numbered(&[]);
        let current = numbered(&[(5, "owner 5")]);
        let candidate = numbered(&[(5, "agent 5"), (10, "agent 10")]);
        let found = regions(&base, &current, &candidate);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].base, 4..5);
        assert_eq!(found[0].current, 4..5);
        assert_eq!(found[0].candidate, 4..5);

        let kept = apply(&base, &current, &candidate, &[Side::Current]);
        assert_eq!(
            kept.as_deref(),
            Some(numbered(&[(5, "owner 5"), (10, "agent 10")]).as_str())
        );
        let taken = apply(&base, &current, &candidate, &[Side::Candidate]);
        assert_eq!(
            taken.as_deref(),
            Some(numbered(&[(5, "agent 5"), (10, "agent 10")]).as_str())
        );
    }

    #[test]
    fn rejects_a_wrong_number_of_choices() {
        let base = numbered(&[]);
        let current = numbered(&[(5, "owner 5")]);
        let candidate = numbered(&[(5, "agent 5")]);
        assert_eq!(apply(&base, &current, &candidate, &[]), None);
        assert_eq!(
            apply(
                &base,
                &current,
                &candidate,
                &[Side::Current, Side::Candidate]
            ),
            None
        );
    }

    #[test]
    fn adjacent_changes_form_one_region() {
        let base = numbered(&[]);
        let current = numbered(&[(5, "owner 5")]);
        let candidate = numbered(&[(6, "agent 6")]);
        let found = regions(&base, &current, &candidate);
        assert_eq!(found.len(), 1);
        let taken = apply(&base, &current, &candidate, &[Side::Candidate]);
        assert_eq!(taken.as_deref(), Some(numbered(&[(6, "agent 6")]).as_str()));
    }

    #[test]
    fn keeps_both_sides_when_nothing_conflicts() {
        let base = numbered(&[]);
        let current = numbered(&[(2, "owner 2")]);
        let candidate = numbered(&[(15, "agent 15")]);
        assert!(regions(&base, &current, &candidate).is_empty());
        assert_eq!(
            apply(&base, &current, &candidate, &[]).as_deref(),
            Some(numbered(&[(2, "owner 2"), (15, "agent 15")]).as_str())
        );
    }

    #[test]
    fn keeps_a_missing_final_newline() {
        let base = "a\nb\nc\nd\ne";
        let current = "a\nB\nc\nd\ne";
        let candidate = "a\nb\nc\nd\nE";
        assert!(regions(base, current, candidate).is_empty());
        assert_eq!(
            apply(base, current, candidate, &[]).as_deref(),
            Some("a\nB\nc\nd\nE")
        );
    }
}
