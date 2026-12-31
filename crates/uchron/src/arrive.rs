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
/// All that waits on the disk together takes no more than this, and no more than a quarter of what was free there.
const ON_DISK: u64 = 4 << 30;

pub struct Arrivals {
    dir: PathBuf,
    most: u64,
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

impl Arrivals {
    /// Beside the journal, for that disk is watched, and the journal takes every body in the end. One body has room there
    /// however little is free.
    pub fn beside(journal: &Path, max_body: usize) -> Self {
        let dir = journal.parent().unwrap_or(Path::new(".")).to_path_buf();
        let free = rustix::fs::statvfs(&dir).map_or(ON_DISK, |on| on.f_bavail.saturating_mul(on.f_frsize) / 4);
        Self::of(dir, free.min(ON_DISK).max(max_body as u64))
    }

    fn of(dir: PathBuf, most: u64) -> Self {
        Arrivals { dir, most, held: AtomicU64::new(0), files: AtomicU64::new(0) }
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
        file.rewind()?;
        let mut body = Vec::with_capacity(self.on_disk as usize);
        file.read_to_end(&mut body)?;
        Ok(body)
    }

    fn put_away(&mut self, some: &[u8]) -> io::Result<()> {
        let n = some.len() as u64;
        self.on_disk += n;
        if self.all.held.fetch_add(n, SeqCst) + n > self.all.most {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "too much is on its way here, come back later"));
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
            self.put_away(&start)?;
        }
        self.put_away(some)?;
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
        let all = Arrivals::of(dir.clone(), 1 << 20);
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}
