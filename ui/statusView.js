import * as api from './api.js';
import {
  state,
  applySnapshot,
  isPending,
  isLoading,
  pendingLabel,
  setPending,
  setLoading,
  setStatus,
  getFilePage,
  setFilePage,
} from './state.js';
import { filePage, filePageControls } from './filePaging.js';
import { esc, projectName, renderStatusSlot } from './render.js';
import { fileIconHtml } from './fileIcons.js';
import { setSlotHtml } from './domWrite.js';

export const panelEl = document.getElementById('commit-panel');

const EMPTY_STATUS = {
  loading: true,
  isRepo: false,
  changedFiles: [],
  stagedFiles: [],
  unstagedFiles: [],
};

export function panel() {
  return state.statuses[state.panelPath] || EMPTY_STATUS;
}

export function fileRow(file, actionHtml, scope) {
  const s = String(file.status).toUpperCase();
  const deleted = s === 'D' ? ' is-deleted' : '';
  const label = file.oldPath ? `${esc(file.oldPath)} → ${esc(file.path)}` : esc(file.path);
  const oldAttr = file.oldPath ? ` data-old-path="${esc(file.oldPath)}"` : '';
  return `<div class="panel-file-row" data-path="${esc(file.path)}" data-scope="${esc(scope)}"${oldAttr}>
    ${fileIconHtml(file.path)}
    <span class="file-path-item${deleted}" title="${label}">${label}</span>
    <span class="file-status file-status-${esc(s)}">${esc(s)}</span>
    <span class="panel-file-actions">${actionHtml(file.path, file.oldPath)}</span>
  </div>`;
}

function section(title, files, renderAction, headActionHtml, scope) {
  const path = state.panelPath;
  const page = filePage(files, getFilePage(path, scope));
  setFilePage(path, scope, page.page);
  const empty = files.length === 0 ? '<div class="panel-empty">нет изменений</div>' : '';
  const headAction = headActionHtml ? `<span class="panel-section-actions">${headActionHtml}</span>` : '';
  const rows = page.files.map((f) => fileRow(f, renderAction, scope)).join('');
  const pagination = filePageControls(esc, path, scope, page.page, page.pageCount);
  return `<div class="panel-section">
    <div class="panel-section-head">${esc(title)} <span class="panel-count">${files.length}</span>${headAction}</div>
    <div class="panel-files">${rows}${empty}${pagination}</div>
  </div>`;
}

function stageButton(path, oldPath) {
  const oldAttr = oldPath ? ` data-old-path="${esc(oldPath)}"` : '';
  return `<button class="btn btn-tiny" data-action="stage" data-path="${esc(path)}"${oldAttr} title="Добавить в индекс">+</button>`;
}

function stageAllButton(files) {
  const disabled = files.length === 0 ? ' disabled' : '';
  return `<button class="btn btn-tiny" data-action="stage-all" title="Добавить все изменения в индекс"${disabled}>+</button>`;
}

function unstageButton(path, oldPath) {
  const oldAttr = oldPath ? ` data-old-path="${esc(oldPath)}"` : '';
  return `<button class="btn btn-tiny" data-action="unstage" data-path="${esc(path)}"${oldAttr} title="Снять с индекса">−</button>`;
}

function unstageAllButton(files) {
  const disabled = files.length === 0 ? ' disabled' : '';
  return `<button class="btn btn-tiny" data-action="unstage-all" title="Снять все файлы с индекса"${disabled}>−</button>`;
}

function discardButton(path, oldPath) {
  const oldAttr = oldPath ? ` data-old-path="${esc(oldPath)}"` : '';
  return `<button class="btn btn-tiny btn-danger" data-action="discard" data-path="${esc(path)}"${oldAttr} title="Откатить изменения">↺</button>`;
}

export function renderPanelSections() {
  const st = panel();
  const slot = panelEl.querySelector('[data-slot="panel-sections"]');
  if (!slot) {
    return;
  }
  if (st.loading) {
    setSlotHtml(slot, `<div class="panel-loading">Загрузка статуса…</div>`);
    updateActionButtons(st);
    return;
  }
  if (!st.isRepo) {
    setSlotHtml(slot, `<div class="error-banner">${esc(st.error || 'Репозиторий недоступен')}</div>`);
    updateActionButtons(st);
    return;
  }
  const staged = section('Стейдж индекс', st.stagedFiles, unstageButton, unstageAllButton(st.stagedFiles), 'staged');
  const unstaged = section(
    'Изменения',
    st.unstagedFiles,
    (p, oldPath) => `${stageButton(p, oldPath)}${discardButton(p, oldPath)}`,
    stageAllButton(st.unstagedFiles),
    'unstaged',
  );
  setSlotHtml(slot, `${staged}${unstaged}`);
  updateActionButtons(st);
  renderScopeCounts();
}

