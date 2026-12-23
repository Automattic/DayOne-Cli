# Day One CLI

Command-line access to your Day One account, journals, entries, daily chat, and context items.

**License:** [GNU GPL v2 or later (`GPL-2.0-or-later`)](LICENSE-NOTICE)

The CLI is designed for scriptable workflows and machine-readable output (JSON-first).

## Supported platforms

Public releases support:

- macOS on Apple silicon and Intel
- Linux on arm64 and x64 (glibc 2.35 or newer)
- Windows on x64

The npm installer requires Node.js LTS. Direct binary installs do not require Node.js.

## Installation

### npm (recommended)

```bash
npm install -g @dayone/cli
dayone --version
```

Upgrade later with:

```bash
npm install -g @dayone/cli@latest
```

### GitHub Release binary

Download the binary for your platform from [GitHub Releases](https://github.com/Automattic/DayOne-Cli/releases/latest):

| Platform | Release file |
| --- | --- |
| macOS Apple silicon | `dayone-darwin-arm64` |
| macOS Intel | `dayone-darwin-x64` |
| Linux arm64 | `dayone-linux-arm64-no-embeddings` (glibc 2.35+) or `dayone-linux-arm64` (glibc 2.39+) |
| Linux x64 | `dayone-linux-x64-no-embeddings` (glibc 2.35+) or `dayone-linux-x64` (glibc 2.39+) |
| Windows x64 | `dayone-win32-x64.exe` |

The npm launcher chooses the compatible Linux build automatically. For direct installs on glibc 2.35–2.38, choose the `-no-embeddings` file.

On macOS or Linux, rename the download to `dayone`, make it executable, and place it on `PATH`:

```bash
RELEASE_FILE=dayone-darwin-arm64 # choose the file for your platform above
mkdir -p ~/.local/bin
install -m 0755 "$HOME/Downloads/$RELEASE_FILE" ~/.local/bin/dayone
export PATH="$HOME/.local/bin:$PATH"
dayone --version
```

Add the `export PATH=...` line to your shell startup file if `~/.local/bin` was not already on `PATH`.

On Windows, rename the download to `dayone.exe` and move it into a directory on `PATH`. To upgrade a direct install, replace that binary with the file from the newer release.

If an older, unrelated `dayone` binary still resolves first, locate it with `which dayone` (`where.exe dayone` on Windows) and remove it before installing this CLI.

### Updates and release notes

Check for an update and read what it adds, without installing anything or signing in:

```bash
dayone updates
dayone updates --since 0.21.0
dayone updates --channel preview
dayone updates --offline
```

The JSON report includes `installed_version`, `latest_version`, `status`, `update_available`, `release_url`, `update_instructions`, and `releases`. Each release contains its version, public URL, and Markdown notes. Notes cover versions after `since`, which defaults to the installed version, through the available version. See [GitHub Releases](https://github.com/Automattic/DayOne-Cli/releases) for the full changelog.

`status` is `update_available`, `up_to_date`, `ahead`, or `unknown`. Failed checks and stale or missing offline caches return `ok: false`, `status: "unknown"`, and `update_available: null`, not an up-to-date result. Expected discovery failures still exit successfully so consumers can read the JSON. `checked_at` is Unix time in seconds. `notes_complete: false` and `notes_error` identify missing or truncated release notes independently of update availability.

npm installations check the public npm registry; direct binaries check public GitHub releases and require an uploaded binary for their platform and build variant. Stable builds default to the stable channel. Prerelease builds default to preview, which also includes newer stable versions. npm preview checks both `next` and `latest`. The CLI never downloads or installs an update automatically.

Both installation methods print cached update notices to stderr, including for AI agents without a terminal. stdout remains unchanged. Setup, login, sync, and user-settings commands can start a background check when the cache is older than 24 hours. Failed background checks retry no more than once an hour. Local-only commands can show cached notices but do not start network checks. Help, version output, and the TUI do not show notices.

Set `NO_UPDATE_NOTIFIER=1` or `DAYONE_NO_UPDATE_NOTIFIER=1` to disable automatic checks and notices. They are also disabled when `CI` is set or `npm_config_update_notifier=false`. Explicit `dayone updates` still checks when notifications are disabled; use `--offline` to prevent its network requests.

Release discovery uses unauthenticated requests to `api.github.com` and, for npm installs, `registry.npmjs.org`. Those services receive normal connection information, including your IP address, but no Day One credentials, account identifiers, journal data, or telemetry events. Checks have a 12-second total timeout. If notes time out after availability is known, the result keeps that availability and marks the notes incomplete.

The cache contains only public release metadata and check timestamps, under the platform cache directory's `dayone-cli` folder, or `DAYONE_CONFIG_DIR` when set. Ordinary commands read a separate notification record limited to 4 KiB, not the release-note history. Caches are separated by installation method, channel, platform, and build variant. Account configuration and shared secrets are not loaded by `dayone updates`.

## AI Agent Skills (Optional)

This repository ships a single agent skill at [`skills/dayone-cli/`](skills/dayone-cli/SKILL.md) for AI agent integrations like Claude Code, Cursor, and similar. The top-level [`SKILL.md`](skills/dayone-cli/SKILL.md) is the entry point, with per-command-group references under [`skills/dayone-cli/references/`](skills/dayone-cli/references/).

Install:

```bash
npx skills add bloom/dayone-cli-skills
```

## Quick Start

1) Run guided setup:

```bash
dayone setup
```

Setup also asks whether to set an encryption key now; you can skip and run `dayone auth key-set` later.

2) Or run login only:

