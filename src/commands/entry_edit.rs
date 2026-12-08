use std::env;
use std::fs;
use std::io::{BufRead, Write};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use serde_json::Value;

use crate::commands::entry_write::{self, EntryWriteArgs};
use crate::external_editor;
use crate::store::sqlite::{EntryListSort, EntryListSortMethod, ListPageRequest, Store};
use crate::util::normalize_entry_id;

pub const DEFAULT_SELECT_LIMIT: usize = 20;

#[derive(Debug, Clone)]
pub struct EntryEditArgs {
    pub journal_id: Option<String>,
    pub entry_id: String,
    pub editor: Option<String>,
    pub configured_editor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EntryEditOutput {
    pub ok: bool,
    pub base_url: String,
    pub profile_id: i64,
    pub journal_id: String,
    pub entry_id: String,
    pub editor: String,
    pub changed: bool,
    pub queued: bool,
    pub outbox_id: Option<String>,
    pub synced: bool,
}

pub async fn execute(
    store: &Store,
    base_url: &str,
    args: EntryEditArgs,
) -> Result<EntryEditOutput> {
    let requested_journal_id = args
        .journal_id
        .as_deref()
        .map(str::trim)
        .filter(|journal_id| !journal_id.is_empty())
        .map(ToOwned::to_owned);

    let entry_id = normalize_entry_id(&args.entry_id);
    if entry_id.is_empty() {
        bail!("entry_id must not be empty");
    }

    let session = store
        .get_auth_session_for_base_url(base_url)?
        .ok_or_else(crate::telemetry::UserError::auth_required)?;

    let journal_id = store.get_entry_journal_id(&entry_id)?.ok_or_else(|| {
        anyhow!(
            "entry '{}' not found locally; run `dayone sync` first",
            entry_id
        )
    })?;
    if let Some(requested_journal_id) = requested_journal_id
        && requested_journal_id != journal_id
    {
        bail!(
            "entry '{}' belongs to journal '{}', not '{}'",
            entry_id,
            journal_id,
            requested_journal_id
        );
    }

    let (entry_json, _) = store
        .get_entry_json_row_with_extra_fields(&entry_id)?
        .ok_or_else(|| {
            anyhow!(
                "entry '{}' not found locally; run `dayone sync` first",
                entry_id
            )
        })?;
    let entry_value: Value = serde_json::from_str(&entry_json)
        .with_context(|| format!("failed to parse local JSON for entry '{entry_id}'"))?;
    let original_body = entry_value
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let editor = resolve_editor(args.editor.as_deref(), args.configured_editor.as_deref())?;
    let file = external_editor::write_temp(&original_body)?;
    external_editor::run_editor(&editor, file.path())?;
    let edited_body =
        fs::read_to_string(file.path()).context("failed to read edited entry file")?;

    if edited_body == original_body {
        return Ok(EntryEditOutput {
            ok: true,
            base_url: base_url.to_owned(),
            profile_id: session.profile_id,
            journal_id,
            entry_id,
            editor,
            changed: false,
            queued: false,
            outbox_id: None,
            synced: false,
        });
    }

    let write_output = entry_write::execute(
        store,
        base_url,
        EntryWriteArgs {
            journal_id: journal_id.clone(),
            body: Some(edited_body),
            entry_id: Some(entry_id.clone()),
            ..Default::default()
        },
    )
    .await?;

    Ok(EntryEditOutput {
        ok: true,
        base_url: base_url.to_owned(),
        profile_id: session.profile_id,
        journal_id,
        entry_id,
        editor,
        changed: true,
        queued: write_output.queued,
        outbox_id: Some(write_output.outbox_id),
        synced: write_output.synced,
    })
}

pub(crate) fn resolve_editor(explicit: Option<&str>, configured: Option<&str>) -> Result<String> {
    if let Some(editor) = explicit.map(str::trim).filter(|editor| !editor.is_empty()) {
        return Ok(editor.to_owned());
    }

    if let Some(editor) = configured
        .map(str::trim)
        .filter(|editor| !editor.is_empty())
    {
        return Ok(editor.to_owned());
    }

    for var in ["VISUAL", "EDITOR"] {
        if let Ok(editor) = env::var(var) {
            let trimmed = editor.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_owned());
            }
        }
    }

    let candidates: &[&str] = if cfg!(windows) {
        &["notepad"]
    } else {
        &["vi", "vim", "nano"]
    };

    for &candidate in candidates {
        if command_exists(candidate) {
            return Ok(candidate.to_owned());
        }
    }

    bail!(
        "no editor found; set VISUAL or EDITOR, configure editor in config.toml, or pass --editor"
    )
}

