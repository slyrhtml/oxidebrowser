//! Says whether Oxide Script can read each file given, and why not if not.
//!
//! `cargo run -p oxide-script --example parse -- script.js`

fn main() {
    for path in std::env::args().skip(1) {
        match std::fs::read(&path) {
            Ok(bytes) => match oxide_script::parse(&String::from_utf8_lossy(&bytes)) {
                Ok(program) => println!("{path}: {} statements", program.body.len()),
                Err(error) => println!("{path}:{error}"),
            },
            Err(error) => println!("{path}: {error}"),
        }
    }
}
