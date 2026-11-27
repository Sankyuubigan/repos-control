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
            let snap = snapshot::collect_snapshot(&repo, guard.interrupt(), guard.deadline())?;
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
            let snap = snapshot::collect_snapshot(&repo, guard.interrupt(), guard.deadline())?;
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
            let snap = snapshot::collect_snapshot(&repo, guard.interrupt(), guard.deadline())?;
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::domain::contracts::{DiffScope, GitWriteApi};
    use crate::infra::git2_write::Git2Write;

    use super::*;

    fn temp_workdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "repos-control-status-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git2::Repository::init(&dir).unwrap();
        dir
    }

    #[test]
    fn lossy_converts() {
        assert_eq!(lossy(b"hello"), "hello");
    }

    /// Регрессия: раньше `status()` отдавал результат из TTL-кэша (10 секунд),
    /// поэтому после stage/commit UI показывал состояние «до операции» и
    /// выглядел так, будто запись ничего не сделала.
    #[test]
    fn status_reflects_filesystem_immediately() {
        let workdir = temp_workdir("no-stale-status");
        let gix = GixGit::new();

        let before = gix.status(&workdir).expect("status до записи");
        assert_eq!(before.untracked, 0);

        std::fs::write(workdir.join("new.txt"), "x").expect("создать файл");
        let after_write = gix.status(&workdir).expect("status после создания файла");
        assert_eq!(after_write.untracked, 1, "новый файл обязан быть виден сразу");

        Git2Write
            .stage(&workdir, &["new.txt".to_string()])
            .expect("stage");
        let after_stage = gix.status(&workdir).expect("status после stage");
        assert_eq!(after_stage.staged, 1, "запись обязана быть видна сразу");
        assert_eq!(after_stage.untracked, 0);

        std::fs::write(workdir.join("new.txt"), "changed").expect("изменить файл");
        let after_edit = gix.status(&workdir).expect("status после правки");
        assert_eq!(after_edit.unstaged, 1, "изменение файла обязано быть видно сразу");
        assert_eq!(after_edit.staged, 1);
    }

    #[test]
    fn status_of_unborn_repo_reports_no_upstream() {
        let workdir = temp_workdir("unborn");
        let status = GixGit::new().status(&workdir).expect("status");
        assert!(status.is_repo);
        assert!(!status.has_upstream);
        assert_eq!(status.ahead, 0);
        assert_eq!(status.behind, 0);
        assert_eq!(status.staged, 0);
        assert_eq!(status.unstaged, 0);
        assert_eq!(status.untracked, 0);
        assert!(status.error.is_none());
    }

    #[test]
    fn diff_of_empty_scope_is_empty_string() {
        let workdir = temp_workdir("empty-diff");
        let diff = GixGit::new()
            .collect_diff(&workdir, DiffScope::All)
            .expect("diff");
        assert!(diff.trim().is_empty(), "без изменений diff обязан быть пустым");
    }

    /// Регрессия: дифф резался по 500 символам и по 500 строкам, поэтому в LLM
    /// уходил только первый файл. Все заголовки должны попасть в результат.
    #[test]
    fn diff_contains_every_changed_file() {
        let workdir = temp_workdir("many-files");
        let gix = GixGit::new();
        let mut names = Vec::new();
        for i in 0..8 {
            let name = format!("file{i}.txt");
            std::fs::write(workdir.join(&name), format!("payload {i}\n")).expect("создать файл");
            names.push(name);
        }
        let paths: Vec<String> = names.clone();
        Git2Write.stage(&workdir, &paths).expect("stage");

        let diff = gix.collect_diff(&workdir, DiffScope::Staged).expect("diff");
        for name in &names {
            assert!(
                diff.contains(&format!("diff --git a/{name} b/{name}")),
                "файл {name} обязан попасть в дифф"
            );
        }
    }

    #[test]
    fn file_diff_reports_unstaged_changes_with_line_numbers() {
        use crate::domain::file_diff::DiffLineKind;

        let workdir = temp_workdir("file-diff-unstaged");
        let gix = GixGit::new();
        std::fs::write(workdir.join("a.txt"), "one\ntwo\n").expect("создать файл");
        Git2Write
            .stage(&workdir, &["a.txt".to_string()])
            .expect("stage");
        std::fs::write(workdir.join("a.txt"), "one\nTWO\n").expect("изменить файл");

        let diff = gix
            .file_diff(&workdir, "a.txt", DiffScope::Unstaged)
            .expect("file diff");
        assert!(!diff.binary);
        assert!(!diff.truncated);
        assert_eq!((diff.added, diff.removed), (1, 1));
        let kinds: Vec<DiffLineKind> = diff.lines.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            vec![
                DiffLineKind::Context,
                DiffLineKind::Remove,
                DiffLineKind::Add,
            ]
        );
        assert_eq!(diff.lines[0].text, "one");
        assert_eq!(diff.lines[1].text, "two");
        assert_eq!(diff.lines[1].old_line, Some(2));
        assert_eq!(diff.lines[1].new_line, None);
        assert_eq!(diff.lines[2].text, "TWO");
        assert_eq!(diff.lines[2].old_line, None);
        assert_eq!(diff.lines[2].new_line, Some(2));
    }

    #[test]
    fn file_diff_of_staged_new_file_is_all_added() {
        use crate::domain::file_diff::DiffLineKind;

        let workdir = temp_workdir("file-diff-staged");
        let gix = GixGit::new();
        std::fs::write(workdir.join("new.txt"), "x\ny\n").expect("создать файл");
        Git2Write
            .stage(&workdir, &["new.txt".to_string()])
            .expect("stage");

        let diff = gix
            .file_diff(&workdir, "new.txt", DiffScope::Staged)
            .expect("file diff");
        assert_eq!((diff.added, diff.removed), (2, 0));
        assert!(diff
            .lines
            .iter()
            .all(|line| line.kind == DiffLineKind::Add));
    }

    #[test]
    fn file_diff_of_binary_file_is_flagged() {
        let workdir = temp_workdir("file-diff-binary");
        let gix = GixGit::new();
        std::fs::write(workdir.join("bin.dat"), [1u8, 0, 2, 3]).expect("создать файл");
        Git2Write
            .stage(&workdir, &["bin.dat".to_string()])
            .expect("stage");
        std::fs::write(workdir.join("bin.dat"), [1u8, 0, 9, 9]).expect("изменить файл");

        let diff = gix
            .file_diff(&workdir, "bin.dat", DiffScope::Unstaged)
            .expect("file diff");
        assert!(diff.binary, "файл с NUL-байтом обязан быть бинарным");
        assert!(diff.lines.is_empty());
        assert_eq!((diff.added, diff.removed), (0, 0));
    }

    #[test]
    fn file_diff_truncates_at_line_limit() {
        use crate::infra::gix_git::file_diff::MAX_DIFF_LINES;

        let workdir = temp_workdir("file-diff-truncated");
        let gix = GixGit::new();
        let content: String = (0..MAX_DIFF_LINES + 5)
            .map(|i| format!("line {i}\n"))
            .collect();
        std::fs::write(workdir.join("big.txt"), content).expect("создать файл");

        let diff = gix
            .file_diff(&workdir, "big.txt", DiffScope::Unstaged)
            .expect("file diff");
        assert!(diff.truncated, "файл длиннее лимита обязан быть обрезан");
        assert_eq!(diff.lines.len(), MAX_DIFF_LINES);
        assert_eq!(diff.added, MAX_DIFF_LINES + 5, "счётчик до обрезки честный");
    }

    #[test]
    fn file_diff_of_unknown_path_errors() {
        let workdir = temp_workdir("file-diff-missing");
        let err = GixGit::new()
            .file_diff(&workdir, "nope.txt", DiffScope::Unstaged)
            .expect_err("должна быть ошибка");
        assert!(err.to_string().contains("не найден"), "получено: {err}");
    }

    /// Регрессия: удалённые файлы выкидывались фильтром
    /// `.filter(|c| c.kind != ChangeKind::Removed)`, хотя `render_file_diff`
    /// умеет форматировать `deleted file mode`.
    #[test]
    fn diff_contains_deleted_files() {
        let workdir = temp_workdir("deleted-file");
        let gix = GixGit::new();
        std::fs::write(workdir.join("gone.txt"), "was here\n").expect("создать файл");
        Git2Write
            .stage(&workdir, &["gone.txt".to_string()])
            .expect("stage");

        std::fs::remove_file(workdir.join("gone.txt")).expect("удалить файл");

        let diff = gix
            .collect_diff(&workdir, DiffScope::Unstaged)
            .expect("diff");
        assert!(
            diff.contains("diff --git a/gone.txt b/gone.txt"),
            "удалённый файл обязан попасть в дифф, получено: {diff}"
        );
    }

    /// Staged-переименование в промпте генерации обязано выглядеть как rename,
    /// а не как «удалён + добавлен»: иначе LLM описывает его неправильно.
    #[test]
    fn staged_rename_diff_has_rename_header() {
        let workdir = temp_workdir("rename-header");
        let gix = GixGit::new();
        std::fs::write(workdir.join("old.txt"), "line one\nline two\n").expect("создать файл");
        Git2Write
            .stage(&workdir, &["old.txt".to_string()])
            .expect("stage");
        Git2Write.commit(&workdir, "init").expect("commit");

        std::fs::rename(workdir.join("old.txt"), workdir.join("new.txt")).expect("rename");
        Git2Write
            .stage(&workdir, &["old.txt".to_string(), "new.txt".to_string()])
            .expect("stage rename");

        let diff = gix.collect_diff(&workdir, DiffScope::Staged).expect("diff");
        assert!(diff.contains("rename from old.txt"), "нет rename from: {diff}");
        assert!(diff.contains("rename to new.txt"), "нет rename to: {diff}");
        assert!(
            !diff.contains("new file mode"),
            "rename не должен быть new file: {diff}"
        );
    }

    /// Модалка diff по переименованному файлу сравнивает содержимое старого
    /// файла с новым и отдаёт old_path для заголовка «old → new».
    #[test]
    fn file_diff_of_renamed_file_compares_old_content() {
        let workdir = temp_workdir("rename-file-diff");
        let gix = GixGit::new();
        std::fs::write(workdir.join("old.txt"), "a\nb\nc\n").expect("создать файл");
        Git2Write
            .stage(&workdir, &["old.txt".to_string()])
            .expect("stage");
        Git2Write.commit(&workdir, "init").expect("commit");

        std::fs::rename(workdir.join("old.txt"), workdir.join("new.txt")).expect("rename");
        std::fs::write(workdir.join("new.txt"), "a\nB\nc\n").expect("правка после rename");

        let diff = gix
            .file_diff(&workdir, "new.txt", DiffScope::Unstaged)
            .expect("file diff");
        assert_eq!(diff.old_path.as_deref(), Some("old.txt"));
        assert_eq!(
            (diff.added, diff.removed),
            (1, 1),
            "сравнение с содержимым старого файла"
        );
    }
}
