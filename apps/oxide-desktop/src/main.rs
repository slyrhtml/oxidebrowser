mod app;
mod browser;
mod chrome;
mod gpu;
mod layouter;
mod loader;
mod pages;
mod screenshot;
mod script;
mod tabs;
mod theme;
mod ui;

use std::{path::PathBuf, process::ExitCode, sync::Arc};

use browser::Action;

const HELP: &str = "\
Usage: oxide [options] [address ...]

Each address opens in its own tab.

  --javascript             run the scripts of pages (experimental)
  --screenshot <file.png>  render the interface to a PNG and exit
  --script <file.js>       run a script without a window and exit; repeat to
                           run several, one after another
  --size <W>x<H>           screenshot size in points (default 1200x800)
  --theme <light|dark>     start with this theme
  --settings               start with settings open
  --help                   show this help

Set RUST_LOG to change log detail, for example RUST_LOG=debug.";

struct Options {
    addresses: Vec<String>,
    screenshot: Option<PathBuf>,
    scripts: Vec<PathBuf>,
    shot: screenshot::Shot,
    theme: Option<egui::ThemePreference>,
    settings: bool,
    javascript: bool,
}

/// Returns `None` when help was requested.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        addresses: Vec::new(),
        screenshot: None,
        scripts: Vec::new(),
        shot: screenshot::Shot::default(),
        theme: None,
        settings: false,
        javascript: false,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--screenshot" => options.screenshot = Some(value()?.into()),
            "--script" => options.scripts.push(value()?.into()),
            "--settings" => options.settings = true,
            "--javascript" => options.javascript = true,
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

fn run() -> Result<ExitCode, String> {
    let Some(options) = parse(std::env::args().skip(1))? else {
        println!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    };
    let Options {
        addresses,
        screenshot,
        scripts,
        shot,
        theme,
        settings,
        javascript,
    } = options;
    if !scripts.is_empty() {
        return Ok(script::run(&scripts));
    }
    let build = move |ctx: egui::Context| {
        let mut ui = ui::Ui::new(Arc::new(move || ctx.request_repaint()));
        ui.chrome.show_settings = settings;
        ui.browser.settings.javascript = javascript;
        if let Some(theme) = theme {
            ui.browser.settings.theme = theme;
        }
        for (index, address) in addresses.into_iter().enumerate() {
            if index > 0 {
                ui.browser.apply(Action::NewTab);
            }
            ui.browser
                .apply(Action::Navigate(absolute_if_file(address)));
        }
        ui
    };
    match screenshot {
        Some(path) => {
            let ctx = egui::Context::default();
            screenshot::capture(&ctx, &mut build(ctx.clone()), &shot, &path)
        }
        None => app::run(build),
    }?;
    Ok(ExitCode::SUCCESS)
}

/// Lets the command line name files relative to the working directory, with an
/// optional `#fragment`.
fn absolute_if_file(address: String) -> String {
    let (path, fragment) = match address.split_once('#') {
        Some((path, fragment)) if !std::path::Path::new(&address).exists() => {
            (path, Some(fragment))
        }
        _ => (address.as_str(), None),
    };
    match std::fs::canonicalize(path).map(oxide_engine::Url::from_file_path) {
        Ok(Ok(mut url)) => {
            url.set_fragment(fragment);
            url.into()
        }
        _ => address,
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
        Ok(code) => code,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
