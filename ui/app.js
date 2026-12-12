import * as api from './api.js';
import {
  state,
  setProjects,
  setStatus,
  setLoading,
  applySnapshot,
  forgetProject,
  setFilePage,
} from './state.js';
import {
  renderProjectList,
  renderStatusSlot,
  renderFilesSlot,
  renderStatusBar,
  showModal,
  hideModal,
  projectName,
} from './render.js';
import {
  bindCommitPanelHandlers,
  openCommitPanel,
  renderStatusFor,
} from './commitPanel.js';
import { refreshEstimate } from './generatePanel.js';

window.addEventListener('error', (event) => {
  api.logFront(`[global-error] ${event.message} @ ${event.filename}:${event.lineno}`);
});

window.addEventListener('unhandledrejection', (event) => {
  const reason = event.reason;
  const text = reason instanceof Error ? (reason.stack || reason.message) : String(reason);
  api.logFront(`[unhandledrejection] ${text}`);
});

/**
 * Статус пришёл из фонового watcher-а. Устаревшее чтение (seq меньше уже
 * применённого) игнорируем — иначе поздний ответ перерисовал бы панель
 * состоянием «до операции».
 */
function onStatusChanged(snapshot) {
  if (!applySnapshot(snapshot)) {
    api.logFront(`[status-changed] ${snapshot?.path}: устаревший seq=${snapshot?.seq}, игнор`);
    return;
  }
  setLoading(snapshot.path, false);
  renderStatusFor(snapshot.path);
  if (state.panelPath === snapshot.path) {
    void refreshEstimate();
  }
}

async function refreshStatuses() {
  const paths = state.projects.map((p) => p.path);
  paths.forEach((path) => setLoading(path, true));
  renderProjectList();
  await Promise.all(
    paths.map(async (path) => {
      let applied = false;
      let failed = false;
      try {
        applied = applySnapshot(await api.getProjectStatus(path));
      } catch (err) {
        const message = String(err);
        failed = true;
        api.logFront(`[refreshStatuses] ${path}: ${message}`);
        setStatus(path, { isRepo: false, error: message });
      } finally {
        setLoading(path, false);
        if (applied || failed) {
          renderStatusFor(path);
        }
      }
    }),
  );
}

/** Идёт ли сейчас полный цикл обновления (защита от наложения циклов). */
let refreshing = false;
/** Пока цикл идёт, пришёл ещё один запрос — повторить его после завершения. */
let refreshQueued = false;

async function refreshAll() {
  if (refreshing) {
    refreshQueued = true;
    return;
  }
  refreshing = true;
  renderStatusBar(true);
  try {
    setProjects(await api.listProjects());
    // Панель использует тот же свежий snapshot, что и её карточка.
    await refreshStatuses();
  } catch (err) {
    api.logFront(`[refreshAll] ${String(err)}`);
  } finally {
    refreshing = false;
    renderStatusBar(false);
    if (refreshQueued) {
      refreshQueued = false;
      void refreshAll();
    }
  }
}

async function onAddProject() {
  try {
    const path = await api.pickProjectFolder();
    if (!path) {
      return;
    }
    await api.addProject(path);
    await refreshAll();
  } catch (err) {
    showModal('Ошибка', String(err));
  }
}

async function onMoveProject(path, delta) {
  const index = state.projects.findIndex((p) => p.path === path);
  const next = index + delta;
  if (index < 0 || next < 0 || next >= state.projects.length) {
    return;
  }
  const previous = state.projects.slice();
  const [moved] = state.projects.splice(index, 1);
  state.projects.splice(next, 0, moved);
  renderProjectList();
  try {
    await api.reorderProjects(state.projects.map((p) => p.path));
  } catch (err) {
    state.projects = previous;
    renderProjectList();
    showModal('Ошибка', String(err));
  }
}

async function onRemoveProject(path) {
  if (!window.confirm(`Удалить проект «${path}» из списка?`)) {
    return;
  }
  try {
    await api.removeProject(path);
    forgetProject(path);
    await refreshAll();
  } catch (err) {
    showModal('Ошибка', String(err));
  }
}

