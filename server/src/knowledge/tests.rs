use super::repo::{ChangeKind, Edit, Error, Identity, LineKind, Merge, Oid, Repo};
use rothcold_noise_protocol::v1::{KnowledgeConflictKind, KnowledgeRule as Rule};
use std::time::Duration;

type Test = Result<(), Box<dyn std::error::Error>>;

const USER: Identity<'static> = Identity {
    name: "synthetic-user",
    email: "",
};

fn fail(error: Error) -> Box<dyn std::error::Error> {
    format!("{error:?}").into()
}

async fn library() -> Result<(tempfile::TempDir, Repo), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let repo = Repo::at(dir.path().join("workspaces/a/knowledge/lib.git"));
    repo.init().await.map_err(fail)?;
    Ok((dir, repo))
}

async fn save(
    repo: &Repo,
    base: Option<&Oid>,
    edits: &[Edit<'_>],
) -> Result<Oid, Box<dyn std::error::Error>> {
    let commit = repo
        .commit(base, edits, &USER, "Save", 1_800_000_000)
        .await
        .map_err(fail)?
        .ok_or("no change")?;
    repo.update(super::repo::MAIN, &commit, base)
        .await
        .map_err(fail)?;
    Ok(commit)
}

#[tokio::test]
async fn empty_library_reports_no_head_and_init_is_idempotent() -> Test {
    let (_dir, repo) = library().await?;
    assert_eq!(repo.head().await.map_err(fail)?, None);
    repo.init().await.map_err(fail)?;
    assert_eq!(repo.head().await.map_err(fail)?, None);
    Ok(())
}

#[tokio::test]
async fn save_reads_lists_and_keeps_same_named_files_in_different_directories() -> Test {
    let (_dir, repo) = library().await?;
    let first = save(
        &repo,
        None,
        &[
            Edit::Write {
                path: "work/README.md",
                text: "发布规范\n".as_bytes(),
            },
            Edit::Write {
                path: "archive/README.md",
                text: b"old\n",
            },
        ],
    )
    .await?;
    assert_eq!(repo.head().await.map_err(fail)?, Some(first.clone()));
    let root = repo.entries(&first, "").await.map_err(fail)?;
    assert_eq!(
        root.iter()
            .map(|e| (e.name.as_str(), e.directory))
            .collect::<Vec<_>>(),
        [("archive", true), ("work", true)]
    );
    let work = repo.entries(&first, "work").await.map_err(fail)?;
    assert_eq!(work[0].name, "README.md");
    assert_eq!(work[0].size, Some("发布规范\n".len() as u64));
    let file = repo.file(&first, "work/README.md").await.map_err(fail)?;
    assert_eq!(
        repo.blob(&file.oid, 1024).await.map_err(fail)?,
        "发布规范\n".as_bytes()
    );
    assert_eq!(repo.file(&first, "work").await.err(), Some(Error::Missing));
    assert_eq!(
        repo.entries(&first, "work/README.md").await.err(),
        Some(Error::Missing)
    );
    Ok(())
}

#[tokio::test]
async fn stale_base_cannot_overwrite_a_newer_commit() -> Test {
    let (_dir, repo) = library().await?;
    let base = save(
        &repo,
        None,
        &[Edit::Write {
            path: "a.md",
            text: b"one\n",
        }],
    )
    .await?;
    let newer = save(
        &repo,
        Some(&base),
        &[Edit::Write {
            path: "a.md",
            text: b"two\n",
        }],
    )
    .await?;
    let stale = repo
        .commit(
            Some(&base),
            &[Edit::Write {
                path: "a.md",
                text: b"three\n",
            }],
            &USER,
            "Save",
            1,
        )
        .await
        .map_err(fail)?
        .ok_or("no change")?;
    assert_eq!(
        repo.update(super::repo::MAIN, &stale, Some(&base)).await,
        Err(Error::Conflict)
    );
    assert_eq!(repo.head().await.map_err(fail)?, Some(newer.clone()));
    // Repeating a completed update is idempotent.
    repo.update(super::repo::MAIN, &newer, Some(&base))
        .await
        .map_err(fail)?;
    Ok(())
}

#[tokio::test]
async fn unchanged_tree_creates_no_commit() -> Test {
    let (_dir, repo) = library().await?;
    let base = save(
        &repo,
        None,
        &[Edit::Write {
            path: "a.md",
            text: b"one\n",
        }],
    )
    .await?;
    let same = repo
        .commit(
            Some(&base),
            &[Edit::Write {
                path: "a.md",
                text: b"one\n",
            }],
            &USER,
            "Save",
            1,
        )
        .await
        .map_err(fail)?;
    assert_eq!(same, None);
    Ok(())
}

#[tokio::test]
async fn edits_enforce_content_path_and_collision_rules() -> Test {
    let (_dir, repo) = library().await?;
    let base = save(
        &repo,
        None,
        &[Edit::Write {
            path: "docs/a.md",
            text: b"a\n",
        }],
    )
    .await?;
    let attempt = |edits: Vec<Edit<'static>>| {
        let repo = &repo;
        let base = base.clone();
        async move { repo.commit(Some(&base), &edits, &USER, "Save", 1).await }
    };
    assert_eq!(
        attempt(vec![Edit::Write {
            path: "bin",
            text: b"\0\x01"
        }])
        .await,
        Err(Error::Rule(Rule::Binary, "bin".into()))
    );
    assert_eq!(
        attempt(vec![Edit::Write {
            path: ".gitmodules",
            text: b""
        }])
        .await,
        Err(Error::Rule(Rule::Path, ".gitmodules".into()))
    );
    assert_eq!(
        attempt(vec![Edit::Write {
            path: "../x",
            text: b""
        }])
        .await,
        Err(Error::Rule(Rule::Path, "../x".into()))
    );
    assert_eq!(
        attempt(vec![Edit::Write {
            path: "docs",
            text: b"x"
        }])
        .await,
        Err(Error::Rule(Rule::Collision, "docs".into()))
    );
    assert_eq!(
        attempt(vec![Edit::Write {
            path: "docs/a.md/b",
            text: b"x"
        }])
        .await,
        Err(Error::Rule(Rule::Collision, "docs/a.md/b".into()))
    );
    assert_eq!(
        attempt(vec![Edit::Write {
            path: "Docs/b.md",
            text: b"x"
        }])
        .await,
        Err(Error::Rule(Rule::CaseCollision, String::new()))
    );
    assert_eq!(
        attempt(vec![Edit::Delete { path: "missing.md" }]).await,
        Err(Error::Missing)
    );
    assert_eq!(
        attempt(vec![Edit::Move {
            from: "docs/a.md",
            to: "docs/a.md/x"
        }])
        .await,
        Err(Error::Rule(Rule::Path, "docs/a.md/x".into()))
    );
    assert_eq!(repo.head().await.map_err(fail)?, Some(base));
    Ok(())
}

