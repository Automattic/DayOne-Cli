use anyhow::{Result, anyhow, bail};
use serde::Serialize;
use serde_json::Value;

use crate::entry::attachments::normalize_or_generate_entry_id;
use crate::entry::body::ensure_entry_features_supported;
use crate::entry::persistence::enqueue_entry_and_media_outbox;
use crate::store::entries::json::rebuild_entry_content;
use crate::store::sqlite::Store;
use crate::store::user_id_from_session_json;
use crate::util::{normalize_entry_id, now_epoch_ms, now_rfc3339_utc};

/// Fields that describe who wrote, owns, or last touched the source entry, or
/// its sync state. The copy is a brand-new entry written by the current user,
/// so these must not ride along; the server assigns them on create.
const SOURCE_ONLY_ENTRY_FIELDS: &[&str] = &[
    "ownerUserId",
    "creatorUserId",
    "editorUserId",
    "lastEditingDeviceID",
    "lastEditingDeviceName",
    "unread_marker_id",
    "is_shared",
    "deleted_at",
    "deletedAt",
    "is_deleted",
    "revision",
    "updated_at",
    "user_edit_date",
    "userEditDate",
    "journal_id",
];

#[derive(Debug, Clone)]
pub struct EntryCopyArgs {
    pub journal_id: String,
    pub entry_id: String,
    pub to_journal_id: String,
}

#[derive(Debug, Serialize)]
pub struct EntryCopyOutput {
    pub ok: bool,
    pub base_url: String,
    pub profile_id: i64,
    pub source_journal_id: String,
    pub source_entry_id: String,
    pub journal_id: String,
    pub entry_id: String,
    pub queued: bool,
    pub outbox_id: String,
    pub synced: bool,
}

/// Copy an entry into another journal as a new entry, local-first.
///
/// Follows the same rule as the iOS, Mac, and Android apps: an entry in a
/// shared journal can be copied by its creator or by the journal owner. The
/// copy keeps the entry's content and metadata (date, tags, location,
/// weather, ...) and is created by the current user. Entries with media are
/// refused because the CLI cannot copy media yet.
pub fn execute(store: &Store, base_url: &str, args: EntryCopyArgs) -> Result<EntryCopyOutput> {
    let source_journal_id = args.journal_id.trim().to_owned();
    if source_journal_id.is_empty() {
        bail!("journal_id must not be empty");
    }
    let destination_journal_id = args.to_journal_id.trim().to_owned();
    if destination_journal_id.is_empty() {
        bail!("to_journal_id must not be empty");
    }
    let source_entry_id = normalize_entry_id(&args.entry_id);
    if source_entry_id.is_empty() {
        bail!("entry_id must not be empty");
    }
    if source_journal_id == destination_journal_id {
        bail!("--to-journal-id must be a different journal than --journal-id");
    }

    let session = store
        .get_auth_session_for_base_url(base_url)?
        .ok_or_else(crate::telemetry::UserError::auth_required)?;
    let current_user_id = user_id_from_session_json(&session.user_json)?;

    let source_journal = load_journal(store, &source_journal_id)?;
    if !store.has_active_local_journal(&destination_journal_id)? {
        bail!(
            "journal '{}' not found locally or deleted; run `dayone sync` first",
            destination_journal_id
        );
    }
    let destination_journal = load_journal(store, &destination_journal_id)?;

    let record = store
        .get_entry_row_record(&source_entry_id)?
        .ok_or_else(|| {
            anyhow!(
                "entry '{}' not found locally; run `dayone sync` first",
                source_entry_id
            )
        })?;
    if record.journal_id != source_journal_id {
        bail!(
            "entry '{}' belongs to journal '{}', not '{}'",
            source_entry_id,
            record.journal_id,
            source_journal_id
        );
    }
    let local: Value = serde_json::from_str(&record.data_json).map_err(|e| {
        anyhow!(
            "failed to parse JSON for entry '{}': {}",
            source_entry_id,
            e
        )
    })?;
    let source_entry = rebuild_entry_content(
        &local,
        record.extra_fields_json.as_deref(),
        &source_entry_id,
    );

    if entry_is_deleted(&source_entry) {
        bail!(
            "entry '{}' is deleted; restore it before copying",
            source_entry_id
        );
    }
    ensure_copy_allowed(&source_journal, &source_entry, current_user_id.as_deref())?;
    ensure_entry_features_supported(&source_entry)?;
    ensure_entry_has_no_media(&source_entry)?;
    ensure_entry_has_content(&source_entry, &source_entry_id)?;

    let entry_id = normalize_or_generate_entry_id(None)?;
    let entry_content = build_copy_content(source_entry, &entry_id, &destination_journal);

    let now_iso = now_rfc3339_utc();
    let now_ms = now_epoch_ms();
    store.upsert_entry_json_row_with_edit_date(
        &entry_id,
        &destination_journal_id,
        Some(&now_iso),
        Some(&now_iso),
        None,
        &entry_content.to_string(),
    )?;
    let outbox_id = enqueue_entry_and_media_outbox(
        store,
        &destination_journal_id,
        &entry_id,
        &entry_content,
        &now_iso,
        now_ms,
        &[],
    )?;

    Ok(EntryCopyOutput {
        ok: true,
        base_url: base_url.to_owned(),
        profile_id: session.profile_id,
        source_journal_id,
        source_entry_id,
        journal_id: destination_journal_id,
        entry_id,
        queued: true,
        outbox_id,
        synced: false,
    })
}

