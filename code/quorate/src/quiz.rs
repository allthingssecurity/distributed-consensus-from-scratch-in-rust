//! quorate quiz: the chapter's questions in the reader's own terminal, with no
//! AI and no network. A question bank is a text file, code/quiz/chNN.txt
//! (its format is in code/quiz/README.md); progress goes to
//! code/quiz/.progress.
//!
//!   quorate quiz ch01             ask every question of chapter 1
//!   quorate quiz ch01 --missed    ask only the ones not yet answered right
//!   quorate quiz ch01 --list      print the questions, without answers
//!   quorate quiz ch01 --key       print the answer key (Markdown)
//!   quorate quiz                  list the banks and the progress so far
//!
//! It reads answers from standard input, so a pipe works too:
//!   printf '1200\nh\n20\n' | quorate quiz ch01

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

/// The most hints a question may have.
pub const MAX_HINTS: usize = 3;
/// Wrong tries before the tutor shows the answer and moves on.
pub const MAX_TRIES: u32 = 3;

/// What counts as a right answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Accept {
    /// One of the answer's numbers (`answer_numbers`), within `tol` of
    /// `value`.
    Number { value: f64, tol: f64 },
    /// Any one of these phrases (lowercase) somewhere in the answer.
    Words(Vec<String>),
    /// The letter of a multiple-choice option (lowercase); with the
    /// question's options, the option's own words count too (`right`).
    Choice(String),
}

/// One question of a bank.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: String,
    pub ask: String,
    pub hints: Vec<String>,
    pub answer: String,
    pub accept: Accept,
    /// The results file the measured answer comes from, if any.
    pub from: Option<String>,
    /// The skill the question checks, for the checklist at the end.
    pub skill: Option<String>,
    /// The line of the bank where the question starts.
    pub line: usize,
}

/// Read a bank: blocks separated by blank lines, one `key: value` per
/// line, `#` lines are comments, an indented line continues the line
/// before it.
pub fn parse(text: &str) -> Result<Vec<Question>, String> {
    let mut out: Vec<Question> = Vec::new();
    let mut block: Vec<(usize, String, String)> = Vec::new();
    for (i, raw) in text.lines().chain(std::iter::once("")).enumerate() {
        let n = i + 1;
        let line = raw.trim_end();
        if line.trim_start().starts_with('#') {
            continue;
        }
        if line.is_empty() {
            if !block.is_empty() {
                let q = question(&block)?;
                if out.iter().any(|o| o.id == q.id) {
                    return Err(format!(
                        "line {}: id {} used twice",
                        q.line, q.id
                    ));
                }
                out.push(q);
                block.clear();
            }
            continue;
        }
        if line.starts_with([' ', '\t']) {
            match block.last_mut() {
                Some((_, _, value)) => {
                    // an option of a choice question, "(b) ...", keeps
                    // its own line; any other text joins with a space
                    let t = line.trim();
                    let option =
                        t.starts_with('(') && t.chars().nth(2) == Some(')');
                    value.push_str(if option { "\n  " } else { " " });
                    value.push_str(t);
                }
                None => {
                    return Err(format!(
                        "line {n}: indented line with nothing to continue"
                    ));
                }
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!(
                "line {n}: expected `key: value`, got {line:?}"
            ));
        };
        block.push((n, key.trim().to_lowercase(), value.trim().to_string()));
    }
    Ok(out)
}

fn question(block: &[(usize, String, String)]) -> Result<Question, String> {
    let line = block[0].0;
    let (mut id, mut ask, mut answer, mut accept) = (None, None, None, None);
    let (mut from, mut skill, mut hints) = (None, None, Vec::new());
    for (n, key, value) in block {
        let once = |slot: &Option<String>| match slot {
            Some(_) => {
                Err(format!("line {n}: a second `{key}:` in one question"))
            }
            None => Ok(Some(value.clone())),
        };
        match key.as_str() {
            "id" => id = once(&id)?,
            "ask" => ask = once(&ask)?,
            "answer" => answer = once(&answer)?,
            "from" => from = once(&from)?,
            "skill" => skill = once(&skill)?,
            "hint" => hints.push(value.clone()),
            "accept" => {
                if accept.is_some() {
                    return Err(format!("line {n}: a second `accept:`"));
                }
                accept = Some(
                    parse_accept(value)
                        .map_err(|e| format!("line {n}: {e}"))?,
                );
            }
            _ => return Err(format!("line {n}: unknown key `{key}:`")),
        }
    }
    let need = |v: Option<String>, k: &str| {
        v.filter(|s| !s.is_empty())
            .ok_or(format!("line {line}: the question has no `{k}:`"))
    };
    let id = need(id, "id")?;
    if hints.len() > MAX_HINTS {
        return Err(format!(
            "line {line}: {id} has {} hints (at most {MAX_HINTS})",
            hints.len()
        ));
    }
    Ok(Question {
        ask: need(ask, "ask")?,
        answer: need(answer, "answer")?,
        accept: accept.ok_or(format!("line {line}: {id} has no `accept:`"))?,
        id,
        hints,
        from,
        skill,
        line,
    })
}

