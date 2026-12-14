//! `oxide --script`: runs script files without opening a window. Page scripts
//! are not run yet, so these have no `document`.

use std::{io::Write, path::PathBuf, process::ExitCode};

use oxide_script::{Level, Realm};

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
        let name = path.display();
        let failed = match std::fs::read_to_string(path) {
            Ok(source) => realm
                .run(&source)
                .err()
                .map(|error| format!("{name}:{error}")),
            Err(error) => Some(format!("{name}: {error}")),
        };
        if let Some(failed) = failed {
            let _ = writeln!(std::io::stderr(), "{failed}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
