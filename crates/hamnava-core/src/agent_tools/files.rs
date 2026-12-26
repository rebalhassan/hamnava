//! The file and document tools, confined to the run's granted folders.
//!
//! Results are plain text for the model: listings one entry per line, and a
//! page that does not reach the end says where the next one starts.

use hamnava_agent::ToolCall;
use hamnava_tools::files::{self, Page};
use hamnava_tools::{documents, PathGuard, ToolsError};

use super::ToolOutcome;

/// Runs a file or document call, or `None` when `call` is neither.
pub(crate) async fn perform(
    guard: &PathGuard,
    call: &ToolCall,
) -> Option<Result<ToolOutcome, String>> {
    let result = match call {
        ToolCall::ListDir { path } => files::list_dir(guard, path).await.map(|entries| {
            if entries.is_empty() {
                return ToolOutcome::text("(empty folder)");
            }
            let lines: Vec<String> = entries
                .iter()
                .map(|entry| {
                    if entry.is_dir {
                        format!("{}/", entry.name)
                    } else {
                        format!("{} ({} bytes)", entry.name, entry.size)
                    }
                })
                .collect();
            ToolOutcome::text(&lines.join("\n"))
        }),
        ToolCall::ReadFile { path, offset } => files::read_file(guard, path, start(*offset))
            .await
            .map(|page| ToolOutcome::text(&paged(&page))),
        ToolCall::FindFiles { root, name, text } => {
            files::find_files(guard, root, name.as_deref(), text.as_deref())
                .await
                .map(|found| {
                    if found.is_empty() {
                        ToolOutcome::text("no matching files")
                    } else {
                        ToolOutcome::text(&found.join("\n"))
                    }
                })
        }
        ToolCall::WriteFile { path, content } => write(guard, path, content).await,
        ToolCall::EditFile { path, old, new } => files::edit(guard, path, old, new)
            .await
            .map(|saved| ToolOutcome::text(&format!("edited {}", saved.display()))),
        ToolCall::MovePath { from, to } => files::move_path(guard, from, to)
            .await
            .map(|moved| ToolOutcome::created(&format!("moved to {}", moved.display()), to)),
        ToolCall::TrashPath { path } => files::trash(guard, path)
            .await
            .map(|()| ToolOutcome::text(&format!("moved {path} to the recycle bin"))),
        ToolCall::ReadDocument { path, offset } => {
            documents::read_document(guard, path, start(*offset))
                .await
                .map(|page| ToolOutcome::text(&paged(&page)))
        }
        ToolCall::SaveDocument {
            path,
            format,
            markdown,
        } => save(guard, path, *format, markdown).await,
        _ => return None,
    };
    Some(result.map_err(|error| error.to_string()))
}

/// The character offset a call asked for; 0 when absent.
pub(crate) fn start(offset: Option<u32>) -> usize {
    offset.map_or(0, |offset| usize::try_from(offset).unwrap_or(usize::MAX))
}

/// A page of text, ending with where the next page starts when there is one.
pub(crate) fn paged(page: &Page) -> String {
    page.next_offset.map_or_else(
        || page.text.clone(),
        |next| format!("{}\n[more: offset={next}]", page.text),
    )
}

/// Creates the file, or replaces it when it already exists (the policy has
/// asked first unless this run created it).
async fn write(guard: &PathGuard, path: &str, content: &str) -> Result<ToolOutcome, ToolsError> {
    match files::write_new(guard, path, content).await {
        Ok(saved) => Ok(ToolOutcome::created(
            &format!("created {}", saved.display()),
            path,
        )),
        Err(ToolsError::AlreadyExists) => files::overwrite(guard, path, content)
            .await
            .map(|saved| ToolOutcome::text(&format!("replaced {}", saved.display()))),
        Err(error) => Err(error),
    }
}

async fn save(
    guard: &PathGuard,
    path: &str,
    format: hamnava_agent::DocumentFormat,
    markdown: &str,
) -> Result<ToolOutcome, ToolsError> {
    let format = match format {
        hamnava_agent::DocumentFormat::Docx => documents::DocumentFormat::Docx,
        hamnava_agent::DocumentFormat::Pdf => documents::DocumentFormat::Pdf,
    };
    let existed = guard.existing(path).is_ok();
    // The policy asked before replacing a file this run did not create.
    let saved = documents::save_document(guard, path, format, markdown, true).await?;
    let said = format!("saved {}", saved.display());
    Ok(if existed {
        ToolOutcome::text(&said)
    } else {
        ToolOutcome::created(&said, path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> (tempfile::TempDir, PathGuard) {
        let dir = tempfile::tempdir().unwrap();
        let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
        (dir, guard)
    }

    #[tokio::test]
    async fn writing_a_new_file_reports_it_as_created_under_the_models_path() {
        let (_dir, guard) = guard();
        let call = ToolCall::WriteFile {
            path: "poem.md".into(),
            content: "bones".into(),
        };
        let outcome = perform(&guard, &call).await.unwrap().unwrap();
        assert_eq!(outcome.created.as_deref(), Some("poem.md"));

        let again = perform(&guard, &call).await.unwrap().unwrap();
        assert_eq!(again.created, None, "a replaced file was not created now");
        assert!(again.text.starts_with("replaced"), "{}", again.text);
    }

    #[tokio::test]
    async fn a_long_file_page_says_where_the_next_page_starts() {
        let (dir, guard) = guard();
        std::fs::write(dir.path().join("long.txt"), "x".repeat(20_000)).unwrap();
        let call = ToolCall::ReadFile {
            path: "long.txt".into(),
            offset: None,
        };
        let outcome = perform(&guard, &call).await.unwrap().unwrap();
        assert!(
            outcome.text.contains("[more: offset="),
            "{}",
            &outcome.text[outcome.text.len() - 40..]
        );
    }

    #[tokio::test]
    async fn a_listing_has_one_entry_per_line_and_marks_folders() {
        let (dir, guard) = guard();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("a.txt"), "hi").unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let outcome = perform(&guard, &ToolCall::ListDir { path: root })
            .await
            .unwrap()
            .unwrap();
        let lines: Vec<&str> = outcome.text.lines().collect();
        assert!(lines.contains(&"sub/"), "{}", outcome.text);
        assert!(lines.contains(&"a.txt (2 bytes)"), "{}", outcome.text);
    }

    #[tokio::test]
    async fn a_path_outside_the_grant_fails_with_a_sentence() {
        let (_dir, guard) = guard();
        let other = tempfile::tempdir().unwrap();
        let path = other.path().join("x.txt").to_string_lossy().into_owned();
        let error = perform(&guard, &ToolCall::ReadFile { path, offset: None })
            .await
            .unwrap()
            .unwrap_err();
        assert!(error.contains("outside"), "{error}");
    }

    #[tokio::test]
    async fn screen_tools_are_not_file_tools() {
        let (_dir, guard) = guard();
        assert!(perform(&guard, &ToolCall::Observe).await.is_none());
    }
}
