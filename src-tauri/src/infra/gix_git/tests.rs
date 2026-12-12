use std::path::PathBuf;

use crate::domain::contracts::{DiffScope, GitWriteApi};
use crate::infra::git2_write::Git2Write;

use super::*;

fn temp_workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "repos-control-status-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git2::Repository::init(&dir).unwrap();
    dir
}

#[test]
fn lossy_converts() {
    assert_eq!(lossy(b"hello"), "hello");
}

/// Регрессия: раньше `status()` отдавал результат из TTL-кэша (10 секунд),
/// поэтому после stage/commit UI показывал состояние «до операции» и
/// выглядел так, будто запись ничего не сделала.
#[test]
fn status_reflects_filesystem_immediately() {
    let workdir = temp_workdir("no-stale-status");
    let gix = GixGit::new();

    let before = gix.status(&workdir).expect("status до записи");
    assert_eq!(before.untracked, 0);

    std::fs::write(workdir.join("new.txt"), "x").expect("создать файл");
    let after_write = gix.status(&workdir).expect("status после создания файла");
    assert_eq!(after_write.untracked, 1, "новый файл обязан быть виден сразу");

    Git2Write
        .stage(&workdir, &["new.txt".to_string()])
        .expect("stage");
    let after_stage = gix.status(&workdir).expect("status после stage");
    assert_eq!(after_stage.staged, 1, "запись обязана быть видна сразу");
    assert_eq!(after_stage.untracked, 0);

    std::fs::write(workdir.join("new.txt"), "changed").expect("изменить файл");
    let after_edit = gix.status(&workdir).expect("status после правки");
    assert_eq!(after_edit.unstaged, 1, "изменение файла обязано быть видно сразу");
    assert_eq!(after_edit.staged, 1);
}

#[test]
fn status_of_unborn_repo_reports_no_upstream() {
    let workdir = temp_workdir("unborn");
    let status = GixGit::new().status(&workdir).expect("status");
    assert!(status.is_repo);
    assert!(!status.has_upstream);
    assert_eq!(status.ahead, 0);
    assert_eq!(status.behind, 0);
    assert_eq!(status.staged, 0);
    assert_eq!(status.unstaged, 0);
    assert_eq!(status.untracked, 0);
    assert!(status.error.is_none());
}

#[test]
fn diff_of_empty_scope_is_empty_string() {
    let workdir = temp_workdir("empty-diff");
    let diff = GixGit::new()
        .collect_diff(&workdir, DiffScope::All)
        .expect("diff");
    assert!(diff.trim().is_empty(), "без изменений diff обязан быть пустым");
}

/// Регрессия: дифф резался по 500 символам и по 500 строкам, поэтому в LLM
/// уходил только первый файл. Все заголовки должны попасть в результат.
#[test]
fn diff_contains_every_changed_file() {
    let workdir = temp_workdir("many-files");
    let gix = GixGit::new();
    let mut names = Vec::new();
    for i in 0..8 {
        let name = format!("file{i}.txt");
        std::fs::write(workdir.join(&name), format!("payload {i}\n")).expect("создать файл");
        names.push(name);
    }
    let paths: Vec<String> = names.clone();
    Git2Write.stage(&workdir, &paths).expect("stage");

    let diff = gix.collect_diff(&workdir, DiffScope::Staged).expect("diff");
    for name in &names {
        assert!(
            diff.contains(&format!("diff --git a/{name} b/{name}")),
            "файл {name} обязан попасть в дифф"
        );
    }
}