/// `number 4.53 ±0.05`, `number 4.53 +-0.05`, `number 50 ±2%`, `number 8`
/// (exactly), `words connection id|booking reference`, `choice b`.
pub fn parse_accept(s: &str) -> Result<Accept, String> {
    let (kind, rest) = s
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((s.trim(), ""));
    let rest = rest.trim();
    match kind {
        "number" => {
            let (v, t) = match rest.find(['±', '+']) {
                Some(k) => (
                    &rest[..k],
                    rest[k..].trim_start_matches(['±', '+', '-', '/']).trim(),
                ),
                None => (rest, "0"),
            };
            let value: f64 =
                num(v).ok_or(format!("accept: bad number {v:?}"))?;
            let tol = match t.strip_suffix('%') {
                Some(p) => num(p).map(|p| value.abs() * p / 100.0),
                None => num(t),
            }
            .ok_or(format!("accept: bad tolerance {t:?}"))?;
            Ok(Accept::Number { value, tol })
        }
        "words" => {
            let alts: Vec<String> = rest
                .split('|')
                .map(normal)
                .filter(|a| !a.is_empty())
                .collect();
            if alts.is_empty() {
                return Err("accept: `words` needs at least one phrase".into());
            }
            Ok(Accept::Words(alts))
        }
        "choice" => {
            let c = rest.to_lowercase();
            if c.is_empty() || c.contains(char::is_whitespace) {
                return Err(format!("accept: bad choice {rest:?}"));
            }
            Ok(Accept::Choice(c))
        }
        _ => Err(format!(
            "accept: unknown kind {kind:?} (number, words or choice)"
        )),
    }
}

fn num(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', "")
        .replace('\u{2212}', "-")
        .parse()
        .ok()
}

/// Lowercase, with runs of spaces made one space.
fn normal(s: &str) -> String {
    s.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Is `c` a letter, an underscore or a small raised or lowered digit
/// (log₂, x²)? A number glued after one is part of a name, not an answer.
fn glue(c: char) -> bool {
    c.is_alphabetic()
        || c == '_'
        || ('\u{2070}'..='\u{209f}').contains(&c)
        || "\u{b2}\u{b3}\u{b9}".contains(c)
}

/// The numbers written in `s`, in order, each with whether it stands
/// outside brackets. A number glued to a letter or a subscript before it
/// (log2, Q4, x2, ch14) is skipped. "4,256" is one number (a comma with
/// three digits after it), "1, 2" two; "−0.2" and ".5" are numbers.
fn numbers(s: &str) -> Vec<(f64, bool)> {
    let cs: Vec<char> = s.chars().collect();
    let digit = |k: usize| cs.get(k).is_some_and(|c| c.is_ascii_digit());
    let (mut out, mut depth, mut i) = (Vec::new(), 0i32, 0);
    while i < cs.len() {
        let c = cs[i];
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ => {}
        }
        let starts = c.is_ascii_digit() || (c == '.' && digit(i + 1));
        if !starts {
            i += 1;
            continue;
        }
        let (mut b, mut e, mut whole) = (i, i, true);
        while e < cs.len() {
            let thousands = cs[e] == ','
                && whole
                && (1..=3).all(|k| digit(e + k))
                && !digit(e + 4);
            if cs[e] == '.' && whole && digit(e + 1) {
                whole = false;
            } else if !(cs[e].is_ascii_digit() || thousands) {
                break;
            }
            e += 1;
        }
        let signed = b > 0
            && (cs[b - 1] == '-' || cs[b - 1] == '\u{2212}')
            && !(b > 1 && cs[b - 2].is_alphanumeric());
        if signed {
            b -= 1;
        }
        let glued = b > 0 && glue(cs[b - 1]);
        if !glued {
            let t: String = cs[b..e].iter().collect();
            if let Some(x) = num(&t) {
                out.push((x, depth == 0));
            }
        }
        i = e;
    }
    out
}

