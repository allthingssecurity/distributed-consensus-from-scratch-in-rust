//! check: the book's second calculator, apart from quorate.
//!
//!   check byhand chNN [--answers]   a chapter's numbers worked by hand
//!
//! Each chapter's writer adds `src/byhand/chNN.rs` and one line in
//! `src/byhand/mod.rs`. Every line printed is one worked step or one table
//! row, in the order the chapter shows them, labelled with its section.

mod byhand;

use std::process::ExitCode;

const USAGE: &str = "\
usage:
  check byhand chNN [--answers]
  check --version
  check --help

check byhand prints the numbers chapter NN works by hand, one line each,
labelled with the section that shows them. With --answers it adds, after a
line `-- answers --`, the answers to the chapter's Your turn, Guess first
and by-hand quiz questions.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("byhand") => {
            let answers = args.iter().any(|a| a == "--answers");
            let names: Vec<&String> =
                args[1..].iter().filter(|a| !a.starts_with("--")).collect();
            if let Some(bad) = args[1..]
                .iter()
                .find(|a| a.starts_with("--") && *a != "--answers")
            {
                return usage_error(&format!("unknown option {bad}"));
            }
            let [name] = names[..] else {
                return usage_error("give one chapter: check byhand ch01");
            };
            match byhand::chapter(name) {
                Some(run) => {
                    run(answers);
                    ExitCode::SUCCESS
                }
                None => usage_error(&format!(
                    "no by-hand numbers for {name} (chapters: {})",
                    byhand::names().join(", ")
                )),
            }
        }
        Some("--version" | "-V" | "version") => {
            println!("check {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help" | "-h" | "help") | None => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => usage_error(&format!("unknown command {other:?}")),
    }
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("check: error: {msg}\n\n{USAGE}");
    ExitCode::from(2)
}
