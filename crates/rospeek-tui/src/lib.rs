use std::{
    io::{IsTerminal, stdout},
    path::PathBuf,
    sync::{Arc, mpsc::channel},
};

use anyhow::{Context, bail};
use crossterm::{
    clipboard::CopyToClipboard,
    event::{Event, KeyEventKind},
    execute,
};
use rospeek_app::backend::ReaderBackend;
use rospeek_core::RosPeekResult;

pub mod app;
mod list;
mod messages;
mod plot;
mod topics;
mod ui;

use app::App;

enum Wake {
    Input(std::io::Result<Event>),
    /// The worker has a result.
    Worker,
}

/// Runs the TUI application until the user quits.
///
/// # Arguments
/// * `bag` - Path to the bag file to open.
pub fn run(bag: PathBuf) -> RosPeekResult<()> {
    if !stdout().is_terminal() {
        bail!("The TUI requires a terminal");
    }

    // wait for both inputs and the worker, instead of polling them
    let (tx, wakes) = channel();
    let notify = tx.clone();
    let mut app = App::<ReaderBackend>::open(
        bag,
        Arc::new(move || {
            let _ = notify.send(Wake::Worker);
        }),
    );

    let mut terminal = ratatui::try_init().context("Failed to initialize the terminal")?;
    std::thread::spawn(move || {
        loop {
            let event = crossterm::event::read();
            let failed = event.is_err();
            if tx.send(Wake::Input(event)).is_err() || failed {
                break;
            }
        }
    });

    let mut run = || -> RosPeekResult<()> {
        while !app.should_quit() {
            terminal.draw(|frame| app.draw(frame))?;
            match wakes.recv()? {
                // releases are also reported on Windows
                Wake::Input(Ok(Event::Key(key))) if key.kind != KeyEventKind::Release => {
                    app.handle_key(key);
                }
                // draw again, since the terminal can be resized
                Wake::Input(Ok(_)) => {}
                Wake::Input(Err(e)) => return Err(e.into()),
                Wake::Worker => app.handle_events(),
            }
            if let Some(text) = app.take_copied() {
                // the terminal sets the clipboard, so that this also works over SSH
                execute!(stdout(), CopyToClipboard::to_clipboard_from(text))?;
            }
        }
        Ok(())
    };
    let result = run();
    ratatui::restore();
    result
}
