mod app;
mod browser;
mod chrome;
mod gpu;
mod screenshot;
mod tabs;
mod theme;
mod ui;

use std::{path::PathBuf, process::ExitCode};

use browser::Action;

const HELP: &str = "\
Usage: oxide [options] [address ...]

Each address opens in its own tab.

  --screenshot <file.png>  render the interface to a PNG and exit
  --size <W>x<H>           screenshot size in points (default 1200x800)
  --theme <light|dark>     start with this theme
  --settings               start with settings open
  --help                   show this help

Set RUST_LOG to change log detail, for example RUST_LOG=debug.";

struct Options {
    addresses: Vec<String>,
    screenshot: Option<PathBuf>,
    shot: screenshot::Shot,
    theme: Option<egui::ThemePreference>,
    settings: bool,
}

/// Returns `None` when help was requested.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        addresses: Vec::new(),
        screenshot: None,
        shot: screenshot::Shot::default(),
        theme: None,
        settings: false,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--screenshot" => options.screenshot = Some(value()?.into()),
            "--settings" => options.settings = true,
            "--size" => {
                let size = value()?;
                options.shot.size = size
                    .split_once('x')
                    .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
                    .ok_or(format!("bad size {size:?}, expected WxH"))?;
            }
            "--theme" => {
                options.theme = Some(match value()?.as_str() {
                    "light" => egui::ThemePreference::Light,
                    "dark" => egui::ThemePreference::Dark,
                    other => return Err(format!("unknown theme {other:?}")),
                });
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            _ => options.addresses.push(arg),
        }
    }
    Ok(Some(options))
}

fn run() -> Result<(), String> {
    let Some(options) = parse(std::env::args().skip(1))? else {
        println!("{HELP}");
        return Ok(());
    };
    let mut ui = ui::Ui::default();
    ui.chrome.show_settings = options.settings;
    if let Some(theme) = options.theme {
        ui.browser.settings.theme = theme;
    }
    for (index, address) in options.addresses.into_iter().enumerate() {
        if index > 0 {
            ui.browser.apply(Action::NewTab);
        }
        ui.browser
            .apply(Action::Navigate(absolute_if_file(address)));
    }
    match options.screenshot {
        Some(path) => screenshot::capture(&mut ui, &options.shot, &path),
        None => app::run(ui),
    }
}

/// Lets the command line name files relative to the working directory.
fn absolute_if_file(address: String) -> String {
    match std::fs::canonicalize(&address) {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => address,
    }
}

fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "warn,oxide=info".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
