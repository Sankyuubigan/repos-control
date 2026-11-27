import * as api from './api.js';
import { state } from './state.js';
import { esc } from './render.js';
import { fileIconHtml } from './fileIcons.js';
import { panelEl } from './statusView.js';

/** Сколько коммитов догружается за один запрос (кнопка «Показать ещё»). */
export const HISTORY_PAGE_SIZE = 20;

/** Файлы коммитов, уже загруженные в этой сессии панели: shortId -> массив. */
const filesCache = new Map();

/** Локальная дата «ДД.ММ.ГГГГ ЧЧ:ММ» из unix-секунд коммиттера. */
function formatDateTime(unixSeconds) {
  const d = new Date(unixSeconds * 1000);
  if (Number.isNaN(d.getTime())) {
    return '';
  }
  const pad = (n) => String(n).padStart(2, '0');
  return `${pad(d.getDate())}.${pad(d.getMonth() + 1)}.${d.getFullYear()} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** Одна строка файла внутри раскрытого коммита — как в списках staged/unstaged. */
function fileRowHtml(file) {
  const status = String(file.status || '').toUpperCase();
  const deleted = status === 'D' ? ' is-deleted' : '';
  const label = file.oldPath ? `${esc(file.oldPath)} → ${esc(file.path)}` : esc(file.path);
  return `<div class="history-file-row" title="${label}">
    ${fileIconHtml(file.path)}
    <span class="file-path-item${deleted}">${label}</span>
    <span class="file-status file-status-${esc(status)}">${esc(status)}</span>
  </div>`;
}

/** Содержимое раскрытого блока: файлы из кэша, загрузка или ошибка. */
function filesHtml(shortId) {
  const cached = filesCache.get(shortId);
  if (!cached) {
    return '<div class="history-files-loading">Загрузка файлов…</div>';
  }
  if (cached.error) {
    return `<div class="history-error">${esc(cached.error)}</div>`;
  }
  if (cached.length === 0) {
    return '<div class="history-empty">Коммит без изменённых файлов</div>';
  }
  return cached.map(fileRowHtml).join('');
}

function commitRow(entry) {
  const id = entry.shortId;
  const expanded = state.panelHistoryExpanded.has(id);
  const head = entry.isHead
    ? '<span class="history-badge" title="Текущий коммит ветки">HEAD</span>'
    : '';
  const files = expanded
    ? `<div class="history-files" data-slot="history-files-${esc(id)}">${filesHtml(id)}</div>`
    : '';
  return `<div class="history-item">
    <button type="button" class="history-row" data-action="history-toggle" data-commit="${esc(id)}"
      title="${esc(entry.message)}" aria-expanded="${expanded}">
      <span class="history-chevron">${expanded ? '▾' : '▸'}</span>
      <span class="history-hash">${esc(id)}</span>${head}
      <span class="history-message">${esc(entry.message)}</span>
      <span class="history-date">${esc(formatDateTime(entry.time))}</span>
    </button>${files}
  </div>`;
}

function renderCommits(commits) {
  const list = panelEl.querySelector('[data-slot="history-list"]');
  const count = panelEl.querySelector('[data-slot="history-count"]');
  if (!list) {
    return;
  }
  if (count) {
    count.textContent = commits.length > 0 ? String(commits.length) : '';
  }
  if (commits.length === 0) {
    list.innerHTML = '<div class="history-empty">В репозитории ещё нет коммитов</div>';
    return;
  }
  // Пришли все запрошенные — возможно, есть ещё. Меньше — история закончилась.
  const more =
    commits.length >= state.panelHistoryLimit
      ? '<button class="btn btn-small history-more" data-action="history-more">Показать ещё</button>'
      : '';
  list.innerHTML = `${commits.map(commitRow).join('')}${more}`;
}

/**
 * Загружает историю коммитов открытого проекта в плашку. `reset` возвращает
 * глубину к одной странице и забывает раскрытые коммиты (открытие панели).
 */
export async function loadCommitHistory(reset = false) {
  if (reset) {
    state.panelHistoryLimit = HISTORY_PAGE_SIZE;
    state.panelHistoryExpanded.clear();
    filesCache.clear();
  }
  const path = state.panelPath;
  const list = panelEl.querySelector('[data-slot="history-list"]');
  if (!path || !list) {
    return;
  }
  list.innerHTML = '<div class="history-empty">Загрузка истории…</div>';
  const count = panelEl.querySelector('[data-slot="history-count"]');
  if (count) {
    count.textContent = '';
  }
  try {
    const commits = await api.listCommits(path, state.panelHistoryLimit);
    if (state.panelPath !== path) {
      return; // панель уже закрыта или открыт другой проект
    }
    renderCommits(commits);
  } catch (err) {
    list.innerHTML = `<div class="history-error">История недоступна: ${esc(String(err))}</div>`;
    api.logFront(`[loadCommitHistory] ${path}: ${String(err)}`);
  }
}

export function showMoreCommits() {
  state.panelHistoryLimit += HISTORY_PAGE_SIZE;
  void loadCommitHistory();
}

/**
 * Тугл строки коммита: раскрыть (файлы грузятся один раз) или свернуть.
 * Перерисовывается только блок этого коммита — остальная история не трогается.
 */
export async function toggleCommit(shortId) {
  const path = state.panelPath;
  const row = panelEl.querySelector(`.history-row[data-commit="${CSS.escape(shortId)}"]`);
  if (!path || !row) {
    return;
  }
  const item = row.closest('.history-item');
  const expanded = state.panelHistoryExpanded.has(shortId);
  if (expanded) {
    state.panelHistoryExpanded.delete(shortId);
    row.setAttribute('aria-expanded', 'false');
    const chevron = row.querySelector('.history-chevron');
    if (chevron) {
      chevron.textContent = '▸';
    }
    const files = item?.querySelector('.history-files');
    if (files) {
      files.remove();
    }
    return;
  }
  state.panelHistoryExpanded.add(shortId);
  row.setAttribute('aria-expanded', 'true');
  const chevron = row.querySelector('.history-chevron');
  if (chevron) {
    chevron.textContent = '▾';
  }
  const slot = document.createElement('div');
  slot.className = 'history-files';
  slot.dataset.slot = `history-files-${shortId}`;
  slot.innerHTML = filesHtml(shortId);
  item?.append(slot);
  if (filesCache.has(shortId)) {
    return;
  }
  try {
    const files = await api.getCommitFiles(path, shortId);
    filesCache.set(shortId, files);
  } catch (err) {
    filesCache.set(shortId, { error: `Файлы недоступны: ${String(err)}` });
    api.logFront(`[getCommitFiles] ${path} ${shortId}: ${String(err)}`);
  }
  if (state.panelPath !== path) {
    return;
  }
  const live = panelEl.querySelector(`[data-slot="history-files-${CSS.escape(shortId)}"]`);
  if (live) {
    live.innerHTML = filesHtml(shortId);
  }
}
