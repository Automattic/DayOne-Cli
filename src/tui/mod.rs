mod actions;
mod app;
pub mod data;
mod editor;
mod event;
mod markdown;
mod preview;
mod ui;
mod watch;

use std::io;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::cursor::{SetCursorStyle, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyEventKind, poll, read,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::external_editor as external;
use crate::store::sqlite::Store;
use crate::tui::app::{App, ExternalEditOutcome, ExternalEditRequest, kept_notice};
use crate::tui::event::translate;
use crate::tui::markdown::make_skin;
use crate::tui::watch::DbWatcher;

/// Put the terminal into the TUI's mode: raw input, alternate screen, mouse
/// capture, bracketed paste.
fn enter_tui_terminal() -> Result<()> {
    enable_raw_mode().context("failed to enable raw mode")?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste,
        // A bar cursor sits at the insertion point (left edge of the cell)
        // rather than covering the cell to its right, so edit-mode typing and
        // backspace land where the cursor visually is. The cursor is only
        // shown in edit mode, so a bar everywhere is harmless.
        SetCursorStyle::SteadyBar,
    )
    .context("failed to enter alternate screen")?;
    Ok(())
}

/// Undo `enter_tui_terminal`, best effort: used on exit, on panic, and while
/// an external editor has the terminal.
fn leave_tui_terminal() {
    let _ = execute!(
        io::stdout(),
        SetCursorStyle::DefaultUserShape,
        // Browse mode hides the cursor; whatever runs next needs it back.
        Show,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = disable_raw_mode();
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        enter_tui_terminal()?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        leave_tui_terminal();
    }
}

/// Run the user's editor on a temp copy of the entry: hand it the terminal,
/// take the terminal back with a full redraw, then let `App` apply the result.
fn run_external_edit(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    store: &Store,
    request: ExternalEditRequest,
    configured_editor: Option<&str>,
) -> Result<()> {
    let editor = match external::resolve_editor(None, configured_editor) {
        Ok(editor) => editor,
        Err(e) => {
            app.status = Some(e.to_string());
            return Ok(());
        }
    };
    let file = match external::write_temp(&request.text) {
        Ok(file) => file,
        Err(e) => {
            app.status = Some(format!("external edit failed: {e:#}"));
            return Ok(());
        }
    };
    leave_tui_terminal();
    let outcome = match external::run_editor(&editor, file.path()) {
        Err(e) => ExternalEditOutcome::Failed(format!("{e:#}")),
        Ok(()) => match std::fs::read_to_string(file.path()) {
            Ok(text) => ExternalEditOutcome::Edited(text),
            Err(e) => {
                ExternalEditOutcome::Unreadable(format!("could not read the edited file: {e}"))
            }
        },
    };
    // The editor drew over the screen, so ratatui's idea of it is stale.
    if let Err(e) = enter_tui_terminal().and_then(|()| Ok(terminal.clear()?)) {
        // No TUI to report in: keep the text and name the file on stderr,
        // not in the error, which can reach crash reporting.
        let kept = file.keep();
        leave_tui_terminal();
        eprintln!("dayone: {}", kept_notice(&kept, "the TUI could not resume"));
        return Err(e.context("the TUI could not resume after the external editor"));
    }
    if app.finish_external_edit(store, request, outcome, file.path()) {
        file.keep();
    }
    Ok(())
}

pub fn run(
    store: &Store,
    profile_name: &str,
    base_url: &str,
    configured_editor: Option<&str>,
) -> Result<()> {
    let _guard = TerminalGuard::enter()?;
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        leave_tui_terminal();
        default_hook(info);
    }));

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend).context("failed to init terminal")?;

    let mut watcher = DbWatcher::new(store)?;
    let mut app = App::new(profile_name.to_string(), base_url, store)?;
    let skin = make_skin();

    app.ensure_middle_loaded(store);
    app.ensure_right_loaded(store);
    if watcher.changed()? {
        app.refresh_from_store(store, base_url);
    }
    let tick = Duration::from_millis(500);
    // Footer status messages auto-clear so they don't linger as stale state.
    // The `tick`-bounded poll guarantees we re-check the deadline at least
    // twice a second even when the user is idle.
    let status_ttl = Duration::from_secs(4);
    let mut last_status = app.status.clone();
    let mut status_at = app.status.as_ref().map(|_| Instant::now());

    // Draw once, then redraw after input or after another SQLite connection
    // commits new data. `poll` keeps the TUI responsive without busy-looping.
    terminal.draw(|frame| ui::draw(frame, &mut app, &skin))?;
    loop {
        let mut should_draw = false;
        if poll(tick)? {
            let ev = read()?;
            // Ignore key-release events so one physical press doesn't fire twice.
            if let Event::Key(k) = &ev
                && k.kind != KeyEventKind::Press
            {
                continue;
            }
            // A key press dismisses a notice and does nothing else, so a stray
            // key can't act before the notice has been read.
            if matches!(ev, Event::Key(_)) && app.dismiss_notice() {
                terminal.draw(|frame| ui::draw(frame, &mut app, &skin))?;
                continue;
            }
            let action = translate(
                app.focus,
                app.pane_rects,
                app.is_editing(),
                app.prompt(),
                ev,
            );
            app.apply(action, store);
            if let Some(request) = app.take_external_edit() {
                run_external_edit(&mut terminal, &mut app, store, request, configured_editor)?;
                // Time spent in the editor doesn't count toward the result
                // message's display time, even if it repeats the last one.
                last_status = None;
            }
            should_draw = true;
        }

        if watcher.changed()? {
            app.refresh_from_store(store, base_url);
            should_draw = true;
        }

        // Restart the auto-clear timer whenever the message changes; expire it
        // once it has been visible for `status_ttl`.
        if app.status != last_status {
            last_status = app.status.clone();
            status_at = app.status.as_ref().map(|_| Instant::now());
        }
        if let Some(shown_at) = status_at
            && shown_at.elapsed() >= status_ttl
        {
            app.status = None;
            last_status = None;
            status_at = None;
            should_draw = true;
        }

        if app.should_quit {
            break;
        }
        if should_draw {
            terminal.draw(|frame| ui::draw(frame, &mut app, &skin))?;
        }
    }
    Ok(())
}