/**
 * Счётчики файлов у переключателей области. Обновляются на каждомstatusе,
 * поэтому плашка не перерисовывается целиком (иначе потерялись бы текст
 * заметок и выбранная модель).
 */
function renderScopeCounts() {
  const st = panel();
  const counts = {
    'count-staged': (st.stagedFiles || []).length,
    'count-unstaged': (st.unstagedFiles || []).length,
    'count-all': (st.changedFiles || []).length,
  };
  for (const [slot, value] of Object.entries(counts)) {
    const el = panelEl.querySelector(`[data-slot="${slot}"]`);
    if (el) {
      el.textContent = String(value);
    }
  }
}

/**
 * Кнопки блокируются только на время идущей операции. Панель при этом
 * остаётся полностью кликабельной: прокрутка, чтение, закрытие работают.
 */
function updateActionButtons(st) {
  const path = state.panelPath;
  const busy = Boolean(path) && (isPending(path) || isLoading(path));
  panelEl.querySelectorAll('.panel-file-actions button').forEach((btn) => {
    btn.disabled = busy;
  });
  const commitBtn = panelEl.querySelector('#btn-panel-commit');
  if (commitBtn) {
    commitBtn.disabled = busy || !(st.isRepo && (st.stagedFiles?.length ?? 0) > 0);
  }
  const pushBtn = panelEl.querySelector('#btn-panel-push');
  if (pushBtn) {
    pushBtn.disabled = busy || !(st.isRepo && st.hasUpstream && (st.ahead ?? 0) > 0);
  }
  const generateBtn = panelEl.querySelector('#btn-panel-generate');
  if (generateBtn) {
    generateBtn.disabled = busy;
  }
}

/** Обновляет индикатор операции: крутилка + человеческое название действия. */
export function updatePendingUi() {
  const path = state.panelPath;
  const label = path ? pendingLabel(path) : '';
  const loading = Boolean(path) && isLoading(path);
  panelEl.classList.toggle('panel-busy', Boolean(label) || loading);
  const slot = panelEl.querySelector('[data-slot="panel-pending"]');
  if (slot) {
    slot.textContent = label;
  }
  updateActionButtons(panel());
}

/** Ветка и ahead/behind в шапке панели — обновляются после каждой операции. */
export function renderPanelMeta() {
  const slot = panelEl.querySelector('[data-slot="panel-branch"]');
  if (!slot) {
    return;
  }
  const st = panel();
  const branch = st.isRepo && st.branch ? st.branch : '';
  const up = st.isRepo && st.hasUpstream ? ` · ahead ${st.ahead} · behind ${st.behind}` : '';
  slot.textContent = `${branch}${up}`;
}

/** Применяет пришедший статус к карточке проекта и (если открыта) к панели. */
export function renderStatusFor(path) {
  renderStatusSlot(path);
  if (state.panelPath === path) {
    renderPanelMeta();
    renderPanelSections();
    updatePendingUi();
  }
}

function renderPanelHead() {
  return `<div class="panel-head">
    <button class="btn btn-small" data-action="close-panel">← Назад</button>
    <div class="panel-title">
      <div class="project-name">${esc(projectName(state.panelPath))}</div>
      <div class="panel-meta">
        <span data-slot="panel-branch"></span>
        <span class="panel-pending" data-slot="panel-pending"></span>
        <span class="panel-spinner"></span>
      </div>
    </div>
    <button class="btn btn-primary btn-small" data-action="panel-refresh">Обновить</button>
    <button class="btn btn-small" data-action="open-gitignore" title="Открыть .gitignore репозитория в блокноте">Открыть .gitignore</button>
  </div>`;
}