fn load_journal(store: &Store, journal_id: &str) -> Result<Value> {
    let row = store
        .get_json_row_by_id("journals", journal_id)?
        .ok_or_else(|| {
            anyhow!(
                "journal '{}' not found locally; run `dayone sync` first",
                journal_id
            )
        })?;
    serde_json::from_str(&row)
        .map_err(|e| anyhow!("failed to parse JSON for journal '{}': {}", journal_id, e))
}

fn journal_is_shared(journal: &Value) -> bool {
    journal
        .get("is_shared")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn entry_is_deleted(entry: &Value) -> bool {
    let has_tombstone = ["deleted_at", "deletedAt"]
        .iter()
        .any(|key| entry.get(*key).is_some_and(|value| !value.is_null()));
    has_tombstone
        || entry
            .get("is_deleted")
            .is_some_and(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
}

fn non_empty_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Matches `DOEntry.isActionAllowed(.copy)` on Apple and `canCopy` in
/// Android's `EditEntriesPermissionHelper`: outside shared journals anyone
/// can copy; inside one, only the entry's creator or the journal owner can.
fn ensure_copy_allowed(
    source_journal: &Value,
    source_entry: &Value,
    current_user_id: Option<&str>,
) -> Result<()> {
    if !journal_is_shared(source_journal) {
        return Ok(());
    }
    let Some(current_user_id) = current_user_id else {
        bail!("could not determine the signed-in user; run `dayone auth login` again");
    };
    let is_owner = non_empty_str(source_journal, "owner_id") == Some(current_user_id);
    let is_creator = non_empty_str(source_entry, "creatorUserId") == Some(current_user_id);
    if is_owner || is_creator {
        return Ok(());
    }
    Err(crate::telemetry::UserError::new(
        "only the entry's author or the shared journal's owner can copy this entry",
    )
    .into())
}

fn ensure_entry_has_no_media(entry: &Value) -> Result<()> {
    let media_count = entry
        .get("moments")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    if media_count > 0 {
        return Err(crate::telemetry::UserError::new(format!(
            "entry has {media_count} media attachment(s); the CLI can't copy media yet. \
             Copy it from the Day One app on iOS, Mac, or Android instead"
        ))
        .into());
    }
    Ok(())
}

fn ensure_entry_has_content(entry: &Value, entry_id: &str) -> Result<()> {
    let has_text = ["body", "richTextJSON", "title"]
        .iter()
        .any(|key| non_empty_str(entry, key).is_some());
    if !has_text {
        bail!(
            "entry '{}' has no readable content locally; if its journal is encrypted, run \
             `dayone auth key-set` and `dayone sync` first",
            entry_id
        );
    }
    Ok(())
}

fn build_copy_content(mut entry: Value, entry_id: &str, destination_journal: &Value) -> Value {
    if let Some(obj) = entry.as_object_mut() {
        for key in SOURCE_ONLY_ENTRY_FIELDS {
            obj.remove(*key);
        }
        obj.insert("id".to_owned(), Value::String(entry_id.to_owned()));
        obj.insert(
            "is_shared".to_owned(),
            Value::Bool(journal_is_shared(destination_journal)),
        );
        obj.entry("moments".to_owned())
            .or_insert_with(|| Value::Array(Vec::new()));
        obj.entry("tags".to_owned())
            .or_insert_with(|| Value::Array(Vec::new()));
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BASE_URL: &str = "https://stg.dayone.me";
    const OWNER: &str = "owner-user";
    const AGENT: &str = "agent-user";
    const SOURCE_ENTRY: &str = "A65AFA22B98A0DEC62EAAD3CD1CCF45D";

    fn setup_store(current_user_id: &str) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir should create");
        let store = Store::open_at(dir.path().join("dayone.db")).expect("store should open");
        let profile = store
            .get_or_create_profile_for_base_url(BASE_URL)
            .expect("profile should create");
        store
            .save_auth_session(
                profile.id,
                "tok",
                "2026-12-23T00:00:00.000Z",
                &json!({ "id": current_user_id }).to_string(),
            )
            .expect("session should save");
        store
            .upsert_json_row(
                "journals",
                "shared-1",
                Some("2026-12-23T00:00:00.000Z"),
                None,
                &json!({
                    "id": "shared-1",
                    "name": "Agent Inbox",
                    "is_shared": true,
                    "owner_id": OWNER
                })
                .to_string(),
            )
            .expect("shared journal should save");
        store
            .upsert_json_row(
                "journals",
                "private-1",
                Some("2026-12-23T00:00:00.000Z"),
                None,
                r#"{"id":"private-1","name":"Work notes"}"#,
            )
            .expect("private journal should save");
        (dir, store)
    }

    fn save_entry(store: &Store, journal_id: &str, entry: Value) {
        store
            .upsert_entry_json_row_with_edit_date(
                SOURCE_ENTRY,
                journal_id,
                Some("2026-12-20T09:00:00.000Z"),
                Some("2026-12-20T09:00:00.000Z"),
                None,
                &entry.to_string(),
            )
            .expect("entry should save");
    }

    fn agent_entry() -> Value {
        json!({
            "id": SOURCE_ENTRY,
            "date": 1_797_757_200_000.0_f64,
            "timeZone": "Europe/Madrid",
            "body": "Meeting takeaways",
            "tags": ["work", "meetings"],
            "moments": [],
            "location": {"localityName": "Madrid"},
            "weather": {"conditionDescription": "Clear"},
            "starred": true,
            "clientMeta": {"creationDevice": "dayone-cli", "source": "dayone-cli"},
            "ownerUserId": OWNER,
            "creatorUserId": AGENT,
            "editorUserId": AGENT,
            "lastEditingDeviceID": "agent-device",
            "lastEditingDeviceName": "home-server",
            "unread_marker_id": "marker-1",
            "is_shared": true
        })
    }

    fn copy_args() -> EntryCopyArgs {
        EntryCopyArgs {
            journal_id: "shared-1".to_owned(),
            entry_id: SOURCE_ENTRY.to_owned(),
            to_journal_id: "private-1".to_owned(),
        }
    }

    fn queued_entry_json(store: &Store, journal_id: &str, entry_id: &str) -> Value {
        let conn = store.connect().expect("connection should open");
        let payload_json: String = conn
            .query_row(
                "SELECT payload_json FROM sync_outbox WHERE id = ?1",
                [format!("entry:{journal_id}:{entry_id}")],
                |row| row.get(0),
            )
            .expect("copy should be queued");
        let payload: Value = serde_json::from_str(&payload_json).expect("payload should parse");
        payload["entry_json"].clone()
    }

    #[test]
    fn owner_copies_participant_entry_into_private_journal() {
        let (_dir, store) = setup_store(OWNER);
        save_entry(&store, "shared-1", agent_entry());

        let out = execute(&store, BASE_URL, copy_args()).expect("owner should be able to copy");

        assert!(out.ok && out.queued && !out.synced);
        assert_eq!(out.source_journal_id, "shared-1");
        assert_eq!(out.source_entry_id, SOURCE_ENTRY);
        assert_eq!(out.journal_id, "private-1");
        assert_ne!(out.entry_id, SOURCE_ENTRY, "copy must get a new entry id");

        let copy = queued_entry_json(&store, "private-1", &out.entry_id);
        assert_eq!(copy["id"], out.entry_id);
        assert_eq!(copy["body"], "Meeting takeaways");
        assert_eq!(copy["date"], json!(1_797_757_200_000.0_f64));
        assert_eq!(copy["timeZone"], "Europe/Madrid");
        assert_eq!(copy["tags"], json!(["work", "meetings"]));
        assert_eq!(copy["location"], json!({"localityName": "Madrid"}));
        assert_eq!(copy["weather"], json!({"conditionDescription": "Clear"}));
        assert_eq!(copy["starred"], json!(true));
        assert_eq!(copy["is_shared"], json!(false));
        for key in [
            "ownerUserId",
            "creatorUserId",
            "editorUserId",
            "lastEditingDeviceID",
            "lastEditingDeviceName",
            "unread_marker_id",
        ] {
            assert!(
                copy.get(key).is_none(),
                "copy must not carry `{key}`: {copy}"
            );
        }

        let stored = store
            .get_entry_journal_id(&out.entry_id)
            .expect("query should work");
        assert_eq!(stored.as_deref(), Some("private-1"));
        let source = store
            .get_entry_journal_id(SOURCE_ENTRY)
            .expect("query should work");
        assert_eq!(
            source.as_deref(),
            Some("shared-1"),
            "source entry stays put"
        );
    }

    #[test]
    fn creator_copies_own_entry_out_of_shared_journal() {
        let (_dir, store) = setup_store(AGENT);
        save_entry(&store, "shared-1", agent_entry());

        execute(&store, BASE_URL, copy_args()).expect("creator should be able to copy");
    }

    #[test]
    fn participant_cannot_copy_someone_elses_entry() {
        let (_dir, store) = setup_store(AGENT);
        let mut entry = agent_entry();
        entry["creatorUserId"] = json!(OWNER);
        save_entry(&store, "shared-1", entry);

        let err = execute(&store, BASE_URL, copy_args()).expect_err("copy should be refused");
        assert!(
            err.to_string()
                .contains("author or the shared journal's owner"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn anyone_can_copy_from_a_private_journal() {
        let (_dir, store) = setup_store(OWNER);
        let mut entry = agent_entry();
        for key in ["ownerUserId", "creatorUserId", "editorUserId", "is_shared"] {
            entry.as_object_mut().unwrap().remove(key);
        }
        save_entry(&store, "private-1", entry);

        let out = execute(
            &store,
            BASE_URL,
            EntryCopyArgs {
                journal_id: "private-1".to_owned(),
                entry_id: SOURCE_ENTRY.to_owned(),
                to_journal_id: "shared-1".to_owned(),
            },
        )
        .expect("copy should succeed");

        let copy = queued_entry_json(&store, "shared-1", &out.entry_id);
        assert_eq!(copy["is_shared"], json!(true));
    }

    #[test]
    fn entries_with_media_are_refused() {
        let (_dir, store) = setup_store(OWNER);
        let mut entry = agent_entry();
        entry["moments"] = json!([{"id": "m1", "momentType": "image", "md5": "abc"}]);
        save_entry(&store, "shared-1", entry);

        let err = execute(&store, BASE_URL, copy_args()).expect_err("media should be refused");
        assert!(
            err.to_string().contains("can't copy media"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn entries_with_unsupported_feature_flags_are_refused() {
        let (_dir, store) = setup_store(OWNER);
        let mut entry = agent_entry();
        entry["featureFlags"] = json!("100000");
        save_entry(&store, "shared-1", entry);

        let err = execute(&store, BASE_URL, copy_args()).expect_err("copy should be refused");
        assert!(
            err.to_string().contains("unsupported feature flags"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn deleted_entries_are_refused() {
        let (_dir, store) = setup_store(OWNER);
        save_entry(&store, "shared-1", agent_entry());
        crate::commands::entry_delete::execute(
            &store,
            BASE_URL,
            crate::commands::entry_delete::EntryDeleteArgs {
                journal_id: "shared-1".to_owned(),
                entry_id: SOURCE_ENTRY.to_owned(),
            },
        )
        .expect("delete should succeed");

        let err = execute(&store, BASE_URL, copy_args()).expect_err("copy should be refused");
        assert!(
            err.to_string().contains("is deleted"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn copying_into_the_same_journal_is_refused() {
        let (_dir, store) = setup_store(OWNER);
        save_entry(&store, "shared-1", agent_entry());

        let err = execute(
            &store,
            BASE_URL,
            EntryCopyArgs {
                journal_id: "shared-1".to_owned(),
                entry_id: SOURCE_ENTRY.to_owned(),
                to_journal_id: "shared-1".to_owned(),
            },
        )
        .expect_err("same-journal copy should be refused");
        assert!(
            err.to_string().contains("different journal"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn unknown_destination_journal_is_refused() {
        let (_dir, store) = setup_store(OWNER);
        save_entry(&store, "shared-1", agent_entry());

        let err = execute(
            &store,
            BASE_URL,
            EntryCopyArgs {
                journal_id: "shared-1".to_owned(),
                entry_id: SOURCE_ENTRY.to_owned(),
                to_journal_id: "missing".to_owned(),
            },
        )
        .expect_err("unknown destination should be refused");
        assert!(
            err.to_string().contains("not found locally"),
            "unexpected error: {err}"
        );
    }
}