```bash
dayone auth login --email you@example.com
```

Password from stdin:

```bash
# Prompt for password without echo; it will not be stored in shell history
read -r -s -p 'Day One password: ' DAYONE_PASSWORD && printf '%s' "$DAYONE_PASSWORD" | dayone auth login --email you@example.com --password-stdin
unset DAYONE_PASSWORD
```

3) Verify current identity and token:

```bash
dayone auth whoami
dayone user-settings get
```

4) Sync remote data locally:

```bash
dayone sync
```

Recommended: keep local data fresh by scheduling automatic sync every ~30 minutes:

```bash
dayone sync-schedule enable --interval-minutes 30
dayone sync-schedule status
```

This installs a per-user schedule using the native scheduler for your OS (macOS LaunchAgent, Linux systemd user timer, or Windows Task Scheduler) and does not require admin privileges for the normal current-user setup.

5) Start using data:

```bash
dayone list journals
dayone list entries --journal-id <journal-id> --limit 20
dayone list entries --journal-id <journal-id> --limit 20 --offset 20
dayone list entries --journal-id <journal-id> --fields id,date,tags,body
dayone list entries --journal-id <journal-id> --sort-method editDate
```

## Common Commands

### Sync results and search embeddings

`dayone sync` reports data resources and search embeddings separately. The JSON `embeddings` object contains `status`, `generated`, `unchanged`, `failed`, `skipped`, and `error`.

- `status` is `success`, `failed`, `disabled` (a build without embeddings), or `not_run` (the run did not reach the entry phase).
- The counts cover eligible entries processed in this run, not the whole local index. Deleted entries and entries without searchable text do not need embeddings.
- `unchanged` counts entries with a current source hash. `skipped` counts entries that need an embedding after an earlier embedding failure.
- `error` is `generation_failed`, `storage_failed`, or `null`. It reports the first embedding failure without entry content or identifiers.

An embedding failure does not stop the data pull or outbox phase. Successful data resources retain their `success` status and cursors. The overall result has `ok: false`, and the command exits with code 1. `fatal_error` remains `null` unless another error aborts the run. Builds without embeddings do not fail because of this intentional omission.

After you correct the model or storage error, run `dayone embeddings recalculate-entries` to repair the local search index. A later sync does not automatically repair embeddings for unchanged entries. Use `dayone doctor` to inspect index coverage.

### Sync scheduling

Journal and entry workflows are local-first. Listing, searching, and reading entries use the local SQLite store; journal, entry, comment-body, Daily Chat, and context-item changes queue work for `dayone sync`. Authentication, user settings, sync, refreshed comment listings, and comment reactions use the network directly. For normal desktop use, we recommend scheduling automatic sync about every 30 minutes:

```bash
dayone sync-schedule enable --interval-minutes 30
```

Manage the schedule:

```bash
dayone sync-schedule status
dayone sync-schedule set-interval --interval-minutes 15
dayone sync-schedule disable
```

`sync-schedule` uses per-user schedulers: LaunchAgent on macOS, systemd user timers on Linux, and Task Scheduler on Windows. Output is JSON, like other commands.

### Export a journal backup

