//! Содержимое одного файла с построчным diff для модального окна панели
//! коммита: вид каждой строки (контекст/добавлена/удалена), номера строк в
//! старой и новой версии и сам текст без хвостового перевода строки.

use serde::Serialize;

/// Вид строки в полном построчном diff файла.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffLineKind {
    Context,
    Add,
    Remove,
}

/// Одна строка полного diff. Номер отсутствует, если строки нет в этой версии
/// файла (у добавленной нет старого номера, у удалённой — нового).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

/// Полный diff одного файла. `added`/`removed` считаются по всему файлу ещё до
/// обрезки, поэтому честно показывают объём изменения даже при `truncated`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    /// Прежний путь при переименовании: UI показывает «old → new».
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub binary: bool,
    pub truncated: bool,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<DiffLine>,
}
