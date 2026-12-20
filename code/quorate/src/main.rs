//! quorate: one program, one subcommand per idea. A chapter adds its
//! command as one more row of COMMANDS; nothing else here changes.

#![forbid(unsafe_code)]

use std::process::ExitCode;

/// A subcommand: it gets the words after its name and returns a message
/// for the reader if it fails.
type Run = fn(&[String]) -> Result<(), String>;

/// (name, one line of help, the function). Chapters add rows here.
const COMMANDS: &[(&str, &str, Run)] = &[
    (
        "sim",
        "run the shops in the seeded simulator: quorate sim --list",
        quorate::scenario::main,
    ),
    (
        "gossip",
        "chapter 3's gossip node over UDP: quorate gossip --slip NODE:SLIP:AT_MS",
        quorate::udp::gossip_main,
    ),
    (
        "raft",
        "chapter 4's election over UDP: quorate raft --start-at MS --until S",
        quorate::raft::net::main,
    ),
    (
        "fsync",
        "chapter 6: time adding records to a file, with and without sync_all",
        quorate::disk::main,
    ),
    (
        "lincheck",
        "chapter 7: is a Maelstrom lin-kv history linearizable?",
        quorate::linearize::main,
    ),
    (
        "hunt",
        "chapter 8: hunt seeds for broken rules: quorate hunt --seeds 1..2000",
        quorate::hunt::main,
    ),
    (
        "epaxos",
        "chapter 9's EPaxos* over UDP: quorate epaxos --start-at MS --until S",
        quorate::leaderless::net::epaxos_main,
    ),
    (
        "accord",
        "chapter 9's Accord-style node over UDP: quorate accord --until S",
        quorate::leaderless::net::accord_main,
    ),
    (
        "quiz",
        "the chapter's questions, offline: quorate quiz ch01",
        quorate::quiz::main,
    ),
];

fn usage() {
    println!(
        "quorate {}: distributed consensus, from scratch",
        quorate::VERSION
    );
    println!();
    println!("usage: quorate COMMAND [ARGS...]");
    println!();
    for (name, help, _) in COMMANDS {
        println!("  {name:<10} {help}");
    }
    println!("  {:<10} print the version", "--version");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("help" | "-h" | "--help") => {
            usage();
            ExitCode::SUCCESS
        }
        Some("--version" | "-V" | "version") => {
            println!("quorate {}", quorate::VERSION);
            ExitCode::SUCCESS
        }
        Some(name) => match COMMANDS.iter().find(|c| c.0 == name) {
            Some((_, _, run)) => match run(&args[1..]) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("quorate {name}: {e}");
                    ExitCode::from(1)
                }
            },
            None => {
                eprintln!("quorate: no command {name:?} (try: quorate help)");
                ExitCode::from(2)
            }
        },
    }
}