```bash
dayone export --output ./dayone-backup.zip
```

Export runs a normal sync first, which can upload queued changes. It writes one JSON file per journal and includes the original attachments for live entries. If a journal or entry sync fails, or if an attachment cannot be fetched or decrypted, the CLI does not save a ZIP at the requested path. It does not replace an existing file.

The ZIP is unencrypted. Choose a location where you can protect it. The CLI does not keep a separate copy of the downloaded media. If the process stops abruptly, it can leave a partial `.dayone-export-*` file in the destination directory.

### Entries

This section describes the current source. npm version `0.22.1` does not include `entry tag`, `--tag`, or the time-zone, star, and location options below. Check `dayone entry write --help` for the options in your installed binary.

Write an entry:

```bash
dayone entry write --journal-id <journal-id> --body "My new entry"
```

Read or update an existing entry:

```bash
dayone entry read --entry-id <entry-id>
dayone entry write --journal-id <journal-id> --entry-id <entry-id> --body "Updated body"
```

`entry read` (alias `entry get`) returns local entry content, tags, and the journal ID as JSON. It does not contact the server. Run `dayone sync` first to fetch remote entries. Add `--journal-id <journal-id>` to require a specific journal.

Writes are local-first: they update the profile's SQLite store and queue an outbox item. Run `dayone sync` (or enable `sync-schedule`) to send them to Day One.

Add or remove tags without changes to entry text, rich text, or attachments:

```bash
dayone entry tag --entry-id <entry-id> --add travel --add family --remove work
```

The command finds the journal from the local entry. Add `--journal-id <journal-id>` to require a specific journal. Tag names use exact, case-sensitive matches. Additions preserve current tags and do not create duplicates. Removals occur after additions. Empty names are not permitted.

Tag-only changes update the edit timestamps and queue sync locally. A repeated command with no tag changes returns `queued: false` and leaves edit timestamps unchanged. The command refuses edits to deleted entries or entries with unsupported features.

Add tags with a new entry or a text update:

```bash
dayone entry write --journal-id <journal-id> --body "Trip notes" --tag travel --tag family
```

Each `--tag` adds a tag without replacement of current tags. To remove tags, use `entry tag --remove`.

Set the entry's time zone, star, and location:

```bash
dayone entry write --journal-id <journal-id> --body "Trip notes" \
	--date 2026-03-31T09:30:00+03:00 --time-zone Europe/Athens \
	--starred true --tag travel \
	--latitude 37.9715 --longitude 23.7257 \
	--place-name "Acropolis" --locality-name Athens --country Greece
```

- `--time-zone` accepts an IANA name, such as `Europe/Athens` or `UTC`. It sets the display zone without changing the instant specified by an RFC3339 `--date`. When omitted, timed entry updates preserve the existing zone, even with a new `--date`. New timed entries without this option retain `timeZone: null`.
- `--starred true` sets the star; `--starred false` clears it. Omit the option to preserve the existing value.
- `--latitude` and `--longitude` must be supplied together. Both must be finite numbers, with latitude from -90 to 90 and longitude from -180 to 180, inclusive. Negative values work with either `--longitude -74.0060` or `--longitude=-74.0060`.
- Optional location details are `--place-name`, `--locality-name`, `--administrative-area`, `--country`, and `--street-address`. They require coordinates and cannot be blank. Coordinates replace the entire location, including old details not supplied in the command. Omit coordinates to preserve the existing location. The CLI does not geocode addresses or infer a time zone from coordinates.

These options work with tags and attachments. `entry write` still requires `--body` or `--body-stdin`, including when updating metadata on an existing entry.

Write an all-day entry (time ignored on display):

```bash
dayone entry write --journal-id <journal-id> --date 2026-03-31T09:30:00Z --all-day --body "Daily summary"
```

A date-only `--date YYYY-MM-DD` also creates an all-day entry. All-day entries use an empty time zone and reject `--time-zone`. To give an existing all-day entry a time and zone, supply an RFC3339 `--date` and `--time-zone` without `--all-day`.

Write an entry with attachments (repeat `--attach`):

```bash
dayone entry write --journal-id <journal-id> --body "Trip notes" --attach /path/to/photo.jpg --attach /path/to/itinerary.pdf
```

Place media inline with Day One Web placeholders:

```bash
dayone entry write --journal-id <journal-id> --body $'Trip notes\n\n![](dayone-moment://)\n\nMore notes' --attach /path/to/photo.jpg
```

Use existing moment IDs directly:

```bash
dayone entry write --journal-id <journal-id> --body $'Look back\n\n![](dayone-moment://AFC7155130AF46E497A7C8D1C70D7731)'
```

Optionally pin attachment types explicitly:

```bash
dayone entry write --journal-id <journal-id> --body "Voice memo" --attach /path/to/memo.m4a --attach-type audio
```

Write from stdin:

```bash
printf '%s' 'My new entry from stdin' | dayone entry write --journal-id <journal-id> --body-stdin
```

Compose a new entry in an external editor:

```bash
dayone entry new --journal-id <journal-id> --editor hx
```

Save the text and exit the editor to queue the new entry locally. Run `dayone sync` to send the entry to Day One. If the text is empty, the CLI does not create an entry.

Edit an existing entry in your terminal editor:

```bash
dayone entry edit --entry-id <entry-id> --editor hx
```

To select an entry from a numbered list:

```bash
dayone entry edit --journal-id <journal-id> --select
```

To set a default for both commands, add an editor preference to `config.toml`:

```toml
[preferences]
editor = "hx"
```

The entry commands use `--editor` if you specify it. Otherwise, both commands and Ctrl+O check `[preferences].editor` in `config.toml`, then `$VISUAL`, then `$EDITOR`. If none is set, the CLI looks for Notepad on Windows or tries `vi`, `vim`, then `nano` on other platforms.

Soft-delete an entry (requires both journal and entry ids):

```bash
dayone entry delete --journal-id <journal-id> --entry-id <entry-id>
```

Copy an entry into another journal as a new entry (keeps its date, tags, location, weather, and other metadata):

```bash
dayone entry copy --journal-id <source-journal-id> --entry-id <entry-id> --to-journal-id <destination-journal-id>
```

In a shared journal, only the entry's author or the journal owner can copy it, matching the Day One apps. Entries with media can't be copied by the CLI yet; copy those from the iOS, Mac, or Android app.

List entries with projected fields (smaller JSON payloads):

```bash
dayone list entries --journal-id <journal-id> --fields id,date,tags,body
```

`--fields` accepts a comma-separated list of top-level entry keys. When omitted, full entry objects are returned. Missing keys are returned as `null`.

`--sort-method` accepts `entryDate` or `editDate`. When omitted, the command follows the journal's `sort_method` (defaulting to `entryDate` if unavailable). For cursor pagination, reuse the same `--sort` and `--sort-method` values between pages; changing either can skip or duplicate entries.

Full entry output includes `updated_at` and `user_edit_date` from the local store. Both fields also work with `--fields`. They contain strings, or `null` when unavailable:

- `updated_at` is the server update timestamp, or the local write timestamp before sync.
- `user_edit_date` is the user edit timestamp that `--sort-method editDate` uses.

The strings retain their stored format: RFC 3339 timestamps or Unix epoch milliseconds. These timestamps differ from `date`, which can refer to a backdated entry.

After `dayone sync`, automation can inspect these fields for new or changed entries, regardless of the entry date:

```bash
dayone list entries --journal-id <journal-id> --sort-method editDate --fields id,date,updated_at,user_edit_date
```

Paginate entries with offset mode:

```bash
dayone list entries --journal-id <journal-id> --limit 20 --offset 40
```

Paginate entries with cursor mode (opaque cursor token):

```bash
dayone list entries --journal-id <journal-id> --limit 20
# copy `next_cursor` from JSON output
dayone list entries --journal-id <journal-id> --limit 20 --cursor "<next_cursor>"
```

### Journals

Create a journal from flags:

```bash
dayone journal create --name "CLI Journal" --color "#2f5d62" --conceal true
```

Create from JSON:

```bash
dayone journal create --json '{"name":"JSON Journal","color":"#5f4b8b","hide_all_entries":true}'
```

`--json`/`--json-file` accept only editable metadata fields (`name`, `description`/`description_v2`, `color`, `sort_method`, `hide_on_this_day`, `hide_all_entries`, `hide_streaks`, `conceal`, `add_location_to_new_entries`, `comments_disabled`, `template_id`, `preset_id`). Any other field — notably the end-to-end `encryption` vault and server-managed fields like `participants`, `owner_id`, or `state` — is silently dropped, so a full journal JSON can be passed without corrupting managed data. The encryption vault is **not** user-settable; use `--e2e` to have it generated.

