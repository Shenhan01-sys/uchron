//! What a hired agent did here, one line for each piece of work: the paper it was hired by, and a sum of every file that
//! was kept of it. Each line begins with a sum over itself and the one before it, so that a letter that somebody changes in
//! an old report no longer fits, nor anything after it.
//!
//! Whoever may write in this folder can write all of the book anew. Against that helps only the last sum, kept elsewhere.

use crate::{Res, updates::sha256};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const BOOK: &str = "hired-book";
/// The updates of an audit are thrown away after two weeks, and they are the archive's and not the agent's.
const LEFT_OUT: &str = "updates";

fn sum(before: &str, entry: &str) -> String {
    let sum = ring::digest::digest(&ring::digest::SHA256, format!("{before}\n{entry}").as_bytes());
    sum.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Every file in there by its name below `dir`, with a sum of what is in it.
fn files(dir: &Path, folder: &str, found: &mut BTreeMap<String, String>) -> Res<()> {
    for entry in fs::read_dir(dir.join(folder))? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|name| format!("{name:?} is no name to write down"))?;
        let (kind, below) = (entry.file_type()?, format!("{folder}/{name}"));
        if kind.is_dir() && name != LEFT_OUT {
            files(dir, &below, found)?;
        } else if kind.is_file() {
            found.insert(below.clone(), sha256(&dir.join(&below))?);
        }
    }
    Ok(())
}

/// Writes down what is in this folder now. `did` tells what the agent was hired for that time.
pub fn write(dir: &Path, folder: &str, did: Value, now: f64) -> Res<()> {
    let mut book = fs::OpenOptions::new().read(true).append(true).create(true).mode(0o600).open(dir.join(BOOK))?;
    book.lock()?; // two may end at once, and each has to stand behind the other
    let mut text = String::new();
    book.read_to_string(&mut text)?;
    let before = text.lines().last().and_then(|line| line.split_once(' ')).map_or("", |(sum, _)| sum);
    let mut found = BTreeMap::new();
    files(dir, folder, &mut found)?;
    let entry = json!({"at": now, "did": did, "files": found}).to_string();
    book.write_all(format!("{} {entry}\n", sum(before, &entry)).as_bytes())?;
    book.sync_all()?;
    Ok(())
}

/// Reads it all again: how many pieces of work there are, the last sum, and what is not as it was written down. `known` is a
/// sum that somebody kept elsewhere, and has to stand in there still.
pub fn check(dir: &Path, known: Option<&str>) -> Res<Value> {
    let text = match fs::read_to_string(dir.join(BOOK)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        text => text?,
    };
    let (mut before, mut wrong, mut kept) = (String::new(), Vec::new(), false);
    for (n, line) in (1..).zip(text.lines()) {
        let (told, entry) = line.split_once(' ').unwrap_or_default();
        if told != sum(&before, entry) {
            wrong.push(format!("line {n} of {BOOK} is not what was written there"));
        }
        let entry: Value = serde_json::from_str(entry).unwrap_or_default();
        for (file, was) in entry["files"].as_object().into_iter().flatten() {
            match sha256(&dir.join(file)) {
                Ok(is) if *was == is => {}
                Ok(_) => wrong.push(format!("{file} is not what it was")),
                Err(_) => wrong.push(format!("{file} is gone")),
            }
        }
        before = told.to_string();
        kept |= known == Some(told);
    }
    if let Some(known) = known.filter(|_| !kept) {
        wrong.push(format!("the sum {known:?} stands nowhere in {BOOK}"));
    }
    Ok(json!({"works": text.lines().count(), "last": before, "wrong": wrong}))
}

pub fn text(r: &Value) -> String {
    let wrong: Vec<&str> = r["wrong"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let last = r["last"].as_str().unwrap_or("");
    match (r["works"].as_u64().unwrap_or(0), wrong.is_empty()) {
        (_, false) => format!("NOT AS IT WAS:\n  {}", wrong.join("\n  ")),
        (0, _) => "no hired agent has worked here yet".into(),
        (n, _) => format!(
            "what a hired agent did here {n} times is as it was written down. Whoever may write in this folder can write all of \
             it anew, so keep this elsewhere, and hold it against the book with --known:\n  {last}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_that_is_changed_anywhere_is_noticed_and_so_is_a_book_that_was_written_anew() {
        let dir = std::env::temp_dir().join(format!("uchron-book-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let wrong = |known: Option<&str>| check(&dir, known).unwrap()["wrong"].as_array().unwrap().len();
        let work = |n: u32| {
            let folder = format!("audits/{n}");
            fs::create_dir_all(dir.join(&folder).join("asks")).unwrap();
            fs::create_dir_all(dir.join(&folder).join("updates")).unwrap();
            for name in ["audit.json", "01-told.txt", "asks/1.json", "updates/nginx.deb"] {
                fs::write(dir.join(&folder).join(name), format!("{name} of {n}")).unwrap();
            }
            write(&dir, &folder, json!({"work": "audit", "paper": {"image": "x"}}), f64::from(n)).unwrap();
        };
        fs::create_dir_all(&dir).unwrap();
        assert_eq!((check(&dir, None).unwrap()["works"].clone(), wrong(None), wrong(Some("a1"))), (json!(0), 0, 1));
        (1..=3).for_each(work);
        let all = check(&dir, None).unwrap();
        let last = all["last"].as_str().unwrap().to_string();
        assert_eq!((all["works"].clone(), last.len(), wrong(None), wrong(Some(&last))), (json!(3), 64, 0, 0));
        assert!(text(&all).contains(&last));
        fs::remove_dir_all(dir.join("audits/1/updates")).unwrap();
        assert_eq!(wrong(None), 0, "the updates go after two weeks");

        // Each file in turn, and each letter of the book: one line then no longer fits, or a file does not.
        for file in ["audits/1/audit.json", "audits/2/01-told.txt", "audits/3/asks/1.json"] {
            let was = fs::read(dir.join(file)).unwrap();
            fs::write(dir.join(file), [&was[..1], &was[..]].concat()).unwrap();
            assert_eq!(wrong(None), 1, "{file}");
            fs::remove_file(dir.join(file)).unwrap();
            assert_eq!(wrong(None), 1, "{file}");
            fs::write(dir.join(file), was).unwrap();
        }
        let book = fs::read(dir.join(BOOK)).unwrap();
        for i in 0..book.len() - 1 {
            let mut other = book.clone();
            other[i] = if other[i] == b'0' { b'1' } else { b'0' };
            fs::write(dir.join(BOOK), &other).unwrap();
            assert!(wrong(None) > 0, "letter {i} of {}", String::from_utf8_lossy(&book));
        }
        // Without its last line it fits, and so does one that somebody wrote anew. The sum that was kept elsewhere does not.
        let shorter = book.len() - 1 - book[..book.len() - 1].iter().rev().position(|b| *b == b'\n').unwrap();
        fs::write(dir.join(BOOK), &book[..shorter]).unwrap();
        assert_eq!((wrong(None), wrong(Some(&last))), (0, 1));
        fs::remove_file(dir.join(BOOK)).unwrap();
        (1..=3).for_each(|n| write(&dir, &format!("audits/{n}"), json!({}), 9.0).unwrap());
        assert_eq!((wrong(None), wrong(Some(&last))), (0, 1));
        fs::remove_dir_all(&dir).unwrap();
    }
}