fn command_exists(command: &str) -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };

    env::split_paths(&paths).any(|dir| {
        if dir.join(command).is_file() {
            return true;
        }

        if cfg!(windows) && Path::new(command).extension().is_none() {
            let path_ext = env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_owned());
            return path_ext
                .split(';')
                .filter(|ext| !ext.trim().is_empty())
                .any(|ext| dir.join(format!("{command}{ext}")).is_file());
        }

        false
    })
}

pub fn select_entry_id_from_journal<R: BufRead, W: Write>(
    store: &Store,
    journal_id: &str,
    limit: usize,
    input: &mut R,
    output: &mut W,
) -> Result<String> {
    let journal_id = journal_id.trim();
    if journal_id.is_empty() {
        bail!("journal_id must not be empty");
    }
    if limit == 0 {
        bail!("--limit must be greater than zero");
    }

    let page = ListPageRequest {
        limit: Some(limit),
        offset: None,
        cursor: None,
    };
    let rows = store
        .list_entries_json_rows_by_journal_id_paged(
            journal_id,
            &page,
            EntryListSort::Desc,
            EntryListSortMethod::EntryDate,
        )?
        .rows;
    if rows.is_empty() {
        bail!("no local entries found for journal '{journal_id}'; run `dayone sync` first");
    }

    let mut choices = Vec::new();
    writeln!(output, "Select entry to edit:")?;
    writeln!(output)?;
    for (idx, row) in rows.iter().enumerate() {
        let value: Value = serde_json::from_str(row)
            .with_context(|| "failed to parse local entry JSON for selection list")?;
        let entry_id = value
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| anyhow!("local entry row is missing id"))?;
        let label = entry_selection_label(&value);
        let preview = entry_selection_preview(&value);
        writeln!(output, "{:>3}. {label}", idx + 1)?;
        if !preview.is_empty() {
            writeln!(output, "     {preview}")?;
        }
        choices.push(entry_id);
    }
    writeln!(output)?;
    write!(output, "Entry number: ")?;
    output.flush()?;

    let mut line = String::new();
    input.read_line(&mut line)?;
    let selected: usize = line
        .trim()
        .parse()
        .with_context(|| format!("invalid selection '{}': expected a number", line.trim()))?;
    if selected == 0 || selected > choices.len() {
        bail!(
            "selection {} is out of range; choose 1-{}",
            selected,
            choices.len()
        );
    }
    Ok(choices[selected - 1].clone())
}

fn entry_selection_label(value: &Value) -> String {
    let date = value
        .get("date")
        .map(entry_selection_value_summary)
        .filter(|date| !date.is_empty())
        .unwrap_or_else(|| "no-date".to_owned());
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .or_else(|| {
            value
                .get("body")
                .and_then(Value::as_str)
                .and_then(first_non_empty_line)
        })
        .unwrap_or("(untitled)");
    format!("{date}  {}", truncate_for_selection(title, 80))
}

fn entry_selection_preview(value: &Value) -> String {
    value
        .get("body")
        .and_then(Value::as_str)
        .and_then(first_non_empty_line)
        .map(|line| truncate_for_selection(line, 100))
        .unwrap_or_default()
}

fn first_non_empty_line(body: &str) -> Option<&str> {
    body.lines().map(str::trim).find(|line| !line.is_empty())
}

fn entry_selection_value_summary(value: &Value) -> String {
    match value {
        Value::String(value) => value.to_owned(),
        Value::Number(value) => value.to_string(),
        _ => String::new(),
    }
}

