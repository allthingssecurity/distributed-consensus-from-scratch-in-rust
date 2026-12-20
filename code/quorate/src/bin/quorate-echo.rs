//! quorate-echo: the scaffold's smallest Maelstrom node, so "Before you
//! start" can check the lab before any chapter's code exists.
//!
//! Maelstrom starts this program once per node and talks to it on standard
//! input and output, one JSON message per line. The node answers `init`
//! with `init_ok` and every `echo` with `echo_ok`, carrying the same `echo`
//! value back. Anything else it ignores. Its JSON reading is the least
//! that works for these two messages (it finds a key's value as raw text):
//! chapter 3 builds the real Maelstrom adapter, with a proper JSON reader.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};

/// The index just past the JSON value that starts at `i` (after spaces),
/// or None if the text is not a whole value there.
fn value_end(s: &[u8], mut i: usize) -> Option<usize> {
    while s.get(i)?.is_ascii_whitespace() {
        i += 1;
    }
    match s[i] {
        b'"' => {
            i += 1;
            loop {
                match *s.get(i)? {
                    b'\\' => i += 2,
                    b'"' => return Some(i + 1),
                    _ => i += 1,
                }
            }
        }
        b'{' | b'[' => {
            // count brackets, skipping over strings
            let mut depth = 0usize;
            loop {
                match *s.get(i)? {
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    b'"' => {
                        i = value_end(s, i)? - 1;
                    }
                    _ => {}
                }
                i += 1;
            }
        }
        _ => {
            // a number, true, false or null: up to the next , } ] or space
            let start = i;
            while i < s.len() && !b",}] \t\r\n".contains(&s[i]) {
                i += 1;
            }
            (i > start).then_some(i)
        }
    }
}

/// The raw text of `key`'s value in the JSON object `obj`, if it has one.
fn get<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
    let s = obj.as_bytes();
    let mut i = obj.find('{')? + 1;
    loop {
        while s.get(i)?.is_ascii_whitespace() || s[i] == b',' {
            i += 1;
        }
        if s[i] == b'}' {
            return None;
        }
        let key_end = value_end(s, i)?;
        let name = obj.get(i + 1..key_end - 1)?;
        i = key_end;
        while s.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        if s[i] != b':' {
            return None;
        }
        let start = i + 1;
        let end = value_end(s, start)?;
        if name == key {
            return Some(obj[start..end].trim());
        }
        i = end;
    }
}

/// The reply to one message from Maelstrom, if it needs one.
fn reply(line: &str, next_id: &mut u64) -> Option<String> {
    let src = get(line, "src")?;
    let dest = get(line, "dest")?;
    let body = get(line, "body")?;
    let msg_id = get(body, "msg_id")?;
    let answer = match get(body, "type")? {
        "\"init\"" => String::from("\"type\":\"init_ok\""),
        "\"echo\"" => {
            format!("\"type\":\"echo_ok\",\"echo\":{}", get(body, "echo")?)
        }
        _ => return None,
    };
    *next_id += 1;
    Some(format!(
        "{{\"src\":{dest},\"dest\":{src},\"body\":{{{answer},\
         \"msg_id\":{next_id},\"in_reply_to\":{msg_id}}}}}"
    ))
}

fn main() {
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    let mut next_id = 0;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        match reply(&line, &mut next_id) {
            Some(r) => {
                if writeln!(out, "{r}").and_then(|()| out.flush()).is_err() {
                    break;
                }
            }
            // a log line goes to standard error: Maelstrom keeps it in
            // the run's node-logs/ folder
            None => eprintln!("quorate-echo: no reply to {line}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_init_and_echo() {
        let mut id = 0;
        let init = r#"{"id":0,"src":"c0","dest":"n0","body":{"type":"init","node_id":"n0","node_ids":["n0"],"msg_id":1}}"#;
        assert_eq!(
            reply(init, &mut id).unwrap(),
            r#"{"src":"n0","dest":"c0","body":{"type":"init_ok","msg_id":1,"in_reply_to":1}}"#
        );
        let echo = r#"{"src": "c1", "dest": "n0", "body": {"echo": "Please echo {\"x\"}", "type": "echo", "msg_id": 7}}"#;
        assert_eq!(
            reply(echo, &mut id).unwrap(),
            r#"{"src":"n0","dest":"c1","body":{"type":"echo_ok","echo":"Please echo {\"x\"}","msg_id":2,"in_reply_to":7}}"#
        );
    }

    #[test]
    fn ignores_what_it_cannot_read() {
        let mut id = 0;
        for bad in [
            "",
            "{",
            "not json",
            r#"{"src":"c1","dest":"n0"}"#,
            r#"{"src":"c1","dest":"n0","body":{"type":"read","msg_id":3}}"#,
            r#"{"src":"c1","dest":"n0","body":{"type":"echo","msg_id":3"#,
            r#"{"src":"c1","dest":"n0","body":{"type":"echo","msg_id":3,"echo":"x}}"#,
        ] {
            assert_eq!(reply(bad, &mut id), None, "{bad}");
        }
        assert_eq!(id, 0);
    }
}
