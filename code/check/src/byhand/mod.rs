//! `check byhand chNN [--answers]`: every number a chapter works by hand
//! (a majority, a quorum's overlap, a Lamport or vector clock, a term, a
//! commit index, a lease's margin, a fast-path quorum, 3f + 1), computed
//! here, apart from quorate. Each chapter's writer adds `chNN.rs` with
//! `pub fn run(answers: bool)` and one line in `CHAPTERS` below; the answers
//! print only with `--answers`. Values from a measurement name their
//! `results/raw/` file in the line.

/// A chapter's printer: `answers` adds the answers.
pub type Printer = fn(bool);

mod ch00;
mod ch01;
mod ch02;
mod ch03;
mod ch04;
mod ch05;
mod ch06;
mod ch07;
mod ch08;
mod ch09;
mod ch10;

/// (chapter, its printer), one line per chapter: `("ch01", ch01::run)`.
const CHAPTERS: &[(&str, Printer)] = &[
    ("ch00", ch00::run),
    ("ch01", ch01::run),
    ("ch02", ch02::run),
    ("ch03", ch03::run),
    ("ch04", ch04::run),
    ("ch05", ch05::run),
    ("ch06", ch06::run),
    ("ch07", ch07::run),
    ("ch08", ch08::run),
    ("ch09", ch09::run),
    ("ch10", ch10::run),
];

/// The chapter's by-hand printer, if its writer has added one.
pub fn chapter(name: &str) -> Option<Printer> {
    CHAPTERS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, run)| *run)
}

/// The chapters that have by-hand numbers.
pub fn names() -> Vec<&'static str> {
    CHAPTERS.iter().map(|(n, _)| *n).collect()
}