#[test]
fn file_diff_reports_unstaged_changes_with_line_numbers() {
    use crate::domain::file_diff::DiffLineKind;

    let workdir = temp_workdir("file-diff-unstaged");
    let gix = GixGit::new();
    std::fs::write(workdir.join("a.txt"), "one\ntwo\n").expect("создать файл");
    Git2Write
        .stage(&workdir, &["a.txt".to_string()])
        .expect("stage");
    std::fs::write(workdir.join("a.txt"), "one\nTWO\n").expect("изменить файл");

    let diff = gix
        .file_diff(&workdir, "a.txt", DiffScope::Unstaged)
        .expect("file diff");
    assert!(!diff.binary);
    assert!(!diff.truncated);
    assert_eq!((diff.added, diff.removed), (1, 1));
    let kinds: Vec<DiffLineKind> = diff.lines.iter().map(|line| line.kind).collect();
    assert_eq!(
        kinds,
        vec![
            DiffLineKind::Context,
            DiffLineKind::Remove,
            DiffLineKind::Add,
        ]
    );
    assert_eq!(diff.lines[0].text, "one");
    assert_eq!(diff.lines[1].text, "two");
    assert_eq!(diff.lines[1].old_line, Some(2));
    assert_eq!(diff.lines[1].new_line, None);
    assert_eq!(diff.lines[2].text, "TWO");
    assert_eq!(diff.lines[2].old_line, None);
    assert_eq!(diff.lines[2].new_line, Some(2));
}

#[test]
fn file_diff_of_staged_new_file_is_all_added() {
    use crate::domain::file_diff::DiffLineKind;

    let workdir = temp_workdir("file-diff-staged");
    let gix = GixGit::new();
    std::fs::write(workdir.join("new.txt"), "x\ny\n").expect("создать файл");
    Git2Write
        .stage(&workdir, &["new.txt".to_string()])
        .expect("stage");

    let diff = gix
        .file_diff(&workdir, "new.txt", DiffScope::Staged)
        .expect("file diff");
    assert_eq!((diff.added, diff.removed), (2, 0));
    assert!(diff
        .lines
        .iter()
        .all(|line| line.kind == DiffLineKind::Add));
}

#[test]
fn file_diff_of_binary_file_is_flagged() {
    let workdir = temp_workdir("file-diff-binary");
    let gix = GixGit::new();
    std::fs::write(workdir.join("bin.dat"), [1u8, 0, 2, 3]).expect("создать файл");
    Git2Write
        .stage(&workdir, &["bin.dat".to_string()])
        .expect("stage");
    std::fs::write(workdir.join("bin.dat"), [1u8, 0, 9, 9]).expect("изменить файл");

    let diff = gix
        .file_diff(&workdir, "bin.dat", DiffScope::Unstaged)
        .expect("file diff");
    assert!(diff.binary, "файл с NUL-байтом обязан быть бинарным");
    assert!(diff.lines.is_empty());
    assert_eq!((diff.added, diff.removed), (0, 0));
}

#[test]
fn file_diff_truncates_at_line_limit() {
    use crate::infra::gix_git::file_diff::MAX_DIFF_LINES;

    let workdir = temp_workdir("file-diff-truncated");
    let gix = GixGit::new();
    let content: String = (0..MAX_DIFF_LINES + 5)
        .map(|i| format!("line {i}\n"))
        .collect();
    std::fs::write(workdir.join("big.txt"), content).expect("создать файл");

    let diff = gix
        .file_diff(&workdir, "big.txt", DiffScope::Unstaged)
        .expect("file diff");
    assert!(diff.truncated, "файл длиннее лимита обязан быть обрезан");
    assert_eq!(diff.lines.len(), MAX_DIFF_LINES);
    assert_eq!(diff.added, MAX_DIFF_LINES + 5, "счётчик до обрезки честный");
}

#[test]
fn file_diff_of_unknown_path_errors() {
    let workdir = temp_workdir("file-diff-missing");
    let err = GixGit::new()
        .file_diff(&workdir, "nope.txt", DiffScope::Unstaged)
        .expect_err("должна быть ошибка");
    assert!(err.to_string().contains("не найден"), "получено: {err}");
}