#[tokio::test]
async fn move_and_delete_files_and_directories() -> Test {
    let (_dir, repo) = library().await?;
    let base = save(
        &repo,
        None,
        &[
            Edit::Write {
                path: "docs/a.md",
                text: b"a\n",
            },
            Edit::Write {
                path: "docs/sub/b.md",
                text: b"b\n",
            },
            Edit::Write {
                path: "c.md",
                text: b"c\n",
            },
        ],
    )
    .await?;
    let moved = save(
        &repo,
        Some(&base),
        &[
            Edit::Move {
                from: "docs",
                to: "notes",
            },
            Edit::Delete { path: "c.md" },
        ],
    )
    .await?;
    let files = repo.files(moved.as_str()).await.map_err(fail)?;
    assert_eq!(
        files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["notes/a.md", "notes/sub/b.md"]
    );
    let changes = repo.changes(&base, &moved).await.map_err(fail)?;
    assert!(
        changes
            .iter()
            .any(|c| c.kind == ChangeKind::Deleted && c.path == "c.md")
    );
    assert!(changes.iter().any(|c| c.kind == ChangeKind::Renamed
        && c.path == "notes/a.md"
        && c.previous.as_deref() == Some("docs/a.md")));
    assert_eq!(
        repo.commit(
            Some(&moved),
            &[Edit::Move {
                from: "notes/a.md",
                to: "notes/sub/b.md"
            }],
            &USER,
            "m",
            1
        )
        .await,
        Err(Error::Rule(Rule::Collision, "notes/sub/b.md".into()))
    );
    Ok(())
}

