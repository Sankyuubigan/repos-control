/**
 * Модальное окно с полным содержимым файла и построчным diff: удалённые строки
 * красные, добавленные зелёные, остальное — контекст. Модуль самодостаточен:
 * разметку создаёт при первом открытии, стили — в diffModal.css.
 */

import * as api from './api.js';
import { state } from './state.js';
import { esc } from './render.js';
import { bindBackdropClose } from './backdrop-close.js';

let backdrop = null;
let bodyEl = null;
let titleEl = null;
let statsEl = null;
let bannerEl = null;
let openPath = '';

const SIGN = { add: '+', remove: '−', context: ' ' };

function ensureModal() {
  if (backdrop) {
    return;
  }
  backdrop = document.createElement('div');
  backdrop.className = 'diff-backdrop hidden';
  backdrop.id = 'diff-backdrop';
  backdrop.innerHTML = `<div class="diff-modal" role="dialog" aria-modal="true">
    <div class="diff-head">
      <div class="diff-head-text">
        <div class="diff-title" data-slot="diff-title"></div>
        <div class="diff-stats" data-slot="diff-stats"></div>
      </div>
      <button type="button" class="btn btn-small" data-action="diff-close">Закрыть</button>
    </div>
    <div class="diff-banner hidden" data-slot="diff-banner"></div>
    <div class="diff-body" data-slot="diff-body"></div>
  </div>`;
  document.body.appendChild(backdrop);
  titleEl = backdrop.querySelector('[data-slot="diff-title"]');
  statsEl = backdrop.querySelector('[data-slot="diff-stats"]');
  bannerEl = backdrop.querySelector('[data-slot="diff-banner"]');
  bodyEl = backdrop.querySelector('[data-slot="diff-body"]');

  bindBackdropClose(backdrop, closeFileDiff);
  backdrop.addEventListener('click', (event) => {
    if (event.target instanceof Element && event.target.closest('[data-action="diff-close"]')) {
      closeFileDiff();
    }
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && !backdrop.classList.contains('hidden')) {
      closeFileDiff();
    }
  }, true);
}

function showModal() {
  backdrop.classList.remove('hidden');
}

export function closeFileDiff() {
  if (backdrop) {
    backdrop.classList.add('hidden');
  }
  openPath = '';
}

function setBanner(text) {
  bannerEl.textContent = text || '';
  bannerEl.classList.toggle('hidden', !text);
}

function setStats(diff) {
  if (!diff || diff.binary) {
    statsEl.textContent = '';
    return;
  }
  statsEl.innerHTML =
    `<span class="diff-stat-add">+${diff.added}</span> ` +
    `<span class="diff-stat-rem">−${diff.removed}</span>`;
}

function lineHtml(line) {
  const oldNo = line.oldLine == null ? '' : String(line.oldLine);
  const newNo = line.newLine == null ? '' : String(line.newLine);
  const sign = SIGN[line.kind] ?? ' ';
  return `<div class="diff-line diff-${esc(line.kind)}">
    <span class="diff-no">${esc(oldNo)}</span>
    <span class="diff-no">${esc(newNo)}</span>
    <span class="diff-sign">${esc(sign)}</span>
    <span class="diff-text">${esc(line.text)}</span>
  </div>`;
}

function renderDiff(diff) {
  if (diff.binary) {
    bodyEl.innerHTML = '<div class="diff-empty">Binary files differ</div>';
    return;
  }
  if (diff.lines.length === 0) {
    bodyEl.innerHTML = '<div class="diff-empty">Нет изменений в этом файле</div>';
    return;
  }
  bodyEl.innerHTML = diff.lines.map(lineHtml).join('');
}

/**
 * Открывает модалку и загружает diff файла в области `scope` ('staged' |
 * 'unstaged'). Панель коммита уже открыта — путь проекта берём из её состояния.
 */
export async function openFileDiff(filePath, scope) {
  const projectPath = state.panelPath;
  if (!projectPath) {
    return;
  }
  ensureModal();
  openPath = filePath;
  titleEl.textContent = filePath;
  statsEl.textContent = '';
  setBanner('');
  bodyEl.innerHTML = '<div class="diff-empty">Загрузка diff…</div>';
  showModal();
  try {
    const diff = await api.getFileDiff(projectPath, filePath, scope);
    if (openPath !== filePath) {
      return;
    }
    if (diff.oldPath) {
      titleEl.textContent = `${diff.oldPath} → ${diff.path}`;
    }
    setStats(diff);
    if (diff.truncated) {
      setBanner(`Показаны первые ${diff.lines.length} строк — файл обрезан.`);
    }
    renderDiff(diff);
  } catch (err) {
    if (openPath !== filePath) {
      return;
    }
    const message = String(err);
    setBanner(message);
    bodyEl.innerHTML = '';
    api.logFront(`[fileDiff] ${filePath}: ${message}`);
  }
}