function renderPanelBody() {
  return `<div class="panel-body">
    <div data-slot="panel-sections"></div>
    <div class="panel-commit">
      <textarea id="commit-message" rows="4" placeholder="Сообщение коммита…">${esc(state.panelMessage)}</textarea>
      <div class="panel-commit-tools">
        <button class="btn btn-small" data-action="commit-backup-stamp" title="Добавить строку вида backup: 2026-03-08 18:12:49">Добавить backup-метку</button>
      </div>
      <div class="panel-actions">
        <span class="panel-hint">Черновик сохраняется автоматически</span>
        <button id="btn-panel-commit" class="btn btn-primary">Коммит</button>
        <button id="btn-panel-push" class="btn">Запушить</button>
      </div>
      <div class="error-banner hidden" data-slot="panel-error"></div>
    </div>
    <div class="generate-panel">
      <div class="generate-panel-head">
        <span class="generate-panel-title">Генерация сообщения</span>
        <span class="generate-spinner hidden" data-slot="generate-spinner"></span>
      </div>
      <div class="generate-model-row">
        <select id="commit-model-select" class="generate-select" title="Модель для генерации"></select>
        <button id="btn-refresh-models" class="btn btn-tiny" title="Обновить список моделей">↻</button>
        <select id="commit-lang-select" class="generate-select generate-select-lang" title="Язык сообщения">
          <option value="ru">RU</option>
          <option value="en">EN</option>
        </select>
      </div>
      <div id="commit-model-hint" class="generate-hint"></div>
      <div id="commit-model-error" class="error-banner hidden"></div>
      <textarea id="generate-notes" rows="2" placeholder="Заметки разработчика (необязательно)…"></textarea>
      <div class="generate-scope">
        <label><input type="radio" name="generate-scope" value="staged" ${state.commitScope === 'staged' ? 'checked' : ''}> Стейдж (<span data-slot="count-staged">0</span>)</label>
        <label><input type="radio" name="generate-scope" value="unstaged" ${state.commitScope === 'unstaged' ? 'checked' : ''}> Остальные (<span data-slot="count-unstaged">0</span>)</label>
        <label><input type="radio" name="generate-scope" value="all" ${state.commitScope === 'all' ? 'checked' : ''}> Все (<span data-slot="count-all">0</span>)</label>
      </div>
      <div class="generate-tokens-info" data-slot="generate-tokens-info">Считаю объём промпта…</div>
      <button id="btn-panel-generate" class="btn">Сгенерировать сообщение</button>
      <div class="generate-result hidden" data-slot="generate-result"></div>
    </div>
    <div class="history-panel">
      <div class="history-head">
        <span class="history-title">История коммитов</span>
        <span class="panel-count" data-slot="history-count"></span>
      </div>
      <div class="history-list" data-slot="history-list">
        <div class="history-empty">Загрузка истории…</div>
      </div>
    </div>
  </div>`;
}

export function renderCommitPanel() {
  panelEl.innerHTML = `${renderPanelHead()}${renderPanelBody()}`;
  renderPanelMeta();
  renderPanelSections();
  updatePendingUi();
}

export function setPanelError(message) {
  const slot = panelEl.querySelector('[data-slot="panel-error"]');
  if (slot) {
    slot.textContent = message || '';
    slot.classList.toggle('hidden', !message);
  }
}

export function showPanel() {
  document.getElementById('project-list').classList.add('hidden');
  document.getElementById('empty-state').classList.add('hidden');
  panelEl.classList.remove('hidden');
}

export function hidePanel() {
  panelEl.classList.add('hidden');
  document.getElementById('project-list').classList.remove('hidden');
}

export function saveMessageSoon() {
  const textarea = panelEl.querySelector('#commit-message');
  if (!textarea) {
    return;
  }
  clearTimeout(state.panelSaveTimer);
  state.panelMessage = textarea.value;
  state.panelSaveTimer = setTimeout(async () => {
    if (!state.panelPath) {
      return;
    }
    try {
      await api.writeCommitMessage(state.panelPath, textarea.value);
    } catch (err) {
      api.logFront(`[writeCommitMessage] ${String(err)}`);
    }
  }, 400);
}

/**
 * Перечитывает статус проекта. Используется кнопкой «Обновить» и после
 * неудачной операции, когда состояние могло измениться частично.
 * Баннер ошибки здесь НЕ сбрасывается — иначе он бы стёр сообщение об ошибке,
 * только что показанное вызывающим кодом.
 */
export async function refreshPanel() {
  const path = state.panelPath;
  if (!path) {
    return;
  }
  setLoading(path, true);
  updateActionButtons(panel());
  let applied = false;
  let failed = false;
  try {
    applied = applySnapshot(await api.getProjectStatus(path));
  } catch (err) {
    const message = String(err);
    failed = true;
    setStatus(path, { isRepo: false, error: message });
    setPanelError(message);
    api.logFront(`[refreshPanel] ${path}: ${message}`);
  } finally {
    setLoading(path, false);
    if (applied || failed) {
      renderStatusFor(path);
    }
  }
}

export function setPendingForPanel(label) {
  const path = state.panelPath;
  if (!path) {
    return;
  }
  setPending(path, label);
  updatePendingUi();
}