#[tokio::test]
async fn history_diff_and_ancestry() -> Test {
    let (_dir, repo) = library().await?;
    let one = save(
        &repo,
        None,
        &[Edit::Write {
            path: "a.md",
            text: b"1\n2\n3\n",
        }],
    )
    .await?;
    let two = save(
        &repo,
        Some(&one),
        &[
            Edit::Write {
                path: "a.md",
                text: b"1\nzwei\n3\n",
            },
            Edit::Write {
                path: "b.md",
                text: b"b\n",
            },
        ],
    )
    .await?;
    let log = repo.log(&two, None, 0, 10).await.map_err(fail)?;
    assert_eq!(
        log.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
        [two.clone(), one.clone()]
    );
    assert_eq!(log[0].parents, std::slice::from_ref(&one));
    assert_eq!(log[0].author, "synthetic-user");
    assert_eq!(log[0].message, "Save");
    assert_eq!(
        repo.log(&two, Some("b.md"), 0, 10)
            .await
            .map_err(fail)?
            .len(),
        1
    );
    assert_eq!(repo.log(&two, None, 1, 10).await.map_err(fail)?.len(), 1);
    let hunks = repo.diff(&one, &two, "a.md").await.map_err(fail)?;
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].base, (1, 3));
    assert!(hunks[0].lines.contains(&(LineKind::Removed, "2".into())));
    assert!(hunks[0].lines.contains(&(LineKind::Added, "zwei".into())));
    assert!(repo.is_ancestor(&one, &two).await.map_err(fail)?);
    assert!(!repo.is_ancestor(&two, &one).await.map_err(fail)?);
    Ok(())
}

