use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::domain::commit_prompt;
use crate::domain::contracts::{CommitDraftStore, ConfigStore, DiffScope, GitApi, GitWriteApi};
use crate::domain::file_diff::FileDiff;
use crate::domain::project::{ChangedFile, CommitEntry, Project, ProjectStatus};

/// Потолок глубины истории для плашки: защищает бэкенд от прохода по всей
/// истории огромного репозитория, сколько бы UI ни попросил.
pub const MAX_HISTORY_LIMIT: usize = 500;

pub fn list_commits<G: GitApi + ?Sized>(
    git: &G,
    project_path: &Path,
    limit: usize,
) -> Result<Vec<CommitEntry>, String> {
    let limit = limit.clamp(1, MAX_HISTORY_LIMIT);
    git.list_commits(project_path, limit).map_err(|err| {
        log::error!("list_commits failed for {}: {err:#}", project_path.display());
        format!("Не удалось прочитать историю коммитов: {err}")
    })
}

/// Файлы, изменённые в коммите, для раскрывающейся строки истории коммитов.
pub fn get_commit_files<G: GitApi + ?Sized>(
    git: &G,
    project_path: &Path,
    commit_id: &str,
) -> Result<Vec<ChangedFile>, String> {
    git.commit_files(project_path, commit_id).map_err(|err| {
        log::error!("commit_files failed for {commit_id}: {err:#}");
        format!("Не удалось прочитать файлы коммита: {err}")
    })
}

pub fn list_projects<C: ConfigStore + ?Sized>(store: &C) -> Vec<Project> {
    store.list_projects()
}

pub fn get_project_status<G: GitApi + ?Sized>(git: &G, project_path: &Path) -> ProjectStatus {
    match git.status(project_path) {
        Ok(status) => status,
        Err(err) => {
            log::warn!("status failed for {}: {err:#}", project_path.display());
            ProjectStatus {
                is_repo: false,
                error: Some(err.to_string()),
                ..ProjectStatus::default()
            }
        }
    }
}

pub fn get_commit_diff<G: GitApi + ?Sized>(
    git: &G,
    project_path: &Path,
    notes: &str,
    lang: &str,
    scope: DiffScope,
) -> Result<Vec<commit_prompt::ChatMessage>, String> {
    let diff = git.collect_diff(project_path, scope).map_err(|err| {
        log::error!("collect_diff failed: {err:#}");
        format!("Не удалось собрать diff: {err}")
    })?;
    if diff.trim().is_empty() {
        return Err("Нет изменений для коммита".to_string());
    }
    Ok(commit_prompt::build_messages(notes, &diff, lang, scope))
}

/// Полный diff одного файла для модального окна панели коммита.
pub fn get_file_diff<G: GitApi + ?Sized>(
    git: &G,
    project_path: &Path,
    file_path: &str,
    scope: DiffScope,
) -> Result<FileDiff, String> {
    git.file_diff(project_path, file_path, scope).map_err(|err| {
        log::error!("file_diff failed for {file_path}: {err:#}");
        format!("Не удалось прочитать изменения файла: {err}")
    })
}

/// Счётчики для плашки генерации: файлы, символы и полный текст промпта.
/// Токены считает плагин (`llama.countTokens`) — точный токенизатор модели
/// с фоллбэком `chars/3`, когда CDN недоступен. Промпт возвращается, чтобы
/// JS отправил его в токенизатор без дублирования шаблона.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitPromptEstimate {
    pub files: usize,
    pub chars: usize,
    pub prompt: String,
}

pub fn estimate_commit_prompt<G: GitApi + ?Sized>(
    git: &G,
    project_path: &Path,
    notes: &str,
    lang: &str,
    scope: DiffScope,
) -> Result<CommitPromptEstimate, String> {
    let diff = git.collect_diff(project_path, scope).map_err(|err| {
        log::error!("collect_diff failed: {err:#}");
        format!("Не удалось собрать diff: {err}")
    })?;
    if diff.trim().is_empty() {
        return Err("Нет изменений для коммита".to_string());
    }
    let messages = commit_prompt::build_messages(notes, &diff, lang, scope);
    let chars = messages.iter().map(|m| m.content.len()).sum();
    let prompt = messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(CommitPromptEstimate {
        files: count_diff_files(&diff),
        chars,
        prompt,
    })
}

/// Файлы считаются по заголовкам `diff --git a/<path> b/<path>`, которые
/// `render_file_diff` пишет для каждой записи scope. Это единственное место,
/// где состав диффа известен точно.
fn count_diff_files(diff: &str) -> usize {
    diff.lines()
        .filter(|line| line.starts_with("diff --git a/"))
        .count()
}

pub fn add_project<C: ConfigStore + ?Sized>(store: &C, path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        log::error!("add_project: not a directory: {}", path.display());
        return Err("Указанный путь не является папкой".to_string());
    }
    store.add_project(path.to_path_buf()).map_err(|err| {
        log::error!("add_project failed: {err:#}");
        format!("Не удалось сохранить проект: {err}")
    })
}

pub fn remove_project<C: ConfigStore + ?Sized>(store: &C, path: &Path) -> Result<(), String> {
    store.remove_project(path).map_err(|err| {
        log::error!("remove_project failed: {err:#}");
        format!("Не удалось удалить проект: {err}")
    })
}

pub fn reorder_projects<C: ConfigStore + ?Sized>(
    store: &C,
    paths: &[PathBuf],
) -> Result<(), String> {
    store.reorder_projects(paths).map_err(|err| {
        log::error!("reorder_projects failed: {err:#}");
        format!("Не удалось изменить порядок проектов: {err}")
    })
}

