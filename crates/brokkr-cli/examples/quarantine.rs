//! Entry point for the verifier and the ordinary test shards (#1642).
#[path = "../src/quarantine.rs"]
mod quarantine;

fn main() {
    let args = std::env::args().skip(1);
    match quarantine::run(std::path::Path::new("."), args, |command| command.output()) {
        Ok(notes) => notes.iter().for_each(|note| println!("{note}")),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
