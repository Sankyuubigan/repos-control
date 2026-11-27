const invoke = window.__TAURI__.core.invoke;

const STATUS_TIMEOUT = 30000;

export function withTimeout(promise, ms, label) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => {
      logFront(`${label}: таймаут (${ms / 1000}с)`);
      reject(new Error(`${label} (${ms / 1000}с)`));
    }, ms);
  });
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

export function listProjects() {
  return invoke('list_projects');
}

export function addProject(path) {
  return invoke('add_project', { path });
}

export function removeProject(path) {
  return invoke('remove_project', { path });
}

export function reorderProjects(paths) {
  return invoke('reorder_projects', { paths });
}

export function pickProjectFolder() {
  return invoke('pick_project_folder');
}

/** Чтение статуса. Ответ — снапшот `{path, seq, ...status}`. */
export function getProjectStatus(projectPath) {
  return withTimeout(
    invoke('get_project_status', { projectPath }),
    STATUS_TIMEOUT,
    'Таймаут получения статуса',
  );
}

/** История коммитов: `[{shortId, message, time, isHead}]`, новейшие сверху. */
export function listCommits(projectPath, limit) {
  return invoke('list_commits', { projectPath, limit });
}

/** Файлы коммита: `[{path, status, oldPath?}]`, отсортированы по пути. */
export function getCommitFiles(projectPath, commitId) {
  return invoke('get_commit_files', { projectPath, commitId });
}

export function getCommitDiff(projectPath, notes, lang, scope) {
  return invoke('get_commit_diff', { projectPath, notes, lang, scope });
}

/** Полное содержимое файла с построчным diff: { path, binary, truncated, added, removed, lines }. */
export function getFileDiff(projectPath, filePath, scope) {
  return invoke('get_file_diff', { projectPath, filePath, scope });
}

/** Счётчики плашки генерации: { files, chars } — токены считает плагин. */export function estimateCommitPrompt(projectPath, notes, lang, scope) {
  return invoke('estimate_commit_prompt', { projectPath, notes, lang, scope });
}

export function getCommitModel() {
  return invoke('get_commit_model');
}

export function setCommitModel(model) {
  return invoke('set_commit_model', { model });
}

export function getCommitLang() {
  return invoke('get_commit_lang');
}

export function setCommitLang(lang) {
  return invoke('set_commit_lang', { lang });
}

/*
 * Команды записи возвращают СВЕЖИЙ статус проекта в том же ответе: запись уже
 * выполнена, состояние прочитано заново. Дополнительный запрос статуса не нужен
 * и не мог бы вернуть состояние «до операции».
 */
export function stageFiles(projectPath, paths) {
  return invoke('stage_files', { projectPath, paths });
}

export function unstageFiles(projectPath, paths) {
  return invoke('unstage_files', { projectPath, paths });
}

export function discardFiles(projectPath, paths) {
  return invoke('discard_files', { projectPath, paths });
}

export function commitChanges(projectPath, message) {
  return invoke('commit_changes', { projectPath, message });
}

export function pushChanges(projectPath) {
  return invoke('push_changes', { projectPath });
}

/** Массовый бэкап-пуш: по каждому проекту — решение домена + свежий статус. */
export function pushAllChanges() {
  return invoke('push_all_changes');
}

/** Открывает .gitignore проекта в Блокноте (создаёт файл при отсутствии). */
export function openGitignore(projectPath) {
  return invoke('open_gitignore', { projectPath });
}

/** Ответ — свежий статус: файл уже исключён из untracked-списка. */
export function addToGitignore(projectPath, filePath) {
  return invoke('add_to_gitignore', { projectPath, filePath });
}

export function readCommitMessage(projectPath) {
  return invoke('read_commit_message', { projectPath });
}

export function writeCommitMessage(projectPath, message) {
  return invoke('write_commit_message', { projectPath, message });
}

export function logFront(msg) {
  window.__TAURI__?.logs?.logFront?.(msg);
}

export function listenStatusChanged(callback) {
  return window.__TAURI__.event.listen('status-changed', (event) => {
    callback(event.payload);
  });
}
