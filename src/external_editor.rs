//! Launch an external editor with a private file for the entry body.

use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow};
use tempfile::TempDir;

pub fn resolve_editor(explicit: Option<&str>, configured: Option<&str>) -> Result<String> {
    let visual = env::var("VISUAL").ok();
    let editor = env::var("EDITOR").ok();
    if let Some(command) = [explicit, configured, visual.as_deref(), editor.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|command| !command.is_empty())
    {
        return Ok(command.to_owned());
    }

    let candidates: &[&str] = if cfg!(windows) {
        &["notepad"]
    } else {
        &["vi", "vim", "nano"]
    };
    candidates
        .iter()
        .find(|&&candidate| command_exists(candidate))
        .map(|&candidate| candidate.to_owned())
        .ok_or_else(|| {
            anyhow!(
                "no editor found; set VISUAL or EDITOR, or set [preferences].editor in config.toml"
            )
        })
}

fn command_exists(command: &str) -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| {
        if dir.join(command).is_file() {
            return true;
        }
        if cfg!(windows) {
            let path_ext = env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_owned());
            return path_ext
                .split(';')
                .filter(|ext| !ext.trim().is_empty())
                .any(|ext| dir.join(format!("{command}{ext}")).is_file());
        }
        false
    })
}

/// The entry's text on disk while the editor has it: `entry.md` inside a
/// private temp directory (0700 on Unix). Editors write swap, backup and
/// atomic-save files next to the file they edit, so the directory, not just
/// the file, has to be private; dropping it removes all of them.
pub struct EditFile {
    dir: TempDir,
    path: PathBuf,
}

impl EditFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Keep the directory and file on disk (they hold unsaved text) and
    /// return the file's path.
    pub fn keep(self) -> PathBuf {
        let dir = self.dir.keep();
        dir.join(self.path.file_name().unwrap_or_default())
    }
}

/// Write `text` to a fresh `entry.md` in a new private temp directory. The
/// file is closed before this returns: on Windows an open handle would stop
/// editors from saving over it.
pub fn write_temp(text: &str) -> Result<EditFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("dayone-edit-");
    // tempfile leaves a directory to the umask (often 0755) unless told.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .tempdir()
        .context("failed to create temp directory")?;
    let path = dir.path().join("entry.md");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .context("failed to write temp file")?;
    Ok(EditFile { dir, path })
}

/// Run `editor` on `path` and wait for it to exit. The editor may carry its
/// own arguments (`code --wait`), so on Unix it runs through `sh`, as git does,
/// with the path passed as a separate argument rather than spliced into the
/// command string.
pub fn run_editor(editor: &str, path: &Path) -> Result<()> {
    let mut cmd = if cfg!(windows) {
        let mut parts = windows_command_parts(editor).into_iter();
        let program = parts
            .next()
            .ok_or_else(|| anyhow!("no editor configured"))?;
        let mut cmd = Command::new(program);
        cmd.args(parts);
        cmd.arg(path);
        cmd
    } else {
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(format!("{editor} \"$@\""))
            .arg("sh")
            .arg(path);
        cmd
    };
    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to start `{editor}`"))?;
    let status = {
        // The terminal is out of raw mode while the editor runs, so Ctrl+C
        // there signals the whole foreground process group. Let it stop the
        // editor but not us, as git and POSIX system() do; the child was
        // spawned first, so it keeps the default handlers.
        let _ignore = IgnoreInterrupts::new();
        child.wait()
    }
    .with_context(|| format!("failed to wait for `{editor}`"))?;
    if !status.success() {
        return Err(anyhow!("`{editor}` exited with {status}"));
    }
    Ok(())
}

/// Ignores SIGINT and SIGQUIT while any instance is alive, then restores the
/// previous handlers. Signal dispositions are process-wide, so instances share
/// one count: the first installs `SIG_IGN`, the last restores. That keeps
/// overlapping instances (parallel tests) from restoring each other's
/// `SIG_IGN`. A no-op outside Unix.
struct IgnoreInterrupts(());

#[cfg(unix)]
mod interrupts {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    pub(super) type Saved = [(libc::c_int, libc::sighandler_t); 2];

    /// Live instance count, and the handlers to restore when it drops to 0.
    static STATE: Mutex<(usize, Saved)> = Mutex::new((
        0,
        [
            (libc::SIGINT, libc::SIG_DFL),
            (libc::SIGQUIT, libc::SIG_DFL),
        ],
    ));

    pub(super) fn lock() -> MutexGuard<'static, (usize, Saved)> {
        STATE.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl IgnoreInterrupts {
    fn new() -> Self {
        #[cfg(unix)]
        {
            let mut state = interrupts::lock();
            if state.0 == 0 {
                for (sig, saved) in &mut state.1 {
                    // SAFETY: SIG_IGN installs no Rust code as a handler.
                    *saved = unsafe { libc::signal(*sig, libc::SIG_IGN) };
                }
            }
            state.0 += 1;
        }
        Self(())
    }
}

impl Drop for IgnoreInterrupts {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let mut state = interrupts::lock();
            state.0 -= 1;
            if state.0 == 0 {
                for &(sig, saved) in &state.1 {
                    // SIG_ERR means signal() failed in new(): nothing changed.
                    if saved != libc::SIG_ERR {
                        // SAFETY: restores the disposition signal() returned.
                        unsafe {
                            libc::signal(sig, saved);
                        }
                    }
                }
            }
        }
    }
}