/// Регрессия: удалённые файлы выкидывались фильтром
/// `.filter(|c| c.kind != ChangeKind::Removed)`, хотя `render_file_diff`
/// умеет форматировать `deleted file mode`.
#[test]
fn diff_contains_deleted_files() {
    let workdir = temp_workdir("deleted-file");
    let gix = GixGit::new();
    std::fs::write(workdir.join("gone.txt"), "was here\n").expect("создать файл");
    Git2Write
        .stage(&workdir, &["gone.txt".to_string()])
        .expect("stage");

    std::fs::remove_file(workdir.join("gone.txt")).expect("удалить файл");

    let diff = gix
        .collect_diff(&workdir, DiffScope::Unstaged)
        .expect("diff");
    assert!(
        diff.contains("diff --git a/gone.txt b/gone.txt"),
        "удалённый файл обязан попасть в дифф, получено: {diff}"
    );
}

/// Staged-переименование в промпте генерации обязано выглядеть как rename,
/// а не как «удалён + добавлен»: иначе LLM описывает его неправильно.
#[test]
fn staged_rename_diff_has_rename_header() {
    let workdir = temp_workdir("rename-header");
    let gix = GixGit::new();
    std::fs::write(workdir.join("old.txt"), "line one\nline two\n").expect("создать файл");
    Git2Write
        .stage(&workdir, &["old.txt".to_string()])
        .expect("stage");
    Git2Write.commit(&workdir, "init").expect("commit");

    std::fs::rename(workdir.join("old.txt"), workdir.join("new.txt")).expect("rename");
    Git2Write
        .stage(&workdir, &["old.txt".to_string(), "new.txt".to_string()])
        .expect("stage rename");

    let diff = gix.collect_diff(&workdir, DiffScope::Staged).expect("diff");
    assert!(diff.contains("rename from old.txt"), "нет rename from: {diff}");
    assert!(diff.contains("rename to new.txt"), "нет rename to: {diff}");
    assert!(
        !diff.contains("new file mode"),
        "rename не должен быть new file: {diff}"
    );
}

/// Модалка diff по переименованному файлу сравнивает содержимое старого
/// файла с новым и отдаёт old_path для заголовка «old → new».
#[test]
fn file_diff_of_renamed_file_compares_old_content() {
    let workdir = temp_workdir("rename-file-diff");
    let gix = GixGit::new();
    std::fs::write(workdir.join("old.txt"), "a\nb\nc\n").expect("создать файл");
    Git2Write
        .stage(&workdir, &["old.txt".to_string()])
        .expect("stage");
    Git2Write.commit(&workdir, "init").expect("commit");

    std::fs::rename(workdir.join("old.txt"), workdir.join("new.txt")).expect("rename");
    std::fs::write(workdir.join("new.txt"), "a\nB\nc\n").expect("правка после rename");

    let diff = gix
        .file_diff(&workdir, "new.txt", DiffScope::Unstaged)
        .expect("file diff");
    assert_eq!(diff.old_path.as_deref(), Some("old.txt"));
    assert_eq!(
        (diff.added, diff.removed),
        (1, 1),
        "сравнение с содержимым старого файла"
    );
}

#[test]
fn large_untracked_tree_stays_complete() {
    let workdir = temp_workdir("large-untracked");
    for index in 0..7000 {
        let dir = workdir.join(format!("target/section-{}", index / 250));
        std::fs::create_dir_all(&dir).expect("создать каталог");
        let path = format!("file-{index:05}.txt");
        std::fs::write(dir.join(path), format!("содержимое {index}\n")).expect("создать файл");
    }

    let started = Instant::now();
    let status = GixGit::new().status(&workdir).expect("status large repo");
    let elapsed = started.elapsed();
    assert_eq!(status.untracked, 7000);
    assert_eq!(status.unstaged_files.len(), 7000);
    assert_eq!(status.changed_files.len(), 7000);
    assert!(status.staged_files.is_empty());
    assert_eq!(
        status.unstaged_files.first().map(|file| file.path.as_str()),
        Some("target/section-0/file-00000.txt")
    );
    assert_eq!(
        status.unstaged_files.last().map(|file| file.path.as_str()),
        Some("target/section-9/file-02499.txt")
    );
    assert!(status
        .unstaged_files
        .iter()
        .any(|file| file.path == "target/section-27/file-06999.txt"));
    println!("7000 untracked files: status completed in {elapsed:?}");
}