/// The numbers an answer may mean, in this order: the first number after
/// its last `=` (or `≈`), the last number outside brackets (else the last
/// number), and the first number. Numbers glued to a name (log2, Q4, x2)
/// are skipped. "log₂ 4,256 = 12.055" gives 12.055, "about 1.6 (8/5)" 1.6,
/// "3 bits: 8 → 4 → 2 → 1" 1 and 3.
pub fn answer_numbers(s: &str) -> Vec<f64> {
    let mut out = Vec::new();
    if let Some(k) = s.rfind(['=', '\u{2248}'])
        && let Some(&(x, _)) = numbers(&s[k..]).first()
    {
        out.push(x);
    }
    let all = numbers(s);
    let last = all.iter().rev().find(|n| n.1).or(all.last());
    out.extend(last.map(|n| n.0));
    out.extend(all.first().map(|n| n.0));
    out
}

/// The options of a choice question, read from its `ask`: each line that
/// starts `(a) `, `(b) `, ... (code/quiz/README.md), as (letter, words).
pub fn options(ask: &str) -> Vec<(String, String)> {
    ask.lines()
        .filter_map(|l| {
            let mut cs = l.trim().chars();
            let (open, c, close) = (cs.next()?, cs.next()?, cs.next()?);
            let rest = cs.as_str();
            let ok = open == '('
                && c.is_ascii_lowercase()
                && close == ')'
                && rest.starts_with(char::is_whitespace);
            ok.then(|| (c.to_string(), rest.trim().to_string()))
        })
        .collect()
}

