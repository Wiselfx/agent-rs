mod app;
mod args;
mod view;

use app::App;
use args::{ParseOutcome, RunOptions, parse_args};
use crossterm::{
    cursor::Show,
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    error::Error,
    io::{self, Stdout},
    time::Duration,
};

struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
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
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    let mut app = App::new(options.clone());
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
        terminal.draw(|frame| view::draw(frame, app))?;
        if event::poll(Duration::from_millis(80))? {
            match event::read()? {
                Event::Key(key) => app.handle_key(key),
                Event::Paste(text) => app.paste(&text),
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
        app.tick();
    }
    Ok(())
}