Create a shared journal (shared journals must be end-to-end encrypted):

```bash
dayone journal create --name "Shared Space" --shared --e2e
```

Shared journals require end-to-end encryption. Use `--e2e` to have the CLI generate the encrypted payload; it requires `dayone auth key-set` and a prior `dayone sync` so the CLI has your encryption key and synced user key material.

### Daily Chat

List daily chats:

```bash
dayone list daily-chat
```

Append a message:

```bash
dayone daily-chat add --message "Today I shipped a feature"
```

### Context Items

List synced context items:

```bash
dayone list context-items
```

Search context items:

```bash
dayone search context-items --query "playing tennis" --limit 20
```

## Encryption Key (for decrypt-enabled sync resources)

Shortcut during onboarding (login + key set):

```bash
dayone setup
```

Set key interactively:

```bash
dayone auth key-set
```

Set key from stdin:

```bash
printf '%s' 'your-encryption-key' | dayone auth key-set --key-stdin
```

Updating the encryption key resets stored sync cursors so the next `sync` re-pulls resources from the beginning.

## Profiles, credentials, and local data

Each profile has its own API host, authentication session, and SQLite database. List or switch profiles with:

```bash
dayone profile list
dayone profile set production
dayone --profile production sync
```

Authentication tokens are stored in the profile database. End-to-end encryption master keys are written to the operating system's credential store and verified there. If secure storage is unavailable or verification fails, the CLI stores the key in the profile database instead; `auth key-set` reports this as `"storage":"sqlite"`. On headless macOS, operations that need Keychain approval fail rather than opening an invisible prompt or silently changing storage. Rerun them interactively. Protect the profile directory as sensitive data, and do not delete it to fix a prompt.

Upgrading the CLI does not remove profile data. `DAYONE_CONFIG_DIR` changes where configuration and profile databases are loaded, so changing it can make an existing login appear to be missing.

## Configuration

Default config path uses your OS config directory (for example, `~/.config/dayone-cli` on many systems). The CLI stores settings in `config.toml`; for example, `[preferences].editor = "hx"` sets the default editor for `dayone entry edit`.

Override config directory:

```bash
DAYONE_CONFIG_DIR=/path/to/config dayone user-settings get
```

### Model cache

The CLI downloads the embedding model when a command first needs it. All profiles share the model cache, independent of the working directory:

| Platform | Default model cache |
| --- | --- |
| Linux | `$XDG_CACHE_HOME/dayone-cli/models`, or `~/.cache/dayone-cli/models` |
| macOS | `~/Library/Caches/dayone-cli/models` |
| Windows | `%LOCALAPPDATA%\dayone-cli\models` |

Set `FASTEMBED_CACHE_DIR` to override this location. The model library also accepts `HF_HOME`, which takes precedence if both variables are set. Use an absolute path for a location that does not depend on the working directory.

The CLI creates the cache directory when needed. If a filesystem operation fails, the error includes the cache path. The CLI does not change existing permissions or fall back to another directory.

The CLI stores downloaded model files here. Profile databases and credentials stay in their existing locations. If you delete the model cache, the CLI downloads the model again when needed.

**Upgrade note:** Earlier versions used `.fastembed_cache` in the directory where you ran the CLI. Without a cache override, the first command that needs the model downloads about 90 MB into the new location. That download requires internet access. The CLI does not search for, move, or delete old caches. Cache overrides continue to work unchanged.

After a command successfully uses the new cache, you can manually remove old `.fastembed_cache` directories that no other tool or CLI installation uses. To reuse an old cache instead, set `FASTEMBED_CACHE_DIR` to its absolute path, with no conflicting `HF_HOME` value.

### Shared secrets file (CLI)

On startup, before parsing arguments, the CLI loads `KEY=value` lines from `~/.config/dayone/secrets-cli` when that file exists (dotenv format, via the `dotenvy` crate). Values already set in the process environment are left unchanged, so explicit `export` / CI secrets take precedence. Use this for local CLI-only variables such as `DAYONE_API_HOST` without checking them into the repo.

### Telemetry and analytics

