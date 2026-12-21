mod app;
mod args;
mod view;

use app::App;
use args::{ParseOutcome, RunOptions, parse_args};
use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    error::Error,
    io::{self, Stdout, Write},
    time::Duration,
};

struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = io::stdout().write_all(b"\x1b[?2026l");
        let _ = execute!(
            io::stdout(),
            DisableMouseCapture,
            DisableBracketedPaste,
            LeaveAlternateScreen,
            Show
        );
    }
}

fn main() {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(ParseOutcome::Help(help)) => {
            println!("{help}");
            return;
        }
        Ok(ParseOutcome::Run(options)) => options,
        Err(error) => {
            eprintln!("tui-preview: {error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = run(options) {
        eprintln!("tui-preview: {error}");
        std::process::exit(1);
    }
}

fn run(options: RunOptions) -> Result<(), Box<dyn Error>> {
    enable_raw_mode()?;
    let _cleanup = Cleanup;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableMouseCapture
    )?;
    let mut app = App::new(options.clone());
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    if let Some(task) = options.task {
        app.start_task(task);
    }
    run_loop(&mut terminal, &mut app)
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
) -> Result<(), Box<dyn Error>> {
    while !app.quit {
        app.tick();
        if event::poll(Duration::ZERO)? {
            handle_event(app, event::read()?);
        }
        if app.quit {
            break;
        }
        draw_synchronized(terminal, app)?;
        if event::poll(Duration::from_millis(80))? {
            handle_event(app, event::read()?);
        }
    }
    Ok(())
}

fn handle_event(app: &mut App, event: Event) {
    match event {
        Event::Key(key) => app.handle_key(key),
        Event::Paste(text) => app.paste(&text),
        Event::Mouse(mouse) => match mouse.kind {
            MouseEventKind::ScrollUp => app.scroll_by(-3),
            MouseEventKind::ScrollDown => app.scroll_by(3),
            _ => {}
        },
        Event::Resize(_, _) => {}
        _ => {}
    }
}

fn draw_synchronized(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let mut stdout = io::stdout();
    let result = stdout
        .write_all(b"\x1b[?2026h")
        .and_then(|_| stdout.flush())
        .and_then(|_| terminal.draw(|frame| view::draw(frame, app)).map(|_| ()));
    let end = stdout
        .write_all(b"\x1b[?2026l")
        .and_then(|_| stdout.flush());
    match result {
        Ok(()) => end,
        Err(error) => {
            let _ = end;
            Err(error)
        }
    }
}