fn truncate_for_selection(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_owned();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tempfile::TempDir;

    fn test_store(base_url: &str) -> (TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open_at(dir.path().join("dayone.db")).expect("store should open");
        let profile = store
            .get_or_create_profile_for_base_url(base_url)
            .expect("profile should create");
        store
            .save_auth_session(
                profile.id,
                "tok",
                "2026-03-17T00:00:00.000Z",
                r#"{"id":42}"#,
            )
            .expect("session should save");
        store
            .upsert_json_row(
                "journals",
                "journal-1",
                None,
                None,
                r#"{"id":"journal-1","name":"Journal"}"#,
            )
            .expect("journal should save");
        store
            .upsert_entry_json_row(
                "entry-1",
                "journal-1",
                None,
                None,
                &json!({
                    "id": "entry-1",
                    "journal_id": "journal-1",
                    "date": 1_000.0,
                    "body": "original body\n"
                })
                .to_string(),
            )
            .expect("entry should save");
        (dir, store)
    }

    fn unique_script_path(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after epoch")
            .as_nanos();
        env::temp_dir().join(format!("dayone-{name}-{}-{unique}.sh", std::process::id()))
    }

    #[cfg(unix)]
    fn write_editor_script(name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = unique_script_path(name);
        fs::write(
            &path,
            format!("#!/bin/sh\ncat > \"$1\" <<'DAYONE_EOF'\n{body}\nDAYONE_EOF\n"),
        )
        .expect("script should write");
        let mut permissions = fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("chmod");
        path
    }

    #[test]
    fn resolve_editor_prefers_explicit_then_configured() {
        assert_eq!(
            resolve_editor(Some(" hx "), Some("vi")).expect("editor should resolve"),
            "hx"
        );
        assert_eq!(
            resolve_editor(None, Some(" hx ")).expect("editor should resolve"),
            "hx"
        );
    }

    #[test]
    fn select_entry_id_from_journal_returns_chosen_entry() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        store
            .upsert_entry_json_row(
                "entry-2",
                "journal-1",
                None,
                None,
                &json!({
                    "id": "entry-2",
                    "journal_id": "journal-1",
                    "date": 2_000.0,
                    "title": "Second entry",
                    "body": "second body\n"
                })
                .to_string(),
            )
            .expect("second entry should save");
        let mut input = std::io::Cursor::new(b"2\n".to_vec());
        let mut output = Vec::new();

        let selected =
            select_entry_id_from_journal(&store, "journal-1", 20, &mut input, &mut output)
                .expect("selection should succeed");

        assert_eq!(selected, "entry-1");
        let rendered = String::from_utf8(output).expect("selection output should be utf8");
        assert!(rendered.contains("Select entry to edit:"));
        assert!(rendered.contains("Second entry"));
        assert!(rendered.contains("original body"));
    }

    #[test]
    fn select_entry_id_from_journal_rejects_out_of_range_selection() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        let mut input = std::io::Cursor::new(b"99\n".to_vec());
        let mut output = Vec::new();

        let err = select_entry_id_from_journal(&store, "journal-1", 20, &mut input, &mut output)
            .expect_err("selection should reject out of range choice");

        assert!(
            err.to_string().contains("selection 99 is out of range"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn edit_opens_editor_and_queues_changed_body() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        let script = write_editor_script("edit-change", "edited body");

        let out = execute(
            &store,
            base_url,
            EntryEditArgs {
                journal_id: Some("journal-1".to_owned()),
                entry_id: "entry-1".to_owned(),
                editor: Some(script.display().to_string()),
                configured_editor: None,
            },
        )
        .await
        .expect("edit should succeed");

        assert!(out.changed);
        assert!(out.queued);
        assert!(out.outbox_id.is_some());
        let (row, _) = store
            .get_entry_json_row_with_extra_fields("entry-1")
            .expect("entry read")
            .expect("entry exists");
        let entry: Value = serde_json::from_str(&row).expect("entry json");
        assert_eq!(
            entry.get("body").and_then(Value::as_str),
            Some("edited body\n")
        );
        let _ = fs::remove_file(script);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn edit_infers_journal_id_from_local_entry() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        let script = write_editor_script("edit-infer-journal", "edited without journal arg");

        let out = execute(
            &store,
            base_url,
            EntryEditArgs {
                journal_id: None,
                entry_id: "entry-1".to_owned(),
                editor: Some(script.display().to_string()),
                configured_editor: None,
            },
        )
        .await
        .expect("edit should infer journal id from entry");

        assert_eq!(out.journal_id, "journal-1");
        assert!(out.changed);
        assert!(out.queued);
        let _ = fs::remove_file(script);
    }

    #[tokio::test]
    async fn edit_rejects_mismatched_explicit_journal_id() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);

        let err = execute(
            &store,
            base_url,
            EntryEditArgs {
                journal_id: Some("other-journal".to_owned()),
                entry_id: "entry-1".to_owned(),
                editor: Some("unused-editor".to_owned()),
                configured_editor: None,
            },
        )
        .await
        .expect_err("edit should reject mismatched journal id");

        assert!(
            err.to_string()
                .contains("belongs to journal 'journal-1', not 'other-journal'"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn edit_returns_unchanged_without_queueing() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        let script = write_editor_script("edit-unchanged", "original body");

        let out = execute(
            &store,
            base_url,
            EntryEditArgs {
                journal_id: Some("journal-1".to_owned()),
                entry_id: "entry-1".to_owned(),
                editor: Some(script.display().to_string()),
                configured_editor: None,
            },
        )
        .await
        .expect("edit should succeed");

        assert!(!out.changed);
        assert!(!out.queued);
        assert!(out.outbox_id.is_none());
        let _ = fs::remove_file(script);
    }
}