fn write_error(label: &str, project_path: &Path, err: anyhow::Error) -> String {
    log::error!("{label} failed for {}: {err:#}", project_path.display());
    format!("{label}: {err}")
}

pub fn stage_files<W: GitWriteApi + ?Sized>(
    git: &W,
    project_path: &Path,
    paths: Vec<String>,
) -> Result<(), String> {
    git.stage(project_path, &paths)
        .map_err(|err| write_error("Не удалось проиндексировать", project_path, err))
}

pub fn unstage_files<W: GitWriteApi + ?Sized>(
    git: &W,
    project_path: &Path,
    paths: Vec<String>,
) -> Result<(), String> {
    git.unstage(project_path, &paths)
        .map_err(|err| write_error("Не удалось снять с индекса", project_path, err))
}

pub fn discard_files<W: GitWriteApi + ?Sized>(
    git: &W,
    project_path: &Path,
    paths: Vec<String>,
) -> Result<(), String> {
    git.discard(project_path, &paths)
        .map_err(|err| write_error("Не удалось откатить изменения", project_path, err))
}

pub fn commit_changes<W: GitWriteApi + ?Sized, D: CommitDraftStore + ?Sized>(
    git: &W,
    drafts: &D,
    project_path: &Path,
    message: &str,
) -> Result<(), String> {
    if message.trim().is_empty() {
        return Err("Сообщение коммита пустое".to_string());
    }
    git.commit(project_path, message)
        .map_err(|err| write_error("Не удалось создать коммит", project_path, err))?;
    if let Err(err) = drafts.clear_draft(project_path) {
        log::warn!("Не удалось очистить черновик {}: {err:#}", project_path.display());
    }
    Ok(())
}

pub fn push_changes<W: GitWriteApi + ?Sized>(
    git: &W,
    project_path: &Path,
) -> Result<(), String> {
    git.push(project_path)
        .map_err(|err| write_error("Не удалось выполнить push", project_path, err))
}

pub fn add_to_gitignore<W: GitWriteApi + ?Sized>(
    git: &W,
    project_path: &Path,
    file_path: &str,
) -> Result<(), String> {
    git.add_to_gitignore(project_path, file_path)
        .map_err(|err| write_error("Не удалось добавить в .gitignore", project_path, err))
}

pub fn read_commit_message<D: CommitDraftStore + ?Sized>(
    drafts: &D,
    project_path: &Path,
) -> String {
    match drafts.read_draft(project_path) {
        Ok(text) => text,
        Err(err) => {
            log::warn!(
                "read_draft failed for {}: {err:#}",
                project_path.display()
            );
            String::new()
        }
    }
}

pub fn write_commit_message<D: CommitDraftStore + ?Sized>(
    drafts: &D,
    project_path: &Path,
    message: &str,
) -> Result<(), String> {
    drafts
        .write_draft(project_path, message)
        .map_err(|err| write_error("Не удалось сохранить черновик", project_path, err))
}

/// Исход массового бэкап-пуша одного проекта.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PushAllOutcome {
    Pushed,
    NothingToPush,
    NotRepo,
    Error,
}

/// Пункт отчёта массового пуша: что решено и почему. Путь приходит в соседнем
/// поле снапшота (`PushAllReportEntry`), здесь не дублируется.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushAllItem {
    pub branch: Option<String>,
    pub ahead_before: u32,
    pub outcome: PushAllOutcome,
    pub message: String,
}

/// Решение «пушить ли проект» по уже прочитанному статусу и сам push.
/// Статус читает вызывающий (StatusHub — единственная точка чтения), ошибки
/// записи не выбрасываются наружу: каждый исход — пункт отчёта и строка лога.
pub fn backup_push<W: GitWriteApi + ?Sized>(
    status: &ProjectStatus,
    write_git: &W,
    project_path: &Path,
) -> PushAllItem {
    let mut item = PushAllItem {
        branch: status.branch.clone(),
        ahead_before: 0,
        outcome: PushAllOutcome::NothingToPush,
        message: String::new(),
    };
    if let Some(err) = &status.error {
        log::error!("backup_push: status failed for {}: {err}", project_path.display());
        item.outcome = PushAllOutcome::Error;
        item.message = format!("Не удалось прочитать статус: {err}");
        return item;
    }
    if !status.is_repo {
        log::info!("backup_push {}: не git-репозиторий, пропуск", project_path.display());
        item.outcome = PushAllOutcome::NotRepo;
        item.message = "Не git-репозиторий".to_string();
        return item;
    }
    item.ahead_before = status.ahead;
    if status.ahead == 0 {
        log::info!("backup_push {}: нет ahead-коммитов, пропуск", project_path.display());
        item.outcome = PushAllOutcome::NothingToPush;
        item.message = "Нет ahead-коммитов".to_string();
        return item;
    }
    match write_git.push(project_path) {
        Ok(()) => {
            log::info!(
                "backup_push {}: запушено {} коммитов ветки {}",
                project_path.display(),
                status.ahead,
                status.branch.as_deref().unwrap_or("?")
            );
            item.outcome = PushAllOutcome::Pushed;
            item.message = "Отправлено в origin".to_string();
        }
        Err(err) => {
            log::error!("backup_push: push failed for {}: {err:#}", project_path.display());
            item.outcome = PushAllOutcome::Error;
            item.message = format!("push: {err:#}");
        }
    }
    item
}