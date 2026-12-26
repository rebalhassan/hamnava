use super::*;
use crate::error::ToolsError;
use crate::paths::PathGuard;
use std::path::Path;

fn guard_for(root: &Path) -> PathGuard {
    PathGuard::new(vec![root.to_path_buf()], vec![])
}

fn setup() -> (tempfile::TempDir, PathGuard) {
    let dir = tempfile::tempdir().unwrap();
    let guard = guard_for(dir.path());
    (dir, guard)
}

fn utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let mut out = if little_endian {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for unit in text.encode_utf16() {
        let bytes = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        out.extend_from_slice(&bytes);
    }
    out
}

async fn read_all(guard: &PathGuard, path: &str) -> (String, usize, usize) {
    let mut text = String::new();
    let mut offset = 0usize;
    let mut pages = 0usize;
    let mut total;
    loop {
        let page = read_file(guard, path, offset).await.unwrap();
        total = page.total_chars;
        text.push_str(&page.text);
        pages += 1;
        match page.next_offset {
            Some(next) => {
                assert!(next > offset, "next_offset must advance");
                offset = next;
            }
            None => break,
        }
        assert!(pages < 10_000, "paging did not terminate");
    }
    (text, pages, total)
}

#[tokio::test]
async fn list_is_sorted_and_reports_kind_and_size() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("b.txt"), "12345").unwrap();
    std::fs::write(dir.path().join("a.txt"), "1").unwrap();
    std::fs::create_dir(dir.path().join("c_dir")).unwrap();

    let entries = list_dir(&guard, ".").await.unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.txt", "c_dir"]);
    assert!(!entries[0].is_dir);
    assert_eq!(entries[1].size, 5);
    assert!(entries[2].is_dir);
}

#[tokio::test]
async fn list_is_capped_at_the_maximum_and_keeps_the_sorted_head() {
    let (dir, guard) = setup();
    let count = MAX_DIR_ENTRIES + 25;
    for i in 0..count {
        std::fs::write(dir.path().join(format!("f{i:05}.txt")), "").unwrap();
    }
    let entries = list_dir(&guard, ".").await.unwrap();
    assert_eq!(entries.len(), MAX_DIR_ENTRIES);
    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(names[0], "f00000.txt");
}

#[tokio::test]
async fn list_of_a_file_is_not_a_directory_and_of_a_missing_path_is_not_found() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("a.txt"), "x").unwrap();
    assert!(matches!(
        list_dir(&guard, "a.txt").await,
        Err(ToolsError::NotADirectory)
    ));
    assert!(matches!(
        list_dir(&guard, "missing").await,
        Err(ToolsError::NotFound)
    ));
}

#[tokio::test]
async fn read_pages_join_back_to_the_original_and_the_last_has_no_next_offset() {
    let (dir, guard) = setup();
    let original: String = (0..(PAGE_CHARS * 2 + 123))
        .map(|i| char::from(b'a' + u8::try_from(i % 26).unwrap()))
        .collect();
    std::fs::write(dir.path().join("big.txt"), &original).unwrap();

    let (joined, pages, total) = read_all(&guard, "big.txt").await;
    assert_eq!(joined, original);
    assert_eq!(pages, 3);
    assert_eq!(total, original.chars().count());

    let first = read_file(&guard, "big.txt", 0).await.unwrap();
    assert_eq!(first.text.chars().count(), PAGE_CHARS);
    assert_eq!(first.next_offset, Some(PAGE_CHARS));
}

#[tokio::test]
async fn a_small_file_is_one_page_with_no_next_offset() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("s.txt"), "hello").unwrap();
    let page = read_file(&guard, "s.txt", 0).await.unwrap();
    assert_eq!(page.text, "hello");
    assert_eq!(page.next_offset, None);
    assert_eq!(page.total_chars, 5);
}

#[tokio::test]
async fn a_page_never_splits_a_multibyte_character() {
    let (dir, guard) = setup();
    let original: String = "é€😀日".chars().cycle().take(PAGE_CHARS * 2 + 7).collect();
    std::fs::write(dir.path().join("m.txt"), &original).unwrap();

    let first = read_file(&guard, "m.txt", 0).await.unwrap();
    assert_eq!(first.text.chars().count(), PAGE_CHARS);
    assert_eq!(first.next_offset, Some(PAGE_CHARS));
    assert_eq!(first.total_chars, original.chars().count());

    let (joined, _, _) = read_all(&guard, "m.txt").await;
    assert_eq!(joined, original);
}

#[tokio::test]
async fn an_offset_past_the_end_returns_an_empty_last_page_not_a_panic() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("s.txt"), "hello").unwrap();
    for offset in [5usize, 6, 1_000_000, usize::MAX] {
        let page = read_file(&guard, "s.txt", offset).await.unwrap();
        assert_eq!(page.text, "", "offset {offset}");
        assert_eq!(page.next_offset, None, "offset {offset}");
        assert_eq!(page.total_chars, 5);
    }
}

