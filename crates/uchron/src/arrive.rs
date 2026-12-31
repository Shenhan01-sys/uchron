//! Where a visitor's body is until it is there as a whole.
//!
//! What a visitor announces takes nothing. What has come of a long body waits in a file, and it takes room in the memory only
//! when the last of it is there. So nobody can keep others waiting by announcing much and sending little.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering::SeqCst},
};

/// So much of a body waits in memory: a form does not need a file.
pub const SMALL: usize = 16 << 10;
/// All that waits on the disk together takes no more than this.
const ON_DISK: u64 = 4 << 30;
/// So much stays free there for the journal, or half of what was free at first when that is less.
const KEPT_FREE: u64 = 1 << 30;

pub struct Arrivals {
    dir: PathBuf,
    most: u64,
    kept_free: u64,
    held: AtomicU64,
    files: AtomicU64,
}

/// What has come of one body.
pub struct Arriving<'a> {
    all: &'a Arrivals,
    start: Vec<u8>,
    file: Option<File>,
    on_disk: u64,
}

/// How much is free on the disk that holds this.
fn free(dir: &Path) -> io::Result<u64> {
    let on = rustix::fs::statvfs(dir)?;
    Ok(on.f_bavail.saturating_mul(on.f_frsize))
}

/// Whatever keeps a body from being put away is no fault of the visitor's.
fn no_room(_: io::Error) -> io::Error {
    io::Error::new(io::ErrorKind::StorageFull, "there is no room for so much right now, come back later")
}

impl Arrivals {
    /// Beside the journal, for that disk is watched, and the journal takes every body in the end.
    pub fn beside(journal: &Path, max_body: usize) -> Self {
        let dir = journal.parent().unwrap_or(Path::new(".")).to_path_buf();
        let kept_free = free(&dir).map_or(0, |free| KEPT_FREE.min(free / 2));
        Self::of(dir, ON_DISK.max(max_body as u64), kept_free)
    }

    fn of(dir: PathBuf, most: u64, kept_free: u64) -> Self {
        Arrivals { dir, most, kept_free, held: AtomicU64::new(0), files: AtomicU64::new(0) }
    }

    pub fn next(&self) -> Arriving<'_> {
        Arriving { all: self, start: Vec::new(), file: None, on_disk: 0 }
    }

    /// A file without a name: it is gone with whoever has it open.
    fn file(&self) -> io::Result<File> {
        let path = self.dir.join(format!("arrives-{}-{}", std::process::id(), self.files.fetch_add(1, SeqCst)));
        let file = OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path)?;
        std::fs::remove_file(&path)?;
        Ok(file)
    }
}

impl Arriving<'_> {
    pub fn whole(mut self) -> io::Result<Vec<u8>> {
        let Some(file) = &mut self.file else { return Ok(std::mem::take(&mut self.start)) };
        let mut body = Vec::with_capacity(self.on_disk as usize);
        file.rewind().and_then(|()| file.read_to_end(&mut body)).map_err(no_room)?;
        Ok(body)
    }

    fn put_away(&mut self, some: &[u8]) -> io::Result<()> {
        let n = some.len() as u64;
        self.on_disk += n;
        let held = self.all.held.fetch_add(n, SeqCst) + n;
        // Asked every time, for others write there as well: once it is full, everybody is turned away.
        if held > self.all.most || free(&self.all.dir)? < self.all.kept_free.saturating_add(n) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        if self.file.is_none() {
            self.file = Some(self.all.file()?);
        }
        self.file.as_mut().map_or(Ok(()), |file| file.write_all(some))
    }
}

impl Write for Arriving<'_> {
    fn write(&mut self, some: &[u8]) -> io::Result<usize> {
        if self.file.is_none() && self.start.len() + some.len() <= SMALL {
            self.start.extend_from_slice(some);
            return Ok(some.len());
        }
        let start = std::mem::take(&mut self.start);
        if !start.is_empty() {
            self.put_away(&start).map_err(no_room)?;
        }
        self.put_away(some).map_err(no_room)?;
        Ok(some.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Arriving<'_> {
    fn drop(&mut self) {
        self.all.held.fetch_sub(self.on_disk, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_comes_back_as_it_was_and_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("uchron-arrive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let all = Arrivals::of(dir.clone(), 1 << 20, 0);
        for long in [0, 1, SMALL, SMALL + 1, 300_000] {
            let body: Vec<u8> = (0..long).map(|i| (i % 251) as u8).collect();
            for piece in [7_000, SMALL, SMALL + 1, long.max(1)] {
                let mut one = all.next();
                body.chunks(piece).for_each(|some| one.write_all(some).unwrap());
                assert_eq!(one.file.is_some(), long > SMALL, "a file for {long} bytes");
                assert!(one.whole().unwrap() == body, "{long} bytes in pieces of {piece}");
            }
        }
        assert_eq!((all.held.load(SeqCst), std::fs::read_dir(&dir).unwrap().count()), (0, 0));
        // What does not fit is refused, and makes room again when it is given up.
        let (mut one, mut other) = (all.next(), all.next());
        one.write_all(&vec![1; 700_000]).unwrap();
        assert_eq!(other.write_all(&vec![2; 700_000]).unwrap_err().kind(), io::ErrorKind::StorageFull);
        drop((one, other));
        all.next().write_all(&vec![3; 1 << 20]).unwrap();
        assert_eq!(all.held.load(SeqCst), 0);
        // The journal keeps its room, and what goes wrong with the disk is not the visitor's fault. A form needs no disk.
        let full = Arrivals::of(dir.clone(), 1 << 20, free(&dir).unwrap() * 2);
        let gone = Arrivals::of(dir.join("nowhere"), 1 << 20, 0);
        for all in [full, gone] {
            all.next().write_all(&[4; SMALL]).unwrap();
            assert_eq!(all.next().write_all(&[4; SMALL + 1]).unwrap_err().kind(), io::ErrorKind::StorageFull);
            assert_eq!(all.held.load(SeqCst), 0);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
