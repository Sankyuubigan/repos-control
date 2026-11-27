//! Полный построчный diff одного файла для модального окна: весь текст файла,
//! где у каждой строки есть вид (контекст/добавлена/удалена) и номера в старой
//! и новой версии. Алгоритм diff тот же, что у `collect_diff` (imara-diff
//! Histogram через gix), меняется только способ сборки результата.

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{bail, Result};
use gix::diff::blob::{diff_with_slider_heuristics, Algorithm, InternedInput};

use crate::domain::contracts::DiffScope;
use crate::domain::file_diff::{DiffLine, DiffLineKind, FileDiff};
use crate::domain::project::FileChange;

use super::diff::{entries_for_scope, looks_binary, read_after, read_before};
use super::lossy;
use super::snapshot::Snapshot;

/// Потолок строк, отдаваемых в UI: защищает WebView от многомегабайтного HTML.
pub(super) const MAX_DIFF_LINES: usize = 20_000;
/// Потолок суммарного размера «до + после». Крупнее — честная ошибка, а не
/// молчаливая обрезка: на таком объёме окно всё равно бесполезно.
pub(super) const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn file_diff(
    repo: &gix::Repository,
    snap: &Snapshot,
    file_path: &str,
    scope: DiffScope,
    interrupt: &AtomicBool,
    deadline: Instant,
) -> Result<FileDiff> {
    super::check_deadline(interrupt, deadline, "file diff")?;
    if file_path.is_empty() {
        bail!("Путь файла пуст");
    }
    let entry = find_entry(snap, file_path, scope)?;
    let before = read_before(repo, entry);
    let after = read_after(repo, entry)?;

    if looks_binary(&before) || looks_binary(&after) {
        return Ok(FileDiff {
            path: entry.path.clone(),
            old_path: entry.old_path.clone(),
            binary: true,
            truncated: false,
            added: 0,
            removed: 0,
            lines: Vec::new(),
        });
    }

    let total = before.len() + after.len();
    if total > MAX_TOTAL_BYTES {
        bail!(
            "Файл слишком большой для отображения: {:.1} МБ (лимит {} МБ)",
            total as f64 / (1024.0 * 1024.0),
            MAX_TOTAL_BYTES / (1024 * 1024)
        );
    }

    let (mut lines, added, removed) = build_lines(&before, &after);
    let truncated = lines.len() > MAX_DIFF_LINES;
    if truncated {
        lines.truncate(MAX_DIFF_LINES);
        log::info!(
            "file-diff {}: обрезано до {MAX_DIFF_LINES} строк",
            entry.path
        );
    }
    Ok(FileDiff {
        path: entry.path.clone(),
        old_path: entry.old_path.clone(),
        binary: false,
        truncated,
        added,
        removed,
        lines,
    })
}

/// Ищет запись снапшота строго в пределах запрошенной области: один и тот же
/// путь может быть и в индексе, и в рабочей копии, и diff у них разный.
fn find_entry<'a>(
    snap: &'a Snapshot,
    file_path: &str,
    scope: DiffScope,
) -> Result<&'a FileChange> {
    let found = entries_for_scope(snap, scope)
        .into_iter()
        .find(|entry| entry.path == file_path);
    found.ok_or_else(|| {
        anyhow::anyhow!("Файл не найден среди изменений: {file_path} (статус устарел?)")
    })
}

/// Собирает полный diff обходом хунков: строки между хунками — контекст,
/// внутри — сначала удалённые, затем добавленные.
fn build_lines(before: &[u8], after: &[u8]) -> (Vec<DiffLine>, usize, usize) {
    let input = InternedInput::new(before, after);
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    let mut lines: Vec<DiffLine> = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut old_pos = 0u32;
    let mut new_pos = 0u32;

    for hunk in diff.hunks() {
        push_context(&input, old_pos..hunk.before.start, &mut old_pos, &mut new_pos, &mut lines);
        for token in &input.before[hunk.before.start as usize..hunk.before.end as usize] {
            lines.push(DiffLine {
                kind: DiffLineKind::Remove,
                old_line: Some(old_pos + 1),
                new_line: None,
                text: line_text(input.interner[*token]),
            });
            old_pos += 1;
            removed += 1;
        }
        for token in &input.after[hunk.after.start as usize..hunk.after.end as usize] {
            lines.push(DiffLine {
                kind: DiffLineKind::Add,
                old_line: None,
                new_line: Some(new_pos + 1),
                text: line_text(input.interner[*token]),
            });
            new_pos += 1;
            added += 1;
        }
    }
    let before_len = input.before.len() as u32;
    push_context(&input, old_pos..before_len, &mut old_pos, &mut new_pos, &mut lines);
    (lines, added, removed)
}