/// Lowercase words: spaces and punctuation separate them, except a `.` or
/// `,` between two digits (4.529, 3,341,903).
fn words(s: &str) -> Vec<String> {
    let cs: Vec<char> = s.to_lowercase().chars().collect();
    let digit = |k: usize| cs.get(k).is_some_and(|c| c.is_ascii_digit());
    let mut out = vec![String::new()];
    for (k, &c) in cs.iter().enumerate() {
        let in_number =
            (c == '.' || c == ',') && k > 0 && digit(k - 1) && digit(k + 1);
        let sep = c.is_whitespace()
            || (c.is_ascii_punctuation() && !in_number)
            || "\u{2018}\u{2019}\u{201c}\u{201d}\u{2026}".contains(c);
        match out.last_mut() {
            Some(w) if !sep => w.push(c),
            Some(w) if !w.is_empty() => out.push(String::new()),
            _ => {}
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Does `long` hold the words of `short`, side by side, in order?
fn holds(long: &[String], short: &[String]) -> bool {
    !short.is_empty() && long.windows(short.len()).any(|w| w == short)
}

/// Words that pick out no option on their own.
const SMALL: [&str; 22] = [
    "a", "an", "the", "of", "to", "in", "on", "at", "by", "it", "its", "is",
    "as", "and", "or", "than", "with", "about", "them", "they", "be", "for",
];
/// Words that turn an option round when the option does not have them.
const NOT: [&str; 5] = ["not", "no", "never", "neither", "nor"];

/// The option an answer written in words picks, if exactly one: the one
/// whose words the answer holds (the longest, if one option's words sit
/// inside another's), or else the one that holds all the answer's words.
/// A bare letter, words like "the" alone, or a "not" the option lacks pick
/// none.
pub fn picked(opts: &[(String, String)], answer: &str) -> Option<String> {
    let a = words(answer);
    let bare = a.len() == 1 && opts.iter().any(|(l, _)| *l == a[0]);
    if a.is_empty() || bare {
        return None;
    }
    let ow: Vec<Vec<String>> = opts.iter().map(|(_, t)| words(t)).collect();
    let mut whole: Vec<usize> =
        (0..ow.len()).filter(|&i| holds(&a, &ow[i])).collect();
    let inner: Vec<usize> = whole
        .iter()
        .copied()
        .filter(|&i| {
            whole.iter().any(|&j| {
                j != i && ow[j].len() > ow[i].len() && holds(&ow[j], &ow[i])
            })
        })
        .collect();
    whole.retain(|i| !inner.contains(i));
    let one = match whole.len() {
        1 => Some(whole[0]),
        0 if a.iter().any(|w| !SMALL.contains(&w.as_str())) => {
            let inside: Vec<usize> =
                (0..ow.len()).filter(|&i| holds(&ow[i], &a)).collect();
            (inside.len() == 1).then(|| inside[0])
        }
        _ => None,
    }?;
    let turned = a
        .iter()
        .any(|w| NOT.contains(&w.as_str()) && !ow[one].contains(w))
        || (answer.contains("n't") || answer.contains("n\u{2019}t"))
            && !opts[one].1.contains("n't");
    (!turned).then(|| opts[one].0.clone())
}

/// Does this answer count as right, by the rule alone?
pub fn accepts(rule: &Accept, answer: &str) -> bool {
    match rule {
        Accept::Number { value, tol } => answer_numbers(answer)
            .iter()
            .any(|x| (x - value).abs() <= tol + 1e-9 * value.abs().max(1.0)),
        Accept::Words(alts) => {
            let a = normal(answer);
            alts.iter().any(|w| a.contains(w.as_str()))
        }
        Accept::Choice(c) => {
            let a = answer.trim().to_lowercase();
            let first = a
                .split(|ch: char| ch.is_whitespace() || "().:,]".contains(ch))
                .find(|t| !t.is_empty())
                .unwrap_or("");
            first.trim_start_matches('[') == c
        }
    }
}

/// Does this answer count as right for this question? The rule, and for a
/// choice question also the option's own words.
pub fn right(q: &Question, answer: &str) -> bool {
    if accepts(&q.accept, answer) {
        return true;
    }
    match &q.accept {
        Accept::Choice(c) => {
            picked(&options(&q.ask), answer).as_ref() == Some(c)
        }
        _ => false,
    }
}

/// How one question went in a session.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub id: String,
    pub right: bool,
    /// Answers given, the right one included.
    pub tries: u32,
}

/// Ask the questions, reading answers from `input`. A wrong answer brings
/// the next hint and sends the question to the back of the queue; after
/// MAX_TRIES wrong answers the tutor shows the answer. `h` asks for a hint,
/// `s` shows the answer, `q` (or the end of the input) stops.
pub fn session(
    qs: &[Question],
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> io::Result<Vec<Outcome>> {
    struct Turn {
        q: usize,
        tries: u32,
        hints: usize,
    }
    let mut queue: VecDeque<Turn> = (0..qs.len())
        .map(|q| Turn {
            q,
            tries: 0,
            hints: 0,
        })
        .collect();
    let mut done = Vec::new();
    let total = qs.len();
    'questions: while let Some(mut t) = queue.pop_front() {
        let q = &qs[t.q];
        if t.tries == 0 {
            writeln!(out, "\nQuestion {} of {total} [{}]", t.q + 1, q.id)?;
        } else {
            writeln!(out, "\nBack again [{}]", q.id)?;
        }
        writeln!(out, "{}", q.ask)?;
        loop {
            write!(out, "> ")?;
            out.flush()?;
            let mut line = String::new();
            if input.read_line(&mut line)? == 0 {
                writeln!(out, "\n(stopped)")?;
                break 'questions;
            }
            let a = line.trim();
            match a.to_lowercase().as_str() {
                "" => writeln!(
                    out,
                    "Type an answer, h for a hint, s to see the answer, q to stop."
                )?,
                "q" | "quit" => break 'questions,
                "h" | "hint" | "?" => match q.hints.get(t.hints) {
                    Some(h) => {
                        t.hints += 1;
                        writeln!(out, "Hint {}: {h}", t.hints)?;
                    }
                    None => writeln!(
                        out,
                        "No more hints. Type s to see the answer."
                    )?,
                },
                "s" | "skip" | "show" => {
                    reveal(out, q, "The answer")?;
                    done.push(Outcome {
                        id: q.id.clone(),
                        right: false,
                        tries: t.tries,
                    });
                    continue 'questions;
                }
                _ => {
                    t.tries += 1;
                    if right(q, a) {
                        reveal(out, q, "Right")?;
                        done.push(Outcome {
                            id: q.id.clone(),
                            right: true,
                            tries: t.tries,
                        });
                        continue 'questions;
                    }
                    if t.tries >= MAX_TRIES {
                        reveal(out, q, "Not this time. The answer")?;
                        done.push(Outcome {
                            id: q.id.clone(),
                            right: false,
                            tries: t.tries,
                        });
                        continue 'questions;
                    }
                    write!(out, "Not yet.")?;
                    if let Some(h) = q.hints.get(t.hints) {
                        t.hints += 1;
                        write!(out, " Hint {}: {h}", t.hints)?;
                    }
                    writeln!(out, "\nThis one comes back later.")?;
                    queue.push_back(t);
                    continue 'questions;
                }
            }
        }
    }
    Ok(done)
}

fn reveal(out: &mut impl Write, q: &Question, word: &str) -> io::Result<()> {
    writeln!(out, "{word}: {}", q.answer)?;
    if let Some(f) = &q.from {
        writeln!(out, "(measured: {f})")?;
    }
    Ok(())
}

/// The folder that holds the banks: $QUORATE_QUIZ if set, else quiz/ or
/// code/quiz/ under the current folder, else the checkout quorate was built in.
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("QUORATE_QUIZ") {
        return PathBuf::from(d);
    }
    for d in ["quiz", "code/quiz"] {
        if Path::new(d).join("README.md").is_file() {
            return PathBuf::from(d);
        }
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../quiz"))
}

/// Progress: one line per question, `ID right|missed TRIES`, the last
/// result of each question.
pub fn load_progress(path: &Path) -> BTreeMap<String, (bool, u32)> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let (id, r, n) = (w.next()?, w.next()?, w.next()?);
            Some((id.to_string(), (r == "right", n.parse().ok()?)))
        })
        .collect()
}