#[tokio::test]
async fn a_utf8_bom_is_stripped() {
    let (dir, guard) = setup();
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice("héllo".as_bytes());
    std::fs::write(dir.path().join("bom.txt"), bytes).unwrap();
    let page = read_file(&guard, "bom.txt", 0).await.unwrap();
    assert_eq!(page.text, "héllo");
    assert_eq!(page.total_chars, 5);
}

#[tokio::test]
async fn utf16_with_a_bom_is_decoded_in_both_byte_orders() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("le.txt"), utf16("héllo 😀", true)).unwrap();
    std::fs::write(dir.path().join("be.txt"), utf16("héllo 😀", false)).unwrap();
    for name in ["le.txt", "be.txt"] {
        let page = read_file(&guard, name, 0).await.unwrap();
        assert_eq!(page.text, "héllo 😀", "{name}");
    }
}

#[tokio::test]
async fn a_binary_file_is_not_text_and_an_oversized_file_is_too_large() {
    let (dir, guard) = setup();
    std::fs::write(
        dir.path().join("bin.dat"),
        [0u8, 159, 146, 150, 0xFF, 0xFE, 0x00],
    )
    .unwrap();
    // Invalid UTF-8 without a UTF-16 BOM.
    std::fs::write(dir.path().join("latin.txt"), [b'a', 0xE9, b'b']).unwrap();
    assert!(matches!(
        read_file(&guard, "bin.dat", 0).await,
        Err(ToolsError::NotText)
    ));
    assert!(matches!(
        read_file(&guard, "latin.txt", 0).await,
        Err(ToolsError::NotText)
    ));

    let huge = vec![b'a'; usize::try_from(MAX_READ_BYTES).unwrap() + 1];
    std::fs::write(dir.path().join("huge.txt"), huge).unwrap();
    assert!(matches!(
        read_file(&guard, "huge.txt", 0).await,
        Err(ToolsError::TooLarge { .. })
    ));
}

#[tokio::test]
async fn reading_a_directory_or_a_missing_file_fails_clearly() {
    let (dir, guard) = setup();
    std::fs::create_dir(dir.path().join("d")).unwrap();
    assert!(matches!(
        read_file(&guard, "d", 0).await,
        Err(ToolsError::NotAFile)
    ));
    assert!(matches!(
        read_file(&guard, "nope.txt", 0).await,
        Err(ToolsError::NotFound)
    ));
}

#[tokio::test]
async fn find_by_name_is_case_insensitive_relative_and_sorted() {
    let (dir, guard) = setup();
    std::fs::create_dir_all(dir.path().join("sub").join("deep")).unwrap();
    std::fs::write(dir.path().join("Report.TXT"), "x").unwrap();
    std::fs::write(dir.path().join("sub").join("my-report.md"), "x").unwrap();
    std::fs::write(dir.path().join("sub").join("deep").join("REPORT2"), "x").unwrap();
    std::fs::write(dir.path().join("other.txt"), "x").unwrap();

    let found = find_files(&guard, ".", Some("report"), None).await.unwrap();
    assert_eq!(
        found,
        ["Report.TXT", "sub/deep/REPORT2", "sub/my-report.md"]
    );
}

#[tokio::test]
async fn find_by_content_is_case_insensitive_and_skips_binary_and_oversized_files() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("a.txt"), "The Needle is here").unwrap();
    std::fs::write(dir.path().join("b.txt"), "nothing").unwrap();
    let mut bin = vec![0u8, 0xFF, 0xFE, 0x80];
    bin.extend_from_slice(b"needle");
    std::fs::write(dir.path().join("c.bin"), bin).unwrap();
    let mut big = b"needle ".to_vec();
    big.resize(usize::try_from(MAX_READ_BYTES).unwrap() + 10, b'x');
    std::fs::write(dir.path().join("d.txt"), big).unwrap();

    let found = find_files(&guard, ".", None, Some("NEEDLE")).await.unwrap();
    assert_eq!(found, ["a.txt"]);
}

#[tokio::test]
async fn find_with_name_and_text_requires_both() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("notes.txt"), "alpha").unwrap();
    std::fs::write(dir.path().join("notes2.txt"), "beta").unwrap();
    std::fs::write(dir.path().join("other.txt"), "alpha").unwrap();
    let found = find_files(&guard, ".", Some("notes"), Some("alpha"))
        .await
        .unwrap();
    assert_eq!(found, ["notes.txt"]);
}