Telemetry is **off until you opt in**, regardless of locale or location. An interactive invocation that could collect telemetry asks for consent; pressing Enter declines. Unattended commands continue with telemetry off and never use piped input to request consent. Notices go to stderr so stdout remains machine-readable JSON. Existing installations must opt in too: seeing an older notice is not consent.

Manage the choice locally with `dayone telemetry status`, `dayone telemetry enable`, or `dayone telemetry disable`. The CLI stores the decision, disclosure version, and timestamp in `config.toml`. No reporting client starts during argument parsing, configuration loading, or consent resolution. Full collection details and outstanding release-review items are in [Telemetry](docs/telemetry.md).

The CLI uses Sentry for unexpected errors and Automattic Tracks for product-usage analytics. When enabled, Sentry reports can include the command, profile category (`production`, `staging`, or `custom`), OS/architecture, release, environment, and error chain. Before sending, the CLI removes Sentry's user and server-name fields, removes HTTP response bodies, and scrubs home paths, URLs, email-shaped strings, and long token-shaped strings from common message fields. Other server-provided error text can still appear, so use one of the opt-outs below if you do not want reports sent.

Tracks events contain command and event categories, booleans, a signed-in flag, version/platform information, subscription tier, outcomes, counts, and durations. They do not include journal content, titles, bodies, emails, or tokens. The ingestion service also derives approximate location from your IP address. This is pseudonymous personal data, not anonymous data. CLI analytics are **not linked to your Day One account**: every event is attributed only to a pseudonymous installation ID, before and after you sign in. Your Day One user id is never used as the analytics identity and is never sent. Tracks is disabled for staging and custom API endpoints unless `DAYONE_TRACKS_ENDPOINT` explicitly selects a development or test endpoint. Events are queued locally and flushed at the end of an invocation. A stalled Tracks request can delay exit by up to about 2.5 seconds, but analytics cannot change a command's result; unsent events are retried on a later run.

Both are disabled together by `dayone telemetry disable` or either of these (read from the environment, so they can live in `secrets-cli`):

