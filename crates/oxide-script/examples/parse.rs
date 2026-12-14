//! Says whether Oxide Script can read each file given, and why not if not.
//! A file that is not a script is tried as a module.
//!
//! `cargo run -p oxide-script --example parse -- script.js`

fn main() {
    for path in std::env::args().skip(1) {
        match std::fs::read(&path) {
            Ok(bytes) => {
                let source = String::from_utf8_lossy(&bytes);
                match oxide_script::parse(&source) {
                    Ok(program) => println!("{path}: {} statements", program.body.len()),
                    Err(as_script) => match oxide_script::parse_module(&source) {
                        Ok(module) => {
                            let count = module.body.body.len();
                            println!("{path}: a module, {count} statements");
                        }
                        // The reason that is about the file as it was meant.
                        Err(as_module) => {
                            let written_as_one = as_script.message.contains("module");
                            let error = if written_as_one { as_module } else { as_script };
                            println!("{path}:{error}");
                        }
                    },
                }
            }
            Err(error) => println!("{path}: {error}"),
        }
    }
}
