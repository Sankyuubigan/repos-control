/**
 * Единая точка записи содержимого DOM-слотов.
 *
 * Браузер не генерирует `click`, если между `mousedown` и `mouseup` узел
 * кнопки был уничтожен перерисовкой. Поэтому запись сюда идёт с двумя
 * защитами:
 *
 * 1. HTML, совпадающий с уже записанным, в DOM не пишется — фоновые обновления
 *    «того же состояния» не трогают живые кнопки.
 * 2. Пока кнопка мыши зажата, изменённый HTML откладывается и применяется
 *    после `mouseup` (или потери фокуса окна) — клик всегда завершается на
 *    том же узле, на котором начался.
 */

/** Последний записанный HTML слота (WeakMap — не держит узлы живыми). */
const lastHtml = new WeakMap();

/** Отложенные записи: слот -> HTML, который нужно применить после mouseup. */
const deferred = new Map();

let pointerDown = false;
let listenersBound = false;

function writeNow(el, html) {
  lastHtml.set(el, html);
  el.innerHTML = html;
}

function flushDeferred() {
  if (deferred.size === 0) {
    return;
  }
  const items = Array.from(deferred);
  deferred.clear();
  for (const [el, html] of items) {
    if (el.isConnected) {
      writeNow(el, html);
    }
  }
}

function onMouseDown() {
  pointerDown = true;
}

function onMouseUp() {
  pointerDown = false;
  flushDeferred();
}

function onWindowBlur() {
  // mouseup мог не прийти (отпустили вне окна) — не держим записи вечно.
  pointerDown = false;
  flushDeferred();
}

function bindListeners() {
  if (listenersBound) {
    return;
  }
  listenersBound = true;
  document.addEventListener('mousedown', onMouseDown, true);
  document.addEventListener('mouseup', onMouseUp, true);
  window.addEventListener('blur', onWindowBlur);
}

/**
 * Записывает HTML в слот, если он отличается от текущего. Во время зажатой
 * кнопки мыши запись откладывается до mouseup.
 */
export function setSlotHtml(el, html) {
  if (!el) {
    return;
  }
  bindListeners();
  if (lastHtml.get(el) === html) {
    return;
  }
  if (pointerDown) {
    deferred.set(el, html);
    return;
  }
  writeNow(el, html);
}
