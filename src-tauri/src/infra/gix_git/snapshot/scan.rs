use std::sync::{atomic::AtomicBool, Arc};
use std::time::Instant;

use anyhow::{Context, Result};
use gix::bstr::BString;

use crate::domain::project::{ChangeKind, FileChange};

use super::{find_upstream, handle_index_worktree_item, push_tree_index, resolve_head, Snapshot};

/// Сначала только имена файлов. Чтение содержимого untracked для rename-детекта
/// имеет смысл лишь при удалении tracked-файла: без него пары не найти.
pub(in crate::infra::gix_git) fn collect_snapshot(
    repo: &gix::Repository,
    interrupt: &Arc<AtomicBool>,
    deadline: Instant,
    include_untracked: bool,
) -> Result<Snapshot> {
    let workdir = repo
        .workdir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let t0 = Instant::now();
    let head = repo.head().context("read HEAD")?;
    let (branch, head_id) = resolve_head(repo, &head)?;
    let t_head = Instant::now();
    let upstream_id = match &branch {
        Some(name) => find_upstream(repo, name)?,
        None => None,
    };
    let t_status = Instant::now();

    let mut snapshot = collect_changes(repo, interrupt, deadline, include_untracked, false)?;
    if include_untracked
        && snapshot
            .unstaged
            .iter()
            .any(|change| change.kind == ChangeKind::Removed)
    {
        log::debug!("snapshot {workdir}: есть удаление, уточняю переименования");
        snapshot = collect_changes(repo, interrupt, deadline, include_untracked, true)?;
    }
    log::debug!(
        "snapshot {workdir}: head {:.0}мс, upstream {:.0}мс, status-iter {:.0}мс, untracked={include_untracked}",
        t_head.duration_since(t0).as_millis(),
        t_status.duration_since(t_head).as_millis(),
        t_status.elapsed().as_millis()
    );
    snapshot.branch = branch;
    snapshot.head_id = head_id;
    snapshot.upstream_id = upstream_id;
    Ok(snapshot)
}

fn collect_changes(
    repo: &gix::Repository,
    interrupt: &Arc<AtomicBool>,
    deadline: Instant,
    include_untracked: bool,
    detect_renames: bool,
) -> Result<Snapshot> {
    let untracked = if include_untracked {
        gix::status::UntrackedFiles::Files
    } else {
        gix::status::UntrackedFiles::None
    };
    let renames = detect_renames.then(gix::diff::Rewrites::default);
    let iter = repo
        .status(gix::progress::Discard)?
        .should_interrupt_owned(interrupt.clone())
        .untracked_files(untracked)
        .index_worktree_rewrites(renames)
        .into_iter(Vec::<BString>::new())
        .context("run git status")?;
    let mut staged: Vec<FileChange> = Vec::new();
    let mut unstaged: Vec<FileChange> = Vec::new();
    let mut untracked: Vec<FileChange> = Vec::new();
    for item in iter {
        super::super::check_deadline(interrupt, deadline, "status")?;
        let item = item.context("status iteration")?;
        match item {
            gix::status::Item::TreeIndex(change) => push_tree_index(&change, &mut staged),
            gix::status::Item::IndexWorktree(inner) => {
                handle_index_worktree_item(repo, inner, &mut unstaged, &mut untracked)?;
            }
        }
    }
    super::super::check_deadline(interrupt, deadline, "status")?;
    staged.sort_by(|a, b| a.path.cmp(&b.path));
    unstaged.sort_by(|a, b| a.path.cmp(&b.path));
    untracked.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Snapshot {
        branch: None,
        head_id: None,
        upstream_id: None,
        staged,
        unstaged,
        untracked,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn untracked_mode_changes_only_untracked_entries() {
        let dir = std::env::temp_dir().join(format!(
            "repos-control-test-untracked-mode-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git2::Repository::init(&dir).unwrap();
        std::fs::write(dir.join("target-file.txt"), "x").unwrap();
        let repo = super::super::open_repo(&dir).unwrap();
        let interrupt = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(25);

        let without = collect_snapshot(&repo, &interrupt, deadline, false).unwrap();
        assert!(without.untracked.is_empty());

        let with = collect_snapshot(&repo, &interrupt, deadline, true).unwrap();
        assert_eq!(with.untracked.len(), 1);
        assert_eq!(with.untracked[0].path, "target-file.txt");
    }
}
