use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use std::fs;

use crate::commands::entry_edit;
use crate::commands::entry_write::{self, EntryWriteArgs};
use crate::external_editor;
use crate::store::sqlite::Store;

#[derive(Debug, Clone)]
pub struct EntryNewArgs {
    pub journal_id: String,
    pub editor: Option<String>,
    pub configured_editor: Option<String>,
    pub date: Option<String>,
    pub all_day: bool,
}

#[derive(Debug, Serialize)]
pub struct EntryNewOutput {
    pub ok: bool,
    pub base_url: String,
    pub profile_id: i64,
    pub journal_id: String,
    pub editor: String,
    pub created: bool,
    pub entry_id: Option<String>,
    pub queued: bool,
    pub outbox_id: Option<String>,
    pub synced: bool,
}

pub async fn execute(store: &Store, base_url: &str, args: EntryNewArgs) -> Result<EntryNewOutput> {
    let journal_id = args.journal_id.trim().to_owned();
    if journal_id.is_empty() {
        anyhow::bail!("journal_id must not be empty");
    }

    let session = store
        .get_auth_session_for_base_url(base_url)?
        .ok_or_else(crate::telemetry::UserError::auth_required)?;
    let _journal_row = store
        .get_json_row_by_id("journals", &journal_id)?
        .ok_or_else(|| {
            anyhow!("journal '{journal_id}' not found locally; run `dayone sync` first")
        })?;

    let editor =
        entry_edit::resolve_editor(args.editor.as_deref(), args.configured_editor.as_deref())?;
    let file = external_editor::write_temp("")?;
    external_editor::run_editor(&editor, file.path())?;
    let edited_body =
        fs::read_to_string(file.path()).context("failed to read edited entry file")?;

    if edited_body.trim().is_empty() {
        return Ok(EntryNewOutput {
            ok: true,
            base_url: base_url.to_owned(),
            profile_id: session.profile_id,
            journal_id,
            editor,
            created: false,
            entry_id: None,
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
            date: args.date,
            all_day: args.all_day,
            ..Default::default()
        },
    )
    .await?;

    Ok(EntryNewOutput {
        ok: true,
        base_url: base_url.to_owned(),
        profile_id: session.profile_id,
        journal_id,
        editor,
        created: true,
        entry_id: Some(write_output.entry_id),
        queued: write_output.queued,
        outbox_id: Some(write_output.outbox_id),
        synced: write_output.synced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::env;
    use std::fs;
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

    #[tokio::test]
    #[cfg(unix)]
    async fn new_opens_editor_and_queues_created_entry() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        let script = write_editor_script("new-entry", "fresh body");

        let out = execute(
            &store,
            base_url,
            EntryNewArgs {
                journal_id: "journal-1".to_owned(),
                editor: Some(script.display().to_string()),
                configured_editor: None,
                date: None,
                all_day: false,
            },
        )
        .await
        .expect("new should succeed");

        assert!(out.created);
        assert!(out.queued);
        assert!(out.entry_id.is_some());
        assert!(out.outbox_id.is_some());
        let entry_id = out.entry_id.expect("created entry id");
        let (row, _) = store
            .get_entry_json_row_with_extra_fields(&entry_id)
            .expect("entry read")
            .expect("entry exists");
        let entry: Value = serde_json::from_str(&row).expect("entry json");
        assert_eq!(
            entry.get("body").and_then(Value::as_str),
            Some("fresh body\n")
        );
        let _ = fs::remove_file(script);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn new_returns_not_created_for_empty_editor_buffer() {
        let base_url = "https://stg.dayone.me";
        let (_dir, store) = test_store(base_url);
        let script = write_editor_script("new-empty", "");

        let out = execute(
            &store,
            base_url,
            EntryNewArgs {
                journal_id: "journal-1".to_owned(),
                editor: Some(script.display().to_string()),
                configured_editor: None,
                date: None,
                all_day: false,
            },
        )
        .await
        .expect("empty new should succeed without creating");

        assert!(!out.created);
        assert!(!out.queued);
        assert!(out.entry_id.is_none());
        assert!(out.outbox_id.is_none());
        let _ = fs::remove_file(script);
    }
}
