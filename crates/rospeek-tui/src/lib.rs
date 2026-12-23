use std::{
    io::{IsTerminal, stdout},
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{RecvTimeoutError, channel},
    },
    time::{Duration, Instant},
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

/// Interval to draw during the playback.
const FRAME_INTERVAL: Duration = Duration::from_millis(50);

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

    // time of the previous frame during the playback
    let mut last_tick: Option<Instant> = None;
    let mut run = || -> RosPeekResult<()> {
        while !app.should_quit() {
            // include the time for decoding and drawing, so that the speed does not depend on it
            let now = Instant::now();
            if let Some(last) = last_tick {
                app.tick(now - last);
            }
            last_tick = app.is_playing().then_some(now);

            terminal.draw(|frame| app.draw(frame))?;
            let wake = if app.is_playing() {
                let remaining = FRAME_INTERVAL.saturating_sub(now.elapsed());
                match wakes.recv_timeout(remaining) {
                    Ok(wake) => Some(wake),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(e) => return Err(e.into()),
                }
            } else {
                Some(wakes.recv()?)
            };
            let Some(wake) = wake else {
                continue;
            };
            match wake {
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
