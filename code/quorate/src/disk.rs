//! Chapter 6: a node's disk, for the drivers that run on a real computer.
//!
//! Each node keeps one file, `DIR/NAME.wal`, of plain text a reader can
//! open: the words its `Effect::Persist` effects asked for, one record a
//! line. `append` adds words at the end and then calls `sync_all`, which
//! returns only once the operating system says the bytes are on the disk
//! itself. On macOS, Rust's `sync_all` asks with `fcntl(F_FULLFSYNC)`, the
//! request that also empties the drive's own cache; on Linux it calls
//! `fsync` (Rust 1.100.1, library/std/src/sys/fs/unix.rs). `replace` writes
//! a whole new file beside the old one, syncs it, and renames it over the
//! old, so a crash leaves either the old file or the new one, never half
//! of each.
//!
//!   quorate fsync [--records N] [--dir DIR]
//!
//! times N appends of one 60-byte record, first with no sync and then with
//! `sync_all` after each, in DIR (default: the current folder), and prints
//! the median and the slowest time for one record of each kind.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// One node's file, open for adding at the end.
pub struct Wal {
    path: PathBuf,
    file: File,
}

impl Wal {
    /// Open (or make) `DIR/NAME.wal`; the text it already holds comes
    /// back with it, for `Node::restart`.
    pub fn open(dir: &Path, name: &str) -> Result<(Wal, String), String> {
        fs::create_dir_all(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("{name}.wal"));
        let held = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{name}.wal: {e}")),
        };
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("{name}.wal: {e}"))?;
        Ok((Wal { path, file }, held))
    }

    /// Add `text` at the end, then wait for the disk.
    pub fn append(&mut self, text: &str) -> Result<(), String> {
        self.file
            .write_all(text.as_bytes())
            .and_then(|_| self.file.sync_all())
            .map_err(|e| format!("{}: {e}", self.name()))
    }

    /// Make `text` the whole file: a new file, synced, renamed over the
    /// old one, and the folder synced so the rename itself is kept.
    pub fn replace(&mut self, text: &str) -> Result<(), String> {
        let new = self.path.with_extension("wal.new");
        let err = |e: std::io::Error| format!("{}: {e}", self.name());
        let mut f = File::create(&new).map_err(err)?;
        f.write_all(text.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(err)?;
        fs::rename(&new, &self.path).map_err(err)?;
        if let Some(dir) = self.path.parent() {
            File::open(dir).and_then(|d| d.sync_all()).map_err(err)?;
        }
        self.file = OpenOptions::new()
            .append(true)
            .open(&self.path)
            .map_err(err)?;
        Ok(())
    }

    fn name(&self) -> String {
        let name = self.path.file_name().map(|n| n.to_string_lossy());
        name.unwrap_or_default().to_string()
    }
}

/// A record about the size of one ledger line.
const RECORD: &str =
    "line 7 {\"term\":2,\"client\":\"c1\",\"at\":\"ruth\",\"req\":{}}\n";

/// (median, slowest) of the times, in microseconds.
fn spread(mut t: Vec<u128>) -> (u128, u128) {
    t.sort_unstable();
    (t[(t.len() - 1) / 2], t[t.len() - 1])
}

/// Append `n` records to a fresh file, syncing after each if `sync`;
/// each record's time in microseconds.
fn timed(dir: &Path, n: usize, sync: bool) -> Result<Vec<u128>, String> {
    let path = dir.join("fsync-test.wal");
    let _ = fs::remove_file(&path);
    let err = |e: std::io::Error| format!("fsync-test.wal: {e}");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(err)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let start = Instant::now();
        f.write_all(RECORD.as_bytes()).map_err(err)?;
        if sync {
            f.sync_all().map_err(err)?;
        }
        out.push(start.elapsed().as_micros());
    }
    fs::remove_file(&path).map_err(err)?;
    Ok(out)
}

/// `quorate fsync ...`
pub fn main(args: &[String]) -> Result<(), String> {
    let mut n = 200;
    let mut dir = PathBuf::from(".");
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--records" => {
                n = value
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(format!("--records {value}: a number above 0"))?
            }
            "--dir" => dir = PathBuf::from(value),
            _ => return Err(format!("no option {flag}")),
        }
    }
    fs::create_dir_all(&dir).map_err(|e| format!("--dir: {e}"))?;
    let bytes = RECORD.len();
    println!("{n} records of {bytes} bytes each, added to the end of one file");
    let (med, max) = spread(timed(&dir, n, false)?);
    println!("no sync:           median {med} µs a record, slowest {max} µs");
    let (med, max) = spread(timed(&dir, n, true)?);
    println!("sync_all each one: median {med} µs a record, slowest {max} µs");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        // the book's build folder, which git ignores
        let top = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target");
        let dir = PathBuf::from(top).join("test-disk");
        let path = dir.join(name);
        let _ = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn appends_survive_a_reopen_and_replace_starts_over() {
        let dir = scratch("wal");
        let (mut w, held) = Wal::open(&dir, "alan").unwrap();
        assert_eq!(held, "");
        w.append("term 1\n").unwrap();
        w.append("vote ruth\n").unwrap();
        drop(w);
        let (mut w, held) = Wal::open(&dir, "alan").unwrap();
        assert_eq!(held, "term 1\nvote ruth\n");
        w.replace("term 2\n").unwrap();
        w.append("vote none\n").unwrap();
        let (_, held) = Wal::open(&dir, "alan").unwrap();
        assert_eq!(held, "term 2\nvote none\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_measurement_runs() {
        let dir = scratch("fsync");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(timed(&dir, 3, true).unwrap().len(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }
}
