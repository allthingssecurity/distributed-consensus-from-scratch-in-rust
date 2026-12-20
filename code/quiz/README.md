# The tutor's question banks

`quorate quiz chNN` asks a chapter's questions in your own terminal: no AI, no
network, no account. Run it from `code/`:

```
cargo run -q --release -- quiz ch01            # every question of chapter 1
cargo run -q --release -- quiz ch01 --missed   # only those not yet right
cargo run -q --release -- quiz ch01 --list     # the questions, no answers
cargo run -q --release -- quiz ch01 --key      # the answer key, in Markdown
cargo run -q --release -- quiz                 # the banks and your progress
```

At the prompt, type an answer, or:

- `h` for the next hint (at most 3, one at a time);
- `s` to see the answer (the question counts as missed);
- `q` to stop (what you answered so far is saved).

A wrong answer brings the next hint and sends the question to the back of
the queue: it comes back later in the session. After 3 wrong answers the
tutor shows the answer and moves on.

Answers are read from standard input, so a pipe works too:

```
printf '3\noverlap\na\n4\n' | cargo run -q --release -- quiz ch00-sample
```

## The bank format

One file per chapter, `code/quiz/chNN.txt` (UTF-8). Questions are blocks
separated by one or more blank lines. Each line is `key: value`. A line that
starts with `#` is a comment. A line that starts with a space or a tab
continues the line before it (joined with one space).

| Key | How many | What it holds |
|---|---|---|
| `id` | 1 | A unique name, `chNN-k` (`ch01-3`): progress is saved under it |
| `ask` | 1 | The question as the reader sees it; each option of a choice question goes on its own indented line, starting `(a)`, `(b)`, ... |
| `hint` | 0 to 3 | Hints, shown in this order, one at a time |
| `answer` | 1 | The answer as the tutor shows it: the fact, and one line of why |
| `accept` | 1 | The rule that decides whether a typed answer is right (below) |
| `from` | 0 or 1 | The results file the measured answer comes from: `results/raw/ch05-sim.txt` |
| `skill` | 0 or 1 | One line for the checklist printed at the end ("I can ...") |

The `accept` rules:

- `accept: number 3 ±0`: a number of the answer within 0 of 3
  (`+-` and `+/-` work too). `number 8` alone means exactly 8;
  `number 50 ±2%` allows 2% of 50. The answer may carry words and its
  working: the tutor tries the first number after the last `=` (so
  `5 / 2 + 1 = 3` gives 3), the last number outside brackets (so
  `about 3 (shops)` gives 3), and the first number (so
  `3 shops: 5 / 2 + 1` gives 3); one of them must be right.
  A number glued to a name before it is not read (the 256 of `SHA256`,
  the 2 of `log2`), and a comma with three digits after it is a thousands
  comma (`1,048,576`).
- `accept: words overlap|in common|share a shop`: right if any one of the
  phrases, separated by `|`, appears in the answer. Case and runs of spaces
  do not matter. Accented letters work (`café`). Do not accept a word the
  question itself uses: a reader who copies it back has not answered.
- `accept: choice b`: the answer's first word is `b` (`b`, `(b)`, `b)`,
  `B.` and `b because ...` all count), or the answer is the option's own
  words. The options are the `ask` lines that start `(a) `, `(b) `, ...,
  each on its own indented line. Right if the answer holds the words of
  option (b) and of no other (`stay where they were`), or if its words
  are a part of option (b) and of no other (`stay`). Case and punctuation
  do not matter. A bare letter of another option, small words alone
  (`the`, `about`), and a `not` or `no` the option does not have count
  as wrong.

A measured answer (a number from your own run) names its results file with
`from:` and allows for a reader's machine with its tolerance: counts the
seeded simulator makes (the messages a seed drops, the term a leader wins,
the log index that commits) are the same on every machine, so they get a
tight one; a time never appears in a bank.

## Progress

`code/quiz/.progress` (not in git) keeps the last result of every question,
one line each: `ch01-3 right 2` (right at the second try) or
`ch01-4 missed 3`. Delete the file to start again.

## Checking a bank

`cargo test -q` checks the parser and the rules. `quorate quiz chNN --list`
fails with the line number if a bank does not parse.
`code/tools/check-chapter.py` checks that each chapter has a bank of 6 to 10
questions.