- `DO_NOT_TRACK=1` (per [consoledonottrack.com](https://consoledonottrack.com/))
- `DAYONE_TELEMETRY=0` (also accepts `false`/`off`/`no`/`disabled`)

Analytics additionally respects your account's **Usage Statistics** setting (`track_usage_statistics`) once synced. The installation ID is created only when consent and the Tracks settings permit collection, and is stored in `config.toml` under `[analytics]`.

## Troubleshooting and support

### Authentication or Keychain failures

Run login and Keychain operations from an interactive terminal so the operating system can display authorization prompts:

```bash
dayone auth whoami
dayone auth login --email you@example.com
dayone auth key-set
```

If a Keychain operation requires interaction or appears stuck, cancel it, unlock the system credential store, and rerun it interactively. Avoid repeatedly deleting credentials or the SQLite database; that can strand encrypted local state.

### Queued or failed sync changes

Inspect the outbox without making a network request:

```bash
dayone outbox list
dayone outbox list --payload
```

`--payload` can contain journal text and private identifiers. Inspect it locally and share it only through a private support channel.

When `shared-journals-v2` is enabled, uploads to shared journals with “Anyone can edit” permissions check the server's read-only edit-lock endpoint. If another user or device holds an active lease, the upload stays pending with an `entry_edit_locked` message. Sync continues other eligible uploads and reports the outbox as `deferred`. A later sync rechecks the lease after a 30-second delay; waiting does not consume upload retry attempts. Once unlocked, the next eligible sync uploads the saved content with its original edit timestamp, without requiring `outbox retry`. A lease held by this CLI's user and device permits upload. Personal journals, author-only shared journals, entry deletions, and media uploads do not make this check.

The entry API handles both creation and updates. A newly created entry has no server lock: the documented missing-target response permits its upload. Other HTTP failures, unavailable endpoints, and malformed responses prevent upload and use the normal retry policy. The server must support `GET /api/shares/{journalId}/entries/{entryId}/lock` before this check can succeed.

This is advisory protection, not conflict-free editing. A lease can change after the check, and a completed edit can still conflict with an older queued version after the lease ends.

An actual server conflict (`outcome=dirty`) still fails the item and retains its payload for explicit recovery. After reviewing the retained payload and the current entry, explicitly requeue one failed item:

```bash
dayone outbox retry --id <outbox-id>
dayone sync
```

`retry` works locally and does not upload immediately. It preserves the original payload and edit timestamps, resets the attempt count, and leaves the previous error visible until the upload settles. The next upload checks the lease again. A snapshot without a saved edit timestamp fails rather than receiving a new timestamp. A newer local edit can replace queued work, so inspect retained contents before editing the same entry again.

To keep the text separately, use `entry write` without `--entry-id` to create a new entry. This is not an automatic copy of attachments or other metadata. Do not clear the failed item until you have recovered the content you need.

Clearing an item prevents that queued change from reaching the server:

```bash
dayone outbox clear --id <outbox-id>
dayone outbox clear --failed
```

Local entry data is not deleted or restored from the server by `outbox clear`, but the cleared operation will not sync unless another local edit queues it again. A later successful sync does not imply that all previously failed items were resolved; inspect `outbox list` for retained failures.

### Collecting diagnostics

`doctor` prints a privacy-safe JSON report of the CLI build, platform, configuration health, SQLite availability, aggregate local-data counts, session/key-storage state, sync metadata, and known local problems. It does not contact the Day One API, migrate or repair the database, or read Keychain secrets:

```bash
dayone doctor > dayone-doctor.json
```

The top-level `status` and `check_counts` support quick triage. Checks report `pass`, `finding`, `fail`, or `not_run`: findings need user context, while failures identify concrete breakage. Individual findings use stable codes plus impact and suggested action; configuration details distinguish an actual config file from built-in fallback defaults.

The `embedding_index` check counts missing, stale, and current source hashes for live entries with searchable text. It reports counts only and does not load the model or validate stored vectors. Check the JSON status and findings for local problems.

If `doctor` reports missing or stale embeddings, repair them without a sync:

```bash
dayone embeddings recalculate-entries --only-outdated
```

This command skips entries whose stored hash matches their current searchable text. Add `--journal-id` or `--entry-id` to limit the repair. The JSON field `recalculated` counts the embeddings that the command replaced or added. Omit `--only-outdated` to rebuild all eligible embeddings in the selected scope.

Raw journal and entry IDs are excluded by default. For deliberate local investigation, `dayone doctor --include-private-identifiers` includes them and marks the report private; journal names and entry content remain excluded.

To reproduce a command failure with structured timing and subsystem checkpoints, write a local JSONL trace:

```bash
dayone --trace-file ~/Desktop/dayone-trace.jsonl sync
```

The file must not already exist. Traces are capped at 1 MiB, never contain raw command arguments or payloads, and are never uploaded automatically. A random invocation ID links any matching Sentry error without identifying the account. Telemetry opt-outs remain in effect.

Do not send your profile database, `secrets-cli`, authentication tokens, encryption keys, or `outbox list --payload` output. Contact [Day One Support](https://dayone.me/support) with the doctor report or trace and the normal command error.

## Launch scope and limitations

The first supported release covers npm and GitHub binary distribution, authentication and profiles, local-first sync, journal and entry workflows, comments, supported media, Daily Chat, context items, search, and the terminal UI.

Important limits:

- Existing-entry updates are safe only for content the CLI can represent. Do not use the CLI to edit entries containing unsupported features such as drawings, highlighting, pinned state, extended embeds, AI metadata, or route data.
- Some sync failures require manual outbox inspection; not every conflict is automatically resolved.
- macOS Intel, Windows x64, and Linux `-no-embeddings` builds do not provide semantic embedding search. Keyword search remains available.
- Windows x64 is supported, but Windows code signing is not part of the first release; SmartScreen may warn on a downloaded binary.
- Homebrew, Cargo publishing, package marketplaces, MCP, automatic location detection, geocoding, and full native-app feature parity are not launch features.

## Output and notes

- Command output is structured JSON.
- `sync` progress logs are written to stderr with `[sync]` prefixes.
- Auth/session data is persisted locally in SQLite.
- Encryption master keys use the system credential store when available. SQLite fallback occurs when secure storage is unavailable or verification fails; headless authorization requirements fail instead.
- Attachment uploads are local-first: `entry write` queues metadata and originals; `sync` uploads entry metadata first, then original binaries.
- Attachment constraints: max `500MB` per file, with supported families image/video/audio/pdf.

## License

GNU GPL v2 or later (`GPL-2.0-or-later`). See [`LICENSE-NOTICE`](LICENSE-NOTICE) for the project grant and [`LICENSE`](LICENSE) for the complete GPLv2 terms.
