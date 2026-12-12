export const FILES_PAGE_SIZE = 200;

/** Возвращает только видимый срез; полный список и общее количество не меняются. */
export function filePage(files, requestedPage) {
  const pageCount = Math.max(1, Math.ceil(files.length / FILES_PAGE_SIZE));
  const requested = Number.isInteger(requestedPage) ? requestedPage : 1;
  const page = Math.min(Math.max(1, requested), pageCount);
  const start = (page - 1) * FILES_PAGE_SIZE;
  return {
    files: files.slice(start, start + FILES_PAGE_SIZE),
    page,
    pageCount,
  };
}

export function filePageControls(esc, path, scope, page, pageCount) {
  if (pageCount <= 1) {
    return '';
  }
  const shared = `data-action="files-page" data-path="${esc(path)}" data-scope="${esc(scope)}"`;
  return `<div class="files-pagination">
    <button type="button" class="btn btn-tiny" ${shared} data-page="${page - 1}" title="Предыдущая страница"${page === 1 ? ' disabled' : ''}>←</button>
    <span class="files-page-count">Страница ${page} из ${pageCount}</span>
    <button type="button" class="btn btn-tiny" ${shared} data-page="${page + 1}" title="Следующая страница"${page === pageCount ? ' disabled' : ''}>→</button>
  </div>`;
}