pub fn save_progress(
    path: &Path,
    p: &BTreeMap<String, (bool, u32)>,
) -> io::Result<()> {
    let mut s = String::from(
        "# quorate quiz progress: ID right|missed TRIES (the last result)\n",
    );
    for (id, (right, tries)) in p {
        let r = if *right { "right" } else { "missed" };
        s.push_str(&format!("{id} {r} {tries}\n"));
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, s)?;
    std::fs::rename(tmp, path)
}

/// `quorate quiz ...`
pub fn main(args: &[String]) -> Result<(), String> {
    let dir = dir();
    let progress_path = dir.join(".progress");
    let mut progress = load_progress(&progress_path);
    let flags: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| a.starts_with("--"))
        .collect();
    let names: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with("--"))
        .collect();
    if let Some(f) = flags
        .iter()
        .find(|f| !["--list", "--key", "--missed"].contains(f))
    {
        return Err(format!("unknown option {f} (--list, --key or --missed)"));
    }
    let Some(name) = names.first() else {
        return list_banks(&dir, &progress);
    };
    let name = name.trim_end_matches(".txt");
    let path = dir.join(format!("{name}.txt"));
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!("{}: {e} (quorate quiz lists the banks)", path.display())
    })?;
    let qs = parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let w = |e: io::Error| e.to_string();
    if flags.contains(&"--list") {
        for q in &qs {
            writeln!(out, "[{}] {}", q.id, q.ask).map_err(w)?;
        }
        return Ok(());
    }
    if flags.contains(&"--key") {
        for q in &qs {
            writeln!(out, "**{}.** {}\n\n{}\n", q.id, q.ask, q.answer)
                .map_err(w)?;
        }
        return Ok(());
    }
    let ask: Vec<Question> = if flags.contains(&"--missed") {
        qs.iter()
            .filter(|q| !progress.get(&q.id).is_some_and(|p| p.0))
            .cloned()
            .collect()
    } else {
        qs.clone()
    };
    if ask.is_empty() {
        writeln!(out, "{name}: every question already answered right.")
            .map_err(w)?;
        return Ok(());
    }
    writeln!(out, "{name}: {} questions. Type an answer; h for a hint, s to see the answer, q to stop.", ask.len())
        .map_err(w)?;
    let done = session(&ask, &mut io::stdin().lock(), &mut out).map_err(w)?;
    for o in &done {
        progress.insert(o.id.clone(), (o.right, o.tries));
    }
    save_progress(&progress_path, &progress)
        .map_err(|e| format!("{}: {e}", progress_path.display()))?;
    let right = done.iter().filter(|o| o.right).count();
    let first = done.iter().filter(|o| o.right && o.tries == 1).count();
    if done.is_empty() {
        return Ok(());
    }
    // every question asked counts, also one left in the queue when the
    // reader stopped
    let left = ask.len().saturating_sub(done.len());
    let unfinished = match left {
        0 => String::new(),
        n => format!("; {n} not finished"),
    };
    writeln!(
        out,
        "\n{right} of {} right ({first} at the first try{unfinished}).",
        ask.len()
    )
    .map_err(w)?;
    let skills: Vec<&Question> =
        ask.iter().filter(|q| q.skill.is_some()).collect();
    if !skills.is_empty() {
        writeln!(out, "\nSkills:").map_err(w)?;
        for q in skills {
            let mark = if progress.get(&q.id).is_some_and(|p| p.0) {
                "x"
            } else {
                " "
            };
            writeln!(
                out,
                "  [{mark}] {}",
                q.skill.as_deref().unwrap_or_default()
            )
            .map_err(w)?;
        }
    }
    Ok(())
}