/// Split a Windows editor setting into program and arguments. A setting that
/// names an existing file is the program as a whole, spaces and all
/// (`C:\Program Files\Notepad++\notepad++.exe`); otherwise split on
/// whitespace outside double quotes, dropping the quotes
/// (`"C:\Program Files\Microsoft VS Code\bin\code.cmd" --wait`).
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_command_parts(editor: &str) -> Vec<String> {
    let editor = editor.trim();
    if Path::new(editor).is_file() {
        return vec![editor.to_string()];
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut started = false;
    for c in editor.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                started = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if started {
                    parts.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        parts.push(current);
    }
    parts
}

/// Whether the editor left the text as it was, ignoring the line-ending and
/// trailing-newline changes `normalize_edited` undoes.
pub fn is_unchanged(original: &str, normalized: &str) -> bool {
    normalized == original.replace("\r\n", "\n")
}

/// Undo what an editor does to text it didn't change: CRLF line endings, and a
/// trailing newline that most editors add on save.
pub fn normalize_edited(original: &str, edited: &str) -> String {
    let mut text = edited.replace("\r\n", "\n");
    if !original.ends_with('\n') && text.ends_with('\n') {
        text.pop();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn sigint_disposition() -> libc::sighandler_t {
        // SAFETY: a null new action only reads the current one.
        unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            assert_eq!(
                libc::sigaction(libc::SIGINT, std::ptr::null(), &mut current),
                0
            );
            current.sa_sigaction
        }
    }

    #[cfg(unix)]
    #[test]
    fn overlapping_interrupt_guards_restore_the_original_handler() {
        let _serial = interrupts_test_lock();
        let original = sigint_disposition();
        let first = IgnoreInterrupts::new();
        let second = IgnoreInterrupts::new();
        assert_eq!(sigint_disposition(), libc::SIG_IGN);
        // Dropped out of order, as parallel editor runs might be.
        drop(first);
        assert_eq!(sigint_disposition(), libc::SIG_IGN, "still one alive");
        drop(second);
        assert_eq!(sigint_disposition(), original);
    }

    /// Serializes tests that inspect the process-wide SIGINT disposition.
    #[cfg(unix)]
    fn interrupts_test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn editor_override_precedes_configuration() {
        assert_eq!(resolve_editor(Some(" hx "), Some("vi")).unwrap(), "hx");
        assert_eq!(resolve_editor(Some("  "), Some(" nvim ")).unwrap(), "nvim");
    }

    #[test]
    fn normalize_drops_only_the_added_newline() {
        assert_eq!(normalize_edited("hi", "hi\n"), "hi");
        assert_eq!(normalize_edited("hi\n", "hi\n"), "hi\n");
        assert_eq!(normalize_edited("hi", "hi\n\n"), "hi\n");
        assert_eq!(normalize_edited("a\nb", "a\r\nb\r\n"), "a\nb");
    }

    #[test]
    fn temp_file_holds_text_and_is_private() {
        let file = write_temp("hello").expect("temp file");
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), "hello");
        assert_eq!(file.path().extension().unwrap(), "md");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(file.path()), 0o600);
            assert_eq!(mode(file.path().parent().unwrap()), 0o700);
        }
    }

    #[test]
    fn dropping_removes_editor_side_files_and_keep_preserves_them() {
        let file = write_temp("x").expect("temp file");
        let dir = file.path().parent().unwrap().to_path_buf();
        // What an editor leaves beside the file: a swap or backup file.
        std::fs::write(dir.join(".entry.md.swp"), "swap").unwrap();
        drop(file);
        assert!(!dir.exists());

        let file = write_temp("x").expect("temp file");
        let kept = file.keep();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "x");
        std::fs::remove_dir_all(kept.parent().unwrap()).unwrap();
    }

    #[test]
    fn unchanged_ignores_line_endings_of_the_original() {
        assert!(is_unchanged(
            "a\r\nb",
            &normalize_edited("a\r\nb", "a\r\nb\r\n")
        ));
        assert!(!is_unchanged("a\r\nb", "a\nc"));
    }

    #[test]
    fn windows_commands_split_outside_quotes() {
        assert_eq!(windows_command_parts("notepad"), ["notepad"]);
        assert_eq!(
            windows_command_parts(r#""C:\Program Files\VS Code\code.cmd" --wait"#),
            [r"C:\Program Files\VS Code\code.cmd", "--wait"]
        );
        assert_eq!(windows_command_parts("  code  --wait "), ["code", "--wait"]);
        assert_eq!(windows_command_parts(r#"edit """#), ["edit", ""]);
    }

    #[test]
    fn windows_command_naming_an_existing_file_is_not_split() {
        let dir = tempfile::Builder::new()
            .prefix("my editors ")
            .tempdir()
            .unwrap();
        let program = dir.path().join("my editor.exe");
        std::fs::write(&program, "").unwrap();
        let program = program.to_str().unwrap();
        assert_eq!(windows_command_parts(program), [program]);
    }

    #[cfg(unix)]
    #[test]
    fn editor_with_arguments_edits_the_file() {
        #[cfg(unix)]
        let _serial = interrupts_test_lock();
        let file = write_temp("old").expect("temp file");
        // Stand-in editor: a shell command with its own arguments, as
        // `code --wait` would be, that rewrites the file it is given.
        run_editor("sh -c 'printf new > \"$1\"' editor", file.path()).expect("editor runs");
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn editor_gets_a_path_with_spaces_and_shell_characters_intact() {
        #[cfg(unix)]
        let _serial = interrupts_test_lock();
        let dir = tempfile::Builder::new()
            .prefix("a b $(x) 'q' ")
            .tempdir()
            .unwrap();
        let path = dir.path().join("entry.md");
        std::fs::write(&path, "old").unwrap();
        run_editor("sh -c 'printf new > \"$1\"' editor", &path).expect("editor runs");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn failing_editor_is_an_error() {
        #[cfg(unix)]
        let _serial = interrupts_test_lock();
        let file = write_temp("x").expect("temp file");
        assert!(run_editor("false", file.path()).is_err());
    }
}