async function onListClick(event) {
  const btn = event.target.closest('button[data-action]');
  if (!btn) {
    return;
  }
  const path = btn.dataset.path;
  switch (btn.dataset.action) {
    case 'move-up':
      onMoveProject(path, -1);
      break;
    case 'move-down':
      onMoveProject(path, 1);
      break;
    case 'open-panel':
      openCommitPanel(path);
      break;
    case 'remove':
      onRemoveProject(path);
      break;
    case 'toggle-files':
      if (state.filesOpen.has(path)) {
        state.filesOpen.delete(path);
      } else {
        state.filesOpen.add(path);
      }
      renderFilesSlot(path);
      break;
    case 'files-page':
      setFilePage(path, btn.dataset.scope, Number(btn.dataset.page));
      renderFilesSlot(path);
      break;
  }
}

function onTopBarClick(event) {
  switch (event.target.id) {
    case 'btn-refresh':
      refreshAll();
      break;
    case 'btn-push-all':
      onPushAll();
      break;
    case 'btn-add':
      onAddProject();
      break;
  }
}

const PUSH_ALL_LABEL = 'Пуш всех';

/**
 * Массовый бэкап-пуш: на время операции на месте кнопки — крутилка. Каждый
 * пункт отчёта несёт свежий статус, поэтому бейджи обновляются сразу, а итог
 * показывается модалом. Ошибки конкретных проектов приходят внутри пунктов
 * отчёта (и уже залогированы на бэкенде), падение самой команды — отдельно.
 */
async function onPushAll() {
  const btn = document.getElementById('btn-push-all');
  if (!btn || btn.disabled) {
    return;
  }
  btn.disabled = true;
  btn.innerHTML = '<span class="card-spinner"></span>';
  try {
    const report = await api.pushAllChanges();
    for (const entry of report) {
      if (applySnapshot(entry.snapshot)) {
        renderStatusFor(entry.snapshot.path);
      }
    }
    showModal('Пуш всех', buildPushAllSummary(report));
  } catch (err) {
    api.logFront(`[pushAllChanges] ${String(err)}`);
    showModal('Ошибка пуша', String(err));
  } finally {
    btn.disabled = false;
    btn.textContent = PUSH_ALL_LABEL;
  }
}

function buildPushAllSummary(report) {
  const lines = report.map((entry) => {
    const name = projectName(entry.snapshot.path);
    switch (entry.item.outcome) {
      case 'pushed':
        return `+ ${name}: отправлено в origin (ahead ${entry.item.aheadBefore})`;
      case 'nothingToPush':
        return `- ${name}: нет ahead-коммитов`;
      case 'notRepo':
        return `- ${name}: не git-репозиторий`;
      default:
        return `x ${name}: ${entry.item.message}`;
    }
  });
  return lines.join('\n') || 'Нет добавленных проектов.';
}

function onTabClick(event) {
  const btn = event.target.closest('.tab-btn');
  if (!btn || btn.classList.contains('active')) {
    return;
  }
  const tab = btn.dataset.tab;
  state.activeTab = tab;
  document.querySelectorAll('.tab-btn').forEach((b) => {
    b.classList.toggle('active', b.dataset.tab === tab);
  });
  document.querySelectorAll('.tab-pane').forEach((pane) => {
    pane.classList.toggle('hidden', pane.id !== `tab-${tab}`);
  });
}

function onModalClick(event) {
  switch (event.target.id) {
    case 'btn-close':
    case 'btn-copy': {
      if (event.target.id === 'btn-copy') {
        const body = document.getElementById('modal-body').textContent;
        navigator.clipboard?.writeText(body).catch(() => {});
      }
      hideModal();
      break;
    }
  }
}

document.addEventListener('DOMContentLoaded', async () => {
  document.getElementById('project-list').addEventListener('click', onListClick);
  document.querySelector('.topbar-actions').addEventListener('click', onTopBarClick);
  document.querySelector('.tabbar').addEventListener('click', onTabClick);
  bindCommitPanelHandlers();
  document.getElementById('modal-backdrop').addEventListener('click', (event) => {
    if (event.target === event.currentTarget) {
      hideModal();
    }
  });
  document.getElementById('modal-actions').addEventListener('click', onModalClick);

  api.listenStatusChanged(onStatusChanged);

  // Возврат к окну — момент, когда пользователь точно ждёт актуальных данных
  // (он что-то делал в редакторе/терминале). Обновляем сразу, без кнопки.
  window.addEventListener('focus', () => {
    api.logFront('[focus] перечитываю статусы');
    refreshAll();
  });

  await refreshAll();
});