#[tokio::test]
async fn find_results_are_capped() {
    let (dir, guard) = setup();
    for i in 0..(MAX_FIND_RESULTS + 20) {
        std::fs::write(dir.path().join(format!("m{i:04}.txt")), "").unwrap();
    }
    let found = find_files(&guard, ".", Some("m"), None).await.unwrap();
    assert_eq!(found.len(), MAX_FIND_RESULTS);
}

#[tokio::test]
async fn write_new_creates_a_file_and_refuses_an_existing_one() {
    let (dir, guard) = setup();
    let path = write_new(&guard, "new.txt", "hello").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    assert_eq!(
        std::fs::canonicalize(dir.path().join("new.txt")).unwrap(),
        std::fs::canonicalize(&path).unwrap()
    );

    let err = write_new(&guard, "new.txt", "other").await.unwrap_err();
    assert!(matches!(err, ToolsError::AlreadyExists));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("new.txt")).unwrap(),
        "hello"
    );
}

#[tokio::test]
async fn write_new_leaves_no_temp_file_behind() {
    let (dir, guard) = setup();
    write_new(&guard, "only.txt", "x").await.unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["only.txt"]);
}

#[tokio::test]
async fn overwrite_replaces_an_existing_file_and_requires_it_to_exist() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("f.txt"), "old").unwrap();
    overwrite(&guard, "f.txt", "new").await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "new"
    );

    let err = overwrite(&guard, "absent.txt", "x").await.unwrap_err();
    assert!(matches!(err, ToolsError::NotFound));
    assert!(!dir.path().join("absent.txt").exists());
}

#[tokio::test]
async fn content_over_the_write_limit_is_too_large_and_nothing_is_written() {
    let (dir, guard) = setup();
    let big = "a".repeat(usize::try_from(MAX_WRITE_BYTES).unwrap() + 1);
    let err = write_new(&guard, "big.txt", &big).await.unwrap_err();
    assert!(matches!(err, ToolsError::TooLarge { .. }));
    assert!(!dir.path().join("big.txt").exists());

    std::fs::write(dir.path().join("f.txt"), "keep").unwrap();
    let err = overwrite(&guard, "f.txt", &big).await.unwrap_err();
    assert!(matches!(err, ToolsError::TooLarge { .. }));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("f.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn writes_outside_the_grant_are_refused() {
    let (_dir, guard) = setup();
    let err = write_new(&guard, "../escape.txt", "x").await.unwrap_err();
    assert!(matches!(err, ToolsError::OutsideGrantedFolders));
}

#[tokio::test]
async fn edit_replaces_exactly_one_occurrence() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("e.txt"), "alpha beta gamma").unwrap();
    edit(&guard, "e.txt", "beta", "BETA").await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("e.txt")).unwrap(),
        "alpha BETA gamma"
    );
}

#[tokio::test]
async fn edit_with_zero_or_two_matches_errors_and_leaves_the_file_untouched() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("e.txt"), "one two one").unwrap();

    let none = edit(&guard, "e.txt", "absent", "x").await.unwrap_err();
    assert!(matches!(none, ToolsError::Unsupported(_)));
    let two = edit(&guard, "e.txt", "one", "x").await.unwrap_err();
    assert!(matches!(two, ToolsError::Unsupported(_)));

    assert_eq!(
        std::fs::read_to_string(dir.path().join("e.txt")).unwrap(),
        "one two one"
    );
}

#[tokio::test]
async fn move_renames_within_the_grant() {
    let (dir, guard) = setup();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let to = move_path(&guard, "a.txt", "sub/b.txt").await.unwrap();
    assert!(!dir.path().join("a.txt").exists());
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "a");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("sub").join("b.txt")).unwrap(),
        "a"
    );
}

#[tokio::test]
async fn move_onto_an_existing_path_is_already_exists_and_changes_nothing() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    std::fs::write(dir.path().join("b.txt"), "b").unwrap();
    let err = move_path(&guard, "a.txt", "b.txt").await.unwrap_err();
    assert!(matches!(err, ToolsError::AlreadyExists));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "a"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.txt")).unwrap(),
        "b"
    );
}

#[tokio::test]
async fn move_out_of_the_grant_is_refused() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("a.txt"), "a").unwrap();
    let err = move_path(&guard, "a.txt", "../a.txt").await.unwrap_err();
    assert!(matches!(err, ToolsError::OutsideGrantedFolders));
    assert!(dir.path().join("a.txt").exists());
}

#[tokio::test]
async fn trash_removes_the_file_from_the_folder() {
    let (dir, guard) = setup();
    std::fs::write(dir.path().join("gone.txt"), "bye").unwrap();
    trash(&guard, "gone.txt").await.unwrap();
    assert!(!dir.path().join("gone.txt").exists());
}

#[tokio::test]
async fn trash_of_a_missing_path_is_not_found() {
    let (_dir, guard) = setup();
    assert!(matches!(
        trash(&guard, "never.txt").await,
        Err(ToolsError::NotFound)
    ));
}