#[tokio::test]
async fn grep_matches_cjk_and_requires_all_terms() -> Test {
    let (_dir, repo) = library().await?;
    let head = save(
        &repo,
        None,
        &[
            Edit::Write {
                path: "work/README.md",
                text: "准备发布\n回归测试清单\n".as_bytes(),
            },
            Edit::Write {
                path: "archive/README.md",
                text: "上次发布排查记录\nSTAGING\n".as_bytes(),
            },
            Edit::Write {
                path: "ja.md",
                text: "本番デプロイ\n".as_bytes(),
            },
        ],
    )
    .await?;
    let limit = Duration::from_secs(3);
    let mut paths: Vec<String> = repo
        .grep(&head, &["发布"], limit)
        .await
        .map_err(fail)?
        .into_iter()
        .map(|h| h.path)
        .collect();
    paths.sort();
    assert_eq!(paths, ["archive/README.md", "work/README.md"]);
    let both = repo
        .grep(&head, &["发布", "回归测试"], limit)
        .await
        .map_err(fail)?;
    assert!(both.iter().all(|h| h.path == "work/README.md"));
    assert!(!both.is_empty());
    let staging = repo.grep(&head, &["staging"], limit).await.map_err(fail)?;
    assert_eq!(
        (staging[0].path.as_str(), staging[0].line),
        ("archive/README.md", 2)
    );
    assert_eq!(
        repo.grep(&head, &["デプロイ"], limit).await.map_err(fail)?[0].path,
        "ja.md"
    );
    assert!(
        repo.grep(&head, &["不存在"], limit)
            .await
            .map_err(fail)?
            .is_empty()
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn grep_returns_limit_when_git_blocks_for_three_seconds() -> Test {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use tokio::time::{Instant, timeout};

    let (_dir, repo) = library().await?;
    let path = "search.md";
    let head = save(
        &repo,
        None,
        &[Edit::Write {
            path,
            text: b"synthetic needle\n",
        }],
    )
    .await?;
    let budget = Duration::from_secs(3);
    let terms = ["needle"];
    assert_eq!(
        repo.grep(&head, &terms, budget).await.map_err(fail)?.len(),
        1
    );
    let oid = repo.file(&head, path).await.map_err(fail)?.oid;
    let (prefix, suffix) = oid.as_str().split_at(2);
    let blob = repo.dir().join("objects").join(prefix).join(suffix);
    std::fs::remove_file(&blob)?;

    // Git blocks opening this loose blob because the fixture never opens a writer.
    let fifo = CString::new(blob.as_os_str().as_bytes())?;
    // SAFETY: fifo is a live, NUL-terminated path in the disposable repository.
    if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }

    let started = Instant::now();
    let result = timeout(Duration::from_secs(10), repo.grep(&head, &terms, budget)).await?;
    assert!(matches!(result, Err(Error::Limit)), "{result:?}");
    assert!(started.elapsed() >= budget);
    Ok(())
}

#[tokio::test]
async fn merge_is_clean_or_reports_conflict_kinds() -> Test {
    let (_dir, repo) = library().await?;
    let base = save(
        &repo,
        None,
        &[
            Edit::Write {
                path: "a.md",
                text: b"1\n2\n3\n",
            },
            Edit::Write {
                path: "b.md",
                text: b"b\n",
            },
        ],
    )
    .await?;
    let current = save(
        &repo,
        Some(&base),
        &[Edit::Write {
            path: "a.md",
            text: b"1\ncurrent\n3\n",
        }],
    )
    .await?;
    let clean = repo
        .commit(
            Some(&base),
            &[Edit::Write {
                path: "c.md",
                text: b"c\n",
            }],
            &USER,
            "c",
            1,
        )
        .await
        .map_err(fail)?
        .ok_or("no change")?;
    assert!(matches!(
        repo.merge(&base, &current, &clean).await.map_err(fail)?,
        Merge::Clean(_)
    ));
    let candidate = repo
        .commit(
            Some(&base),
            &[
                Edit::Write {
                    path: "a.md",
                    text: b"1\ncandidate\n3\n",
                },
                Edit::Delete { path: "b.md" },
                Edit::Write {
                    path: "n.md",
                    text: b"x\n",
                },
            ],
            &USER,
            "c",
            1,
        )
        .await
        .map_err(fail)?
        .ok_or("no change")?;
    let current = save(
        &repo,
        Some(&current),
        &[
            Edit::Write {
                path: "b.md",
                text: b"changed\n",
            },
            Edit::Write {
                path: "n.md",
                text: b"y\n",
            },
        ],
    )
    .await?;
    let Merge::Conflicted(_, paths) = repo
        .merge(&base, &current, &candidate)
        .await
        .map_err(fail)?
    else {
        return Err("expected a conflict".into());
    };
    assert_eq!(
        paths,
        [
            ("a.md".to_owned(), KnowledgeConflictKind::Content),
            ("b.md".to_owned(), KnowledgeConflictKind::ModifyDelete),
            ("n.md".to_owned(), KnowledgeConflictKind::AddAdd),
        ]
    );
    Ok(())
}

fn numbered(changes: &[(usize, &str)]) -> Vec<u8> {
    (1..=18)
        .map(|n| {
            changes
                .iter()
                .find(|(line, _)| *line == n)
                .map_or(format!("line {n}\n"), |(_, text)| format!("{text}\n"))
        })
        .collect::<String>()
        .into_bytes()
}

/// Review finding P1: both sides change line 5 of a.md; the Agent also changes line 10 of a.md
/// and b.md. Resolving line 5 to the current version keeps both Agent changes, the preview
/// shows b.md, and a draft changed after the preview no longer matches it.
#[tokio::test]
async fn region_resolution_keeps_other_changes_and_binds_the_preview() -> Test {
    use super::resolve::{self, Side};
    let (_dir, repo) = library().await?;
    let base = save(
        &repo,
        None,
        &[
            Edit::Write {
                path: "a.md",
                text: &numbered(&[]),
            },
            Edit::Write {
                path: "b.md",
                text: b"b\n",
            },
        ],
    )
    .await?;
    let current = save(
        &repo,
        Some(&base),
        &[Edit::Write {
            path: "a.md",
            text: &numbered(&[(5, "owner 5")]),
        }],
    )
    .await?;
    let candidate = repo
        .commit(
            Some(&base),
            &[
                Edit::Write {
                    path: "a.md",
                    text: &numbered(&[(5, "agent 5"), (10, "agent 10")]),
                },
                Edit::Write {
                    path: "b.md",
                    text: b"agent b\n",
                },
            ],
            &USER,
            "agent",
            1_800_000_001,
        )
        .await
        .map_err(fail)?
        .ok_or("no change")?;
    let Merge::Conflicted(merged, paths) = repo
        .merge(&base, &current, &candidate)
        .await
        .map_err(fail)?
    else {
        return Err("expected a conflict".into());
    };
    assert_eq!(
        paths,
        vec![("a.md".to_owned(), KnowledgeConflictKind::Content)]
    );

    let text = |commit: Oid| {
        let repo = &repo;
        async move {
            let file = repo.file(&commit, "a.md").await.map_err(fail)?;
            let bytes = repo.blob(&file.oid, 1 << 20).await.map_err(fail)?;
            Ok::<_, Box<dyn std::error::Error>>(String::from_utf8(bytes)?)
        }
    };
    let (b, o, t) = (
        text(base.clone()).await?,
        text(current.clone()).await?,
        text(candidate.clone()).await?,
    );
    assert_eq!(resolve::regions(&b, &o, &t).len(), 1);
    let resolved = resolve::apply(&b, &o, &t, &[Side::Current]).ok_or("choices")?;
    assert_eq!(
        resolved.as_bytes(),
        numbered(&[(5, "owner 5"), (10, "agent 10")])
    );

    let tree = resolve::tree(
        &repo,
        &merged,
        &[("a.md".to_owned(), Some(resolved.into_bytes()))],
    )
    .await
    .map_err(fail)?;
    let preview = repo
        .commit_tree(
            &tree,
            vec![&current, &candidate],
            &USER,
            "Resolve conflict",
            1_800_000_002,
        )
        .await
        .map_err(fail)?;
    let mut changed: Vec<String> = repo
        .changes(&current, &preview)
        .await
        .map_err(fail)?
        .into_iter()
        .map(|c| c.path)
        .collect();
    changed.sort();
    assert_eq!(changed, ["a.md", "b.md"]);
    assert!(
        resolve::reviewed(&repo, &preview, &current, &candidate, &tree)
            .await
            .map_err(fail)?
    );

    // Another device changes the draft to the Agent's line 5: the reviewed preview is stale.
    let other = resolve::apply(&b, &o, &t, &[Side::Candidate]).ok_or("choices")?;
    let changed = resolve::tree(
        &repo,
        &merged,
        &[("a.md".to_owned(), Some(other.into_bytes()))],
    )
    .await
    .map_err(fail)?;
    assert_ne!(changed, tree);
    assert!(
        !resolve::reviewed(&repo, &preview, &current, &candidate, &changed)
            .await
            .map_err(fail)?
    );
    // A new formal commit also invalidates it.
    assert!(
        !resolve::reviewed(&repo, &preview, &base, &candidate, &tree)
            .await
            .map_err(fail)?
    );
    Ok(())
}

#[tokio::test]
async fn empty_tree_diffs_against_a_first_proposal() -> Test {
    let (_dir, repo) = library().await?;
    let first = repo
        .commit(
            None,
            &[Edit::Write {
                path: "a.md",
                text: b"a\n",
            }],
            &USER,
            "first",
            1,
        )
        .await
        .map_err(fail)?
        .ok_or("no change")?;
    let changes = repo
        .changes(&Oid::empty_tree(), &first)
        .await
        .map_err(fail)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Added);
    assert_eq!(
        repo.diff(&Oid::empty_tree(), &first, "a.md")
            .await
            .map_err(fail)?
            .len(),
        1
    );
    Ok(())
}
