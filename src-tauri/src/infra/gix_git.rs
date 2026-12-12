use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::domain::contracts::{DiffScope, GitApi};
use crate::domain::file_diff::FileDiff;
use crate::domain::project::{ChangedFile, CommitEntry, ProjectStatus};

mod ahead_behind;
mod commit_files;
mod diff;
mod file_diff;
mod history;
mod snapshot;

#[cfg(test)]
mod tests;

const STATUS_TIMEOUT: Duration = Duration::from_secs(25);
const DIFF_TIMEOUT: Duration = Duration::from_secs(20);
const HISTORY_TIMEOUT: Duration = Duration::from_secs(15);

/// Читатель состояния репозитория на библиотеке `gix`.
///
/// Единственный источник правды — рабочее дерево и `.git` на диске. Кэша нет
/// намеренно: закэшированный статус показывал состояние «до операции», из-за
/// чего stage/commit/push выглядели как ничего не сделавшие.
pub struct GixGit;

impl GixGit {
    pub fn new() -> Self {
        Self
    }
}

impl Default for GixGit {
    fn default() -> Self {
        Self::new()
    }
}

/// Следит за превышением лимита времени: выставляет `interrupt`, который
/// проверяется внутри итераций `gix status` и обхода коммитов.
struct DeadlineGuard {
    done: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    deadline: Instant,
}

impl DeadlineGuard {
    fn start(what: &'static str, timeout: Duration) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + timeout;
        spawn_watchdog(Arc::clone(&done), Arc::clone(&interrupt), deadline, what);
        Self {
            done,
            interrupt,
            deadline,
        }
    }

    fn interrupt(&self) -> &Arc<AtomicBool> {
        &self.interrupt
    }

    fn deadline(&self) -> Instant {
        self.deadline
    }

    fn finish(self) {
        self.done.store(true, Ordering::Release);
    }
}

