//! Файлы одного коммита для раскрывающейся строки истории.
//!
//! Считается diff'ом дерева коммита с деревом первого родителя (у корневого
//! коммита — с пустым деревом). Переименования отслеживаются с git-дефолтами:
//! порог схожести 50%, копии не ищутся.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context, Result};

use crate::domain::project::{ChangeKind, ChangedFile};

use super::snapshot;
use super::{check_deadline, lossy};

/// Файлы коммита, отсортированные по пути. Записи каталогов отбрасываются:
/// gix отдаёт их отдельными `Change`-записями, а UI показывает только файлы.
pub(super) fn list(
    repo: &gix::Repository,
    commit_id: &str,
    interrupt: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<ChangedFile>> {
    check_deadline(interrupt, deadline, "commit-files")?;
    let id = repo
        .rev_parse_single(commit_id)
        .with_context(|| format!("неизвестный коммит {commit_id}"))?;
    let commit = repo
        .find_commit(id.detach())
        .with_context(|| format!("find commit {commit_id}"))?;
    let tree = commit
        .tree()
        .with_context(|| format!("read tree of {commit_id}"))?;
    let parent_tree = match commit.parent_ids().next() {
        Some(pid) => {
            let pid = pid.detach();
            Some(
                repo.find_commit(pid)
                    .with_context(|| format!("find parent {pid}"))?
                    .tree()
                    .with_context(|| format!("read tree of parent {pid}"))?,
            )
        }
        None => None,
    };

    let options = gix::diff::Options::default().with_rewrites(Some(gix::diff::Rewrites::default()));
    let changes = repo
        .diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), options)
        .with_context(|| format!("diff commit {commit_id}"))?;
    check_deadline(interrupt, deadline, "commit-files")?;

    let mut files: Vec<ChangedFile> = changes.iter().filter_map(change_to_file).collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn change_to_file(change: &gix::object::tree::diff::ChangeDetached) -> Option<ChangedFile> {
    use gix::object::tree::diff::ChangeDetached as Change;

    let (path, kind, old_path) = match change {
        Change::Addition {
            location,
            entry_mode,
            ..
        } => {
            if entry_mode.is_tree() {
                return None;
            }
            (lossy(location.as_ref()), ChangeKind::Added, None)
        }
        Change::Deletion {
            location,
            entry_mode,
            ..
        } => {
            if entry_mode.is_tree() {
                return None;
            }
            (lossy(location.as_ref()), ChangeKind::Removed, None)
        }
        Change::Modification {
            location,
            entry_mode,
            ..
        } => {
            if entry_mode.is_tree() {
                return None;
            }
            (lossy(location.as_ref()), ChangeKind::Modified, None)
        }
        Change::Rewrite {
            source_location,
            location,
            entry_mode,
            copy,
            ..
        } => {
            if entry_mode.is_tree() {
                return None;
            }
            let old = lossy(source_location.as_ref());
            if *copy {
                (lossy(location.as_ref()), ChangeKind::Added, None)
            } else {
                (lossy(location.as_ref()), ChangeKind::Renamed, Some(old))
            }
        }
    };
    Some(ChangedFile {
        path,
        status: snapshot::change_kind_char(kind).to_string(),
        old_path,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use crate::domain::contracts::GitWriteApi;
    use crate::infra::git2_write::Git2Write;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(15);

    fn temp_repo(name: &str) -> git2::Repository {
        let dir = std::env::temp_dir().join(format!(
            "repos-control-commit-files-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git2::Repository::init(&dir).unwrap()
    }

    fn write(workdir: &Path, name: &str, content: &str) {
        let path = workdir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    fn stage_and_commit(workdir: &Path, paths: &[&str], message: &str) {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        Git2Write.stage(workdir, &paths).unwrap();
        Git2Write.commit(workdir, message).unwrap();
    }

    fn open(workdir: &Path) -> gix::Repository {
        // tests -> commit_files -> gix_git: на два уровня вверх, к sibling-модулю snapshot.
        super::super::snapshot::open_repo(workdir).unwrap()
    }

    fn run(repo: &gix::Repository, id: &str) -> Vec<ChangedFile> {
        let interrupt = Arc::new(AtomicBool::new(false));
        list(repo, id, &interrupt, Instant::now() + TIMEOUT).unwrap()
    }

    fn statuses(files: &[ChangedFile]) -> Vec<(&str, &str)> {
        files
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str()))
            .collect()
    }

    #[test]
    fn commit_files_lists_modified_and_added() {
        let repo = temp_repo("modified-added");
        let workdir = repo.workdir().unwrap().to_path_buf();
        write(&workdir, "a.txt", "one\n");
        stage_and_commit(&workdir, &["a.txt"], "init");
        write(&workdir, "a.txt", "two\n");
        write(&workdir, "b.txt", "new\n");
        stage_and_commit(&workdir, &["a.txt", "b.txt"], "second");

        let files = run(&open(&workdir), "HEAD");
        assert_eq!(
            statuses(&files),
            vec![("a.txt", "M"), ("b.txt", "A")],
            "порядок по пути, статусы M и A"
        );
    }

    #[test]
    fn commit_files_marks_deleted_file() {
        let repo = temp_repo("deleted");
        let workdir = repo.workdir().unwrap().to_path_buf();
        write(&workdir, "a.txt", "one\n");
        write(&workdir, "b.txt", "keep\n");
        stage_and_commit(&workdir, &["a.txt", "b.txt"], "init");
        std::fs::remove_file(workdir.join("a.txt")).unwrap();
        stage_and_commit(&workdir, &["a.txt"], "remove a");

        let files = run(&open(&workdir), "HEAD");
        assert_eq!(statuses(&files), vec![("a.txt", "D")]);
    }

    #[test]
    fn commit_files_detects_rename_with_old_path() {
        let repo = temp_repo("rename");
        let workdir = repo.workdir().unwrap().to_path_buf();
        write(&workdir, "old.txt", "same content\n");
        stage_and_commit(&workdir, &["old.txt"], "init");
        std::fs::rename(workdir.join("old.txt"), workdir.join("new.txt")).unwrap();
        stage_and_commit(&workdir, &["old.txt", "new.txt"], "rename");

        let files = run(&open(&workdir), "HEAD");
        assert_eq!(files.len(), 1, "rename — одна запись, а не A+D");
        assert_eq!(files[0].path, "new.txt");
        assert_eq!(files[0].status, "R");
        assert_eq!(files[0].old_path.as_deref(), Some("old.txt"));
    }

    #[test]
    fn root_commit_lists_every_file_as_added() {
        let repo = temp_repo("root");
        let workdir = repo.workdir().unwrap().to_path_buf();
        write(&workdir, "a.txt", "a\n");
        write(&workdir, "sub/b.txt", "b\n");
        stage_and_commit(&workdir, &["a.txt", "sub/b.txt"], "root");
        let root_id = repo.head().unwrap().peel_to_commit().unwrap().id().to_string();

        let files = run(&open(&workdir), &root_id);
        assert_eq!(
            statuses(&files),
            vec![("a.txt", "A"), ("sub/b.txt", "A")],
            "у корневого коммита все файлы добавлены, каталог не попадает"
        );
    }

    #[test]
    fn unknown_commit_id_errors() {
        let repo = temp_repo("unknown");
        let workdir = repo.workdir().unwrap().to_path_buf();
        write(&workdir, "a.txt", "a\n");
        stage_and_commit(&workdir, &["a.txt"], "init");

        let interrupt = Arc::new(AtomicBool::new(false));
        let err = list(
            &open(&workdir),
            "deadbeef",
            &interrupt,
            Instant::now() + TIMEOUT,
        )
        .expect_err("должна быть ошибка");
        assert!(
            format!("{err:#}").contains("неизвестный коммит"),
            "получено: {err:#}"
        );
    }
}