/// Строки без изменений: номер есть и в старой, и в новой версии.
fn push_context<'a>(
    input: &InternedInput<&'a [u8]>,
    range: std::ops::Range<u32>,
    old_pos: &mut u32,
    new_pos: &mut u32,
    lines: &mut Vec<DiffLine>,
) {
    for index in range {
        lines.push(DiffLine {
            kind: DiffLineKind::Context,
            old_line: Some(index + 1),
            new_line: Some(*new_pos + 1),
            text: line_text(input.interner[input.before[index as usize]]),
        });
        *old_pos = index + 1;
        *new_pos += 1;
    }
}

/// Токен imara-diff — строка вместе с переводом строки; в UI перевод не нужен.
fn line_text(token: &[u8]) -> String {
    let without_lf = token.strip_suffix(b"\n").unwrap_or(token);
    let without_crlf = without_lf.strip_suffix(b"\r").unwrap_or(without_lf);
    lossy(without_crlf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(lines: &[DiffLine]) -> Vec<(&str, Option<u32>, Option<u32>, DiffLineKind)> {
        lines
            .iter()
            .map(|line| {
                (
                    line.text.as_str(),
                    line.old_line,
                    line.new_line,
                    line.kind,
                )
            })
            .collect()
    }

    #[test]
    fn modification_has_context_remove_and_add() {
        let (lines, added, removed) = build_lines(b"a\nb\nc\n", b"a\nB\nc\n");
        assert_eq!((added, removed), (1, 1));
        assert_eq!(
            texts(&lines),
            vec![
                ("a", Some(1), Some(1), DiffLineKind::Context),
                ("b", Some(2), None, DiffLineKind::Remove),
                ("B", None, Some(2), DiffLineKind::Add),
                ("c", Some(3), Some(3), DiffLineKind::Context),
            ]
        );
    }

    #[test]
    fn new_file_is_all_added() {
        let (lines, added, removed) = build_lines(b"", b"x\ny\n");
        assert_eq!((added, removed), (2, 0));
        assert!(lines.iter().all(|line| line.kind == DiffLineKind::Add));
        assert_eq!(lines[0].new_line, Some(1));
        assert_eq!(lines[1].new_line, Some(2));
    }

    #[test]
    fn removed_file_is_all_removed() {
        let (lines, added, removed) = build_lines(b"x\ny\n", b"");
        assert_eq!((added, removed), (0, 2));
        assert!(lines.iter().all(|line| line.kind == DiffLineKind::Remove));
        assert_eq!(lines[0].old_line, Some(1));
    }

    #[test]
    fn missing_trailing_newline_keeps_text_clean() {
        let (lines, added, removed) = build_lines(b"a\nb", b"a\nB");
        assert_eq!((added, removed), (1, 1));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].text, "b");
        assert_eq!(lines[1].kind, DiffLineKind::Remove);
        assert_eq!(lines[2].text, "B");
        assert_eq!(lines[2].kind, DiffLineKind::Add);
    }

    #[test]
    fn crlf_suffix_is_stripped() {
        let (lines, _, _) = build_lines(b"a\r\n", b"a\r\n");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "a");
    }

    #[test]
    fn identical_content_is_all_context() {
        let (lines, added, removed) = build_lines(b"a\nb\n", b"a\nb\n");
        assert_eq!((added, removed), (0, 0));
        assert!(lines.iter().all(|line| line.kind == DiffLineKind::Context));
    }
}