fn spawn_watchdog(
    done: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    deadline: Instant,
    what: &'static str,
) {
    if std::thread::Builder::new()
        .name("status-watchdog".into())
        .spawn(move || {
            while !done.load(Ordering::Acquire) {
                if Instant::now() >= deadline {
                    log::warn!("{what}: превышен лимит времени, прерываю");
                    interrupt.store(true, Ordering::Release);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
        .is_err()
    {
        log::warn!("watchdog spawn failed for {what}");
    }
}

fn check_deadline(interrupt: &AtomicBool, deadline: Instant, stage: &str) -> Result<()> {
    if interrupt.load(Ordering::Acquire) || Instant::now() >= deadline {
        anyhow::bail!("{stage}: превышен лимит времени");
    }
    Ok(())
}

pub(super) fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn unstaged_with_untracked(snap: &snapshot::Snapshot) -> Vec<ChangedFile> {
    let mut files = snapshot::direct_changed_files(&snap.unstaged, 'M');
    files.extend(snapshot::direct_changed_files(&snap.untracked, 'U'));
    files
}

impl GitApi for GixGit {
    fn status(&self, project_path: &Path) -> Result<ProjectStatus> {
        let started = Instant::now();
        let guard = DeadlineGuard::start("status", STATUS_TIMEOUT);
        let result = (|| {
            let repo = snapshot::open_repo(project_path)?;
            let snap = snapshot::collect_snapshot(&repo, guard.interrupt(), guard.deadline(), true)?;
            let (ahead, behind, has_upstream) = match (snap.head_id, snap.upstream_id) {
                (Some(head), Some(upstream)) => {
                    let (a, b) = ahead_behind::count(
                        &repo,
                        head,
                        upstream,
                        guard.interrupt(),
                        guard.deadline(),
                    )?;
                    (a, b, true)
                }
                _ => (0, 0, false),
            };
            let changed = snapshot::changed_files(&snap);
            let staged_files = snapshot::direct_changed_files(&snap.staged, 'A');
            let unstaged_files = unstaged_with_untracked(&snap);
            let (staged, unstaged, untracked) = (snap.staged.len(), snap.unstaged.len(), snap.untracked.len());
            let branch = snap.branch;
            Ok(ProjectStatus {
                is_repo: true,
                branch,
                has_upstream,
                ahead,
                behind,
                staged,
                unstaged,
                untracked,
                changed_files: changed,
                staged_files,
                unstaged_files,
                error: None,
            })
        })();
        guard.finish();
        match &result {
            Ok(_) => log::info!(
                "статус {}: {:.1}с",
                project_path.display(),
                started.elapsed().as_secs_f64()
            ),
            Err(err) => log::error!("статус {} не удался: {err:#}", project_path.display()),
        }
        result
    }

    fn collect_diff(&self, project_path: &Path, scope: DiffScope) -> Result<String> {
        let started = Instant::now();
        let guard = DeadlineGuard::start("diff", DIFF_TIMEOUT);
        let result = (|| {
            let repo = snapshot::open_repo(project_path)?;
            let snap = snapshot::collect_snapshot(
                &repo,
                guard.interrupt(),
                guard.deadline(),
                !matches!(scope, DiffScope::Staged),
            )?;
            diff::collect_diff(&repo, &snap, scope, guard.interrupt(), guard.deadline())
        })();
        guard.finish();
        match &result {
            Ok(_) => log::info!(
                "diff {}: {:.1}с",
                project_path.display(),
                started.elapsed().as_secs_f64()
            ),
            Err(err) => log::error!("diff {} не удался: {err:#}", project_path.display()),
        }
        result
    }

    fn file_diff(
        &self,
        project_path: &Path,
        file_path: &str,
        scope: DiffScope,
    ) -> Result<FileDiff> {
        let started = Instant::now();
        let guard = DeadlineGuard::start("file-diff", DIFF_TIMEOUT);
        let result = (|| {
            let repo = snapshot::open_repo(project_path)?;
            let snap = snapshot::collect_snapshot(
                &repo,
                guard.interrupt(),
                guard.deadline(),
                !matches!(scope, DiffScope::Staged),
            )?;
            file_diff::file_diff(
                &repo,
                &snap,
                file_path,
                scope,
                guard.interrupt(),
                guard.deadline(),
            )
        })();
        guard.finish();
        match &result {
            Ok(diff) => log::info!(
                "file-diff {} {}: {} строк (+{} −{}) за {:.1}с",
                project_path.display(),
                file_path,
                diff.lines.len(),
                diff.added,
                diff.removed,
                started.elapsed().as_secs_f64()
            ),
            Err(err) => log::error!(
                "file-diff {} {} не удался: {err:#}",
                project_path.display(),
                file_path
            ),
        }
        result
    }

    fn list_commits(&self, project_path: &Path, limit: usize) -> Result<Vec<CommitEntry>> {
        let started = Instant::now();
        let guard = DeadlineGuard::start("history", HISTORY_TIMEOUT);
        let result = (|| {
            let repo = snapshot::open_repo(project_path)?;
            history::list(&repo, limit, guard.interrupt(), guard.deadline())
        })();
        guard.finish();
        match &result {
            Ok(entries) => log::info!(
                "history {}: {} коммитов за {:.1}с",
                project_path.display(),
                entries.len(),
                started.elapsed().as_secs_f64()
            ),
            Err(err) => log::error!("history {} не удался: {err:#}", project_path.display()),
        }
        result
    }

    fn commit_files(&self, project_path: &Path, commit_id: &str) -> Result<Vec<ChangedFile>> {
        let started = Instant::now();
        let guard = DeadlineGuard::start("commit-files", HISTORY_TIMEOUT);
        let result = (|| {
            let repo = snapshot::open_repo(project_path)?;
            commit_files::list(&repo, commit_id, guard.interrupt(), guard.deadline())
        })();
        guard.finish();
        match &result {
            Ok(files) => log::info!(
                "commit-files {} {}: {} файлов за {:.1}с",
                project_path.display(),
                commit_id,
                files.len(),
                started.elapsed().as_secs_f64()
            ),
            Err(err) => log::error!(
                "commit-files {} {} не удался: {err:#}",
                project_path.display(),
                commit_id
            ),
        }
        result
    }
}