fn list_banks(
    dir: &Path,
    progress: &BTreeMap<String, (bool, u32)>,
) -> Result<(), String> {
    let mut banks: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "txt"))
        .collect();
    banks.sort();
    println!("usage: quorate quiz chNN [--missed | --list | --key]\n");
    for b in banks {
        let name = b.file_stem().unwrap_or_default().to_string_lossy();
        let qs = std::fs::read_to_string(&b)
            .ok()
            .and_then(|t| parse(&t).ok())
            .unwrap_or_default();
        let right = qs
            .iter()
            .filter(|q| progress.get(&q.id).is_some_and(|p| p.0))
            .count();
        println!(
            "  {name:<14} {} questions, {right} answered right",
            qs.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BANK: &str = "\
# a comment
id: t-1
ask: How many kilobytes is the server's certificate chain,
  to two decimals?
hint: Count every byte.
hint: It is between 4 and 5.
answer: 4.53 kilobytes.
accept: number 4.53 ±0.05
from: results/raw/ch04-certs.txt
skill: I can measure a certificate chain.

id: t-2
ask: Who may use a bearer token?
answer: Whoever holds it.
accept: words whoever holds it|anyone who holds it

id: t-3
ask: Which is cheapest? (a) a b (b) c
answer: (b)
accept: choice b
";

    #[test]
    fn parses_a_bank() {
        let qs = parse(BANK).unwrap();
        assert_eq!(qs.len(), 3);
        assert_eq!(qs[0].id, "t-1");
        assert_eq!(
            qs[0].ask,
            "How many kilobytes is the server's certificate chain, to two decimals?"
        );
        assert_eq!(qs[0].hints.len(), 2);
        assert_eq!(
            qs[0].accept,
            Accept::Number {
                value: 4.53,
                tol: 0.05
            }
        );
        assert_eq!(qs[0].from.as_deref(), Some("results/raw/ch04-certs.txt"));
        assert_eq!(
            qs[0].skill.as_deref(),
            Some("I can measure a certificate chain.")
        );
        assert_eq!(qs[0].line, 2);
        assert_eq!(
            qs[1].accept,
            Accept::Words(vec![
                "whoever holds it".into(),
                "anyone who holds it".into()
            ])
        );
        assert_eq!(qs[2].accept, Accept::Choice("b".into()));
        let q = parse("id: c\nask: Which?\n  (a) one\n  (b) two\nanswer: b\naccept: choice b\n").unwrap();
        assert_eq!(q[0].ask, "Which?\n  (a) one\n  (b) two");
        assert_eq!(qs[2].line, 17);
    }

    #[test]
    fn parse_errors_name_the_line() {
        let e = parse("id: a\nask: x\nanswer: y\n").unwrap_err();
        assert!(e.contains("line 1") && e.contains("accept"), "{e}");
        let e =
            parse("id: a\nask: x\nanswer: y\naccept: maybe so\n").unwrap_err();
        assert!(e.contains("line 4") && e.contains("unknown kind"), "{e}");
        let e = parse("id: a\nask: x\nfrobnicate: y\n").unwrap_err();
        assert!(e.contains("line 3"), "{e}");
        let e = parse("id: a\nask: x\nanswer: y\naccept: choice a\n\nid: a\nask: x\nanswer: y\naccept: choice a\n")
            .unwrap_err();
        assert!(e.contains("twice"), "{e}");
        let four = "id: a\nask: x\nanswer: y\naccept: choice a\nhint: 1\nhint: 2\nhint: 3\nhint: 4\n";
        assert!(parse(four).unwrap_err().contains("hints"));
        assert!(
            parse("id: a\nask: x\nask: z\nanswer: y\naccept: choice a\n")
                .is_err()
        );
        assert!(parse("  stray\n").is_err());
        assert!(parse("no colon here\n").is_err());
    }

    #[test]
    fn accept_rules_parse() {
        assert_eq!(
            parse_accept("number 4.53 +-0.05").unwrap(),
            Accept::Number {
                value: 4.53,
                tol: 0.05
            }
        );
        assert_eq!(
            parse_accept("number 4.53 +/- 0.05").unwrap(),
            Accept::Number {
                value: 4.53,
                tol: 0.05
            }
        );
        assert_eq!(
            parse_accept("number 8").unwrap(),
            Accept::Number {
                value: 8.0,
                tol: 0.0
            }
        );
        assert_eq!(
            parse_accept("number 1,000 ±0").unwrap(),
            Accept::Number {
                value: 1000.0,
                tol: 0.0
            }
        );
        assert_eq!(
            parse_accept("number 50 ±2%").unwrap(),
            Accept::Number {
                value: 50.0,
                tol: 1.0
            }
        );
        assert!(parse_accept("number abc").is_err());
        assert!(parse_accept("words |").is_err());
        assert!(parse_accept("choice").is_err());
        assert_eq!(
            parse_accept("choice B").unwrap(),
            Accept::Choice("b".into())
        );
    }

    #[test]
    fn number_rule() {
        let r = parse_accept("number 4.53 ±0.05").unwrap();
        for good in ["4.53", "4.5", "about 4.58 bits", "  4.48\n", "4.53."] {
            assert!(accepts(&r, good), "{good}");
        }
        for bad in ["4.6", "4", "four and a half", "", "45.3"] {
            assert!(!accepts(&r, bad), "{bad}");
        }
        let exact = parse_accept("number 8").unwrap();
        assert!(accepts(&exact, "8 bits"));
        assert!(!accepts(&exact, "8.01"));
        let big = parse_accept("number 1000").unwrap();
        assert!(accepts(&big, "1,000 tokens"));
        let neg = parse_accept("number -0.2 ±0.01").unwrap();
        assert!(accepts(&neg, "-0.2"));
        assert!(accepts(&neg, "\u{2212}0.2"));
        assert!(!accepts(&neg, "0.2"));
        assert_eq!(answer_numbers("ratio .5 now"), [0.5, 0.5]);
        assert!(answer_numbers("no digits").is_empty());
    }

    #[test]
    fn the_answers_number() {
        let cases = [
            ("log2 3 = 1.585", 1.585),
            ("log₂ 4,256 = 12.055", 12.055),
            ("log₂ 4,256 = 12.055 bits, between 12 and 13", 12.055),
            ("about 1.6 (8/5)", 1.6),
            ("2^4 = 16", 16.0),
            ("log2 4256 is 12.055", 12.055),
            ("Q4 costs 4.5 bits a weight", 4.5),
            ("4,256", 4256.0),
            ("3,679.650 bits", 3679.65),
            ("z = \u{2212}0.62", -0.62),
            ("1,041 / 220 = 4.732", 4.732),
            ("x2 then 3", 3.0),
            ("ch14 says 0.139", 0.139),
        ];
        for (a, x) in cases {
            let got = answer_numbers(a)[0];
            assert!((got - x).abs() < 1e-9, "{a}: {got}");
        }
        assert_eq!(answer_numbers("1, 2"), [2.0, 1.0]);
        assert_eq!(answer_numbers("3 bits: 8 → 4 → 2 → 1"), [1.0, 3.0]);
        assert!(answer_numbers("log2").is_empty());
        assert_eq!(answer_numbers("x = about 7"), [7.0, 7.0, 7.0]);
        let r = parse_accept("number 1.585 ±0.005").unwrap();
        assert!(accepts(&r, "log₂ 3 = 1.585 bits"));
        assert!(accepts(&r, "1.585 bits: log₂ 3, between 1 and 2"));
        assert!(!accepts(&r, "log₂ 3 = 1.6"));
        assert!(!accepts(&r, "log2 3"));
        let r = parse_accept("number 12.055 ±0.005").unwrap();
        assert!(accepts(&r, "log2 4256 = 12.055"));
        assert!(accepts(&r, "log₂ 4,256 = 12.055"));
        assert!(!accepts(&r, "log2 4256 = 12"));
        let r = parse_accept("number 3").unwrap();
        assert!(accepts(&r, "3 bits: 8 → 4 → 2 → 1, and 2^3 = 8"));
    }

    #[test]
    fn the_readme_examples() {
        // code/quiz/README.md promises these readings
        let r = parse_accept("number 3600 ±1").unwrap();
        for good in [
            "exp \u{2212} iat = 3600",
            "3600 seconds: 10:00 \u{2212} 09:00",
            "3,600",
        ] {
            assert!(accepts(&r, good), "{good}");
        }
        assert_eq!(answer_numbers("about 60 (minutes)")[1], 60.0);
        assert_eq!(answer_numbers("SHA256 gives 32 bytes"), [32.0, 32.0]);
        assert_eq!(answer_numbers("600,000 rounds")[0], 600_000.0);
    }

    #[test]
    fn words_rule() {
        let r = parse_accept("words bearer|whoever holds it").unwrap();
        assert!(accepts(&r, "Bearer"));
        assert!(accepts(&r, "it is  WHOEVER   holds it"));
        assert!(!accepts(&r, "holds"));
        let cafe = parse_accept("words Dales Café").unwrap();
        assert!(accepts(&cafe, "the dales café, by the green"));
        assert!(!accepts(&cafe, "the dales cafe"));
    }

    #[test]
    fn choice_rule() {
        let r = parse_accept("choice b").unwrap();
        for good in [
            "b",
            "B",
            "(b)",
            "b)",
            "b.",
            " b because it is shorter",
            "[b]",
        ] {
            assert!(accepts(&r, good), "{good}");
        }
        for bad in ["a", "bb", "because b", ""] {
            assert!(!accepts(&r, bad), "{bad}");
        }
    }

    const ASK: &str = "Will they rise?\n  (a) rise a lot\n  (b) stay where they were\n  (c) fall";

    #[test]
    fn options_are_read_from_the_ask() {
        let o = options(ASK);
        assert_eq!(o.len(), 3);
        assert_eq!(o[1], ("b".to_string(), "stay where they were".to_string()));
        assert!(options("Which is cheapest? (a) a b (b) c").is_empty());
    }

    #[test]
    fn an_options_own_words() {
        let o = options(ASK);
        for (a, want) in [
            ("stay where they were", Some("b")),
            ("They stay where they were.", Some("b")),
            ("stay", Some("b")),
            ("rise a lot", Some("a")),
            ("fall", Some("c")),
            ("not stay where they were", None),
            ("they don't stay", None),
            ("the", None),
            ("a", None),
            ("", None),
            ("go up", None),
        ] {
            assert_eq!(picked(&o, a).as_deref(), want, "{a}");
        }
        let near = options(
            "?\n  (a) above 4.529\n  (b) near 4.529\n  (c) below 4.529",
        );
        assert_eq!(picked(&near, "below").as_deref(), Some("c"));
        assert_eq!(picked(&near, "below 4.529").as_deref(), Some("c"));
        assert_eq!(picked(&near, "4.529"), None);
        let ten = options(
            "?\n  (a) under 1 in 100\n  (b) about 1 in 10\n  (c) about half",
        );
        assert_eq!(picked(&ten, "1 in 10").as_deref(), Some("b"));
        assert_eq!(picked(&ten, "about"), None);
        let nest = options("?\n  (a) about 3\n  (b) about 3 times more");
        assert_eq!(picked(&nest, "about 3 times more").as_deref(), Some("b"));
        assert_eq!(picked(&nest, "about 3").as_deref(), Some("a"));
    }

    #[test]
    fn a_choice_by_its_words() {
        let bank =
            format!("id: c\nask: {ASK}\nanswer: (b)\naccept: choice b\n");
        let q = &parse(&bank).unwrap()[0];
        for good in ["b", "(b)", "stay where they were", "stay where"] {
            assert!(right(q, good), "{good}");
        }
        for bad in ["a", "c", "rise a lot", "fall", "not stay"] {
            assert!(!right(q, bad), "{bad}");
        }
        let n =
            &parse("id: n\nask: x\nanswer: 2\naccept: number 2\n").unwrap()[0];
        assert!(right(n, "2") && !right(n, "two"));
    }

    fn run(input: &str) -> (Vec<Outcome>, String) {
        let qs = parse(BANK).unwrap();
        let mut out = Vec::new();
        let done = session(&qs, &mut input.as_bytes(), &mut out).unwrap();
        (done, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_wrong_answer_comes_back_later() {
        // t-1 wrong, t-2 right, t-3 right, then t-1 again: right
        let (done, out) = run("5.2\nwhoever holds it\nb\n4.53\n");
        let ids: Vec<(&str, bool, u32)> = done
            .iter()
            .map(|o| (o.id.as_str(), o.right, o.tries))
            .collect();
        assert_eq!(ids, [("t-2", true, 1), ("t-3", true, 1), ("t-1", true, 2)]);
        assert!(out.contains("Not yet. Hint 1: Count every byte."), "{out}");
        assert!(out.contains("Back again [t-1]"), "{out}");
        assert!(
            out.contains("(measured: results/raw/ch04-certs.txt)"),
            "{out}"
        );
    }

    #[test]
    fn hints_one_at_a_time_then_none() {
        let (_, out) = run("h\nh\nh\n4.53\nq\n");
        assert!(out.contains("Hint 1: Count every byte."));
        assert!(out.contains("Hint 2: It is between 4 and 5."));
        assert!(out.contains("No more hints."));
    }

    #[test]
    fn three_wrong_shows_the_answer() {
        let (done, out) = run("1\nanyone who holds it\nb\n2\n3\n");
        assert_eq!(
            done.last().unwrap(),
            &Outcome {
                id: "t-1".into(),
                right: false,
                tries: 3
            }
        );
        assert!(
            out.contains("Not this time. The answer: 4.53 kilobytes."),
            "{out}"
        );
    }

    #[test]
    fn skip_and_end_of_input() {
        let (done, out) = run("s\n");
        assert_eq!(
            done,
            [Outcome {
                id: "t-1".into(),
                right: false,
                tries: 0
            }]
        );
        assert!(out.contains("The answer: 4.53"));
        assert!(out.ends_with("(stopped)\n"), "{out}");
    }

    #[test]
    fn progress_round_trip() {
        let dir = std::env::temp_dir()
            .join(format!("quorate-quiz-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(".progress");
        let mut m = BTreeMap::new();
        m.insert("ch01-1".to_string(), (true, 1));
        m.insert("ch01-2".to_string(), (false, 3));
        save_progress(&p, &m).unwrap();
        assert_eq!(load_progress(&p), m);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
