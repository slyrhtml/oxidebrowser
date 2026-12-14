//! `oxide --script`: runs script and module files without opening a window.
//! There is no page, so they have no `document`.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use oxide_engine::{Url, resolve_module};
use oxide_script::{Level, ModuleSource, Modules, Realm};

/// The largest module file that is read, in bytes.
const MAX_MODULE: u64 = 4 * 1024 * 1024;

/// Modules as files, named by `file:` addresses.
struct Files {
    /// What an `import()` outside a module is relative to.
    script: Url,
}

impl Modules for Files {
    fn resolve(&mut self, from: &str, specifier: &str) -> Result<String, String> {
        let from = Url::parse(from).unwrap_or_else(|_| self.script.clone());
        resolve_module(&from, specifier).map(String::from)
    }

    fn load(&mut self, address: &str) -> Result<ModuleSource, String> {
        let path = Url::parse(address)
            .ok()
            .filter(|url| url.scheme() == "file")
            .and_then(|url| url.to_file_path().ok())
            .ok_or("only files can be imported here")?;
        // An import is not to be a way to show what is in any other file.
        let script = path.extension().is_some_and(|e| e == "js" || e == "mjs");
        if !script {
            return Err("only `.js` and `.mjs` files can be imported".to_owned());
        }
        let file = std::fs::File::open(&path).map_err(|error| error.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("not a regular file".to_owned());
        }
        let mut text = String::new();
        file.take(MAX_MODULE + 1)
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        if text.len() as u64 > MAX_MODULE {
            return Err("the file is too large".to_owned());
        }
        Ok(ModuleSource {
            text,
            address: address.to_owned(),
        })
    }
}

fn address(path: &Path) -> Result<Url, String> {
    let whole = std::path::absolute(path).map_err(|error| error.to_string())?;
    Url::from_file_path(whole).map_err(|()| "not a file path".to_owned())
}

/// Runs one file. A `.mjs` file is a module; any other is a script.
fn run_file(realm: &mut Realm, path: &Path) -> Result<(), String> {
    let here = address(path)?;
    let mut files = Files {
        script: here.clone(),
    };
    if path.extension().is_some_and(|e| e == "mjs") {
        return realm
            .import(here.as_str(), &mut files)
            .map_err(|error| error.to_string());
    }
    let source = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let ran = realm.run(&source).map(drop);
    ran.and(realm.load_imports(&mut files))
        .map_err(|error| error.to_string())
}

/// Runs the files one after another in one realm, as the scripts of a page
/// are, stopping at the first that fails.
pub fn run(files: &[PathBuf]) -> ExitCode {
    let mut realm = Realm::new();
    // A pipe that has been closed is no reason to panic.
    realm.on_console(|level, line| {
        let _ = match level {
            Level::Warn | Level::Error => writeln!(std::io::stderr(), "{line}"),
            _ => writeln!(std::io::stdout(), "{line}"),
        };
    });
    for path in files {
        if let Err(error) = run_file(&mut realm, path) {
            let _ = writeln!(std::io::stderr(), "{}:{error}", path.display());
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
