//! Which machine answers, kept next to the journal. After a swap that is no longer the machine `uchron watch` was
//! given the name of, and a gate that starts again must not send visitors back to the one the patch replaced: what
//! they wrote since would be gone, and the hole would be open again.

use crate::{Res, gate::Upstream};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, PartialEq)]
pub struct Known {
    pub name: String,
    pub id: String,
    /// Visitors' tokens from an earlier machine, and this machine's in their place, without which they are logged out.
    pub tokens: HashMap<Vec<u8>, Vec<u8>>,
}

/// What the replaced machine owes visitors, when an undo broke off and is to be asked again: writes that it did not take,
/// and writes that it took and answered otherwise than they were told.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Owed {
    pub missed: Vec<u64>,
    pub otherwise: Vec<u64>,
}

/// What an earlier gate left behind.
#[derive(Debug, PartialEq)]
pub struct Last {
    pub answers: Known,
    /// The machine the last swap replaced, when it still waited for undo or keep.
    pub replaced: Option<Known>,
    /// The first request the replaced machine did not see. Not known when an undo broke off halfway.
    pub from: Option<u64>,
    pub owed: Owed,
    /// The number that whoever asked for the last swap gave it.
    pub event: Option<String>,
}

/// The machine a swap replaced: the first request it did not see, what it owes, and the number of that swap.
pub type Replaced<'a> = (&'a Arc<Upstream>, Option<u64>, &'a Owed, Option<&'a str>);

pub struct Serving {
    file: PathBuf,
}

impl Serving {
    pub fn at(dir: &Path) -> Self {
        Serving { file: dir.join("serving.json") }
    }

    pub fn path(&self) -> &Path {
        &self.file
    }

    /// Writes down that `up` answers from now on. Called while the gate is held, before the gate turns to it, so that
    /// a gate that breaks off in between still finds the machine that has everything.
    pub fn write(&self, up: &Upstream, replaced: Option<Replaced>) -> io::Result<()> {
        let known = |up: &Upstream| {
            let tokens = up.tokens.lock().unwrap_or_else(|e| e.into_inner());
            let pairs = tokens.iter().map(|(a, b)| json!([STANDARD.encode(a), STANDARD.encode(b)]));
            json!({"name": up.name, "id": up.id, "tokens": pairs.collect::<Vec<Value>>()})
        };
        let from = replaced.and_then(|(_, from, ..)| from);
        let mut line = json!({"answers": known(up), "replaced": replaced.map(|(up, ..)| known(up)), "from": from});
        if let Some((_, _, owed, event)) = replaced {
            line["event"] = json!(event);
            line["missed"] = json!(owed.missed);
            line["otherwise"] = json!(owed.otherwise);
        }
        let half = self.file.with_extension("half");
        let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&half)?;
        f.write_all(line.to_string().as_bytes())?;
        f.sync_all()?;
        fs::rename(&half, &self.file)
    }

    /// Nothing when no swap ever happened here.
    pub fn last(&self) -> Res<Option<Last>> {
        let bytes = match fs::read(&self.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            read => read?,
        };
        read(&bytes).map(Some).ok_or_else(|| format!("{} is damaged", self.file.display()).into())
    }
}

fn read(bytes: &[u8]) -> Option<Last> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let token = |v: &Value| STANDARD.decode(v.as_str()?).ok();
    let known = |v: &Value| {
        let tokens = v["tokens"].as_array()?.iter().map(|p| Some((token(&p[0])?, token(&p[1])?)));
        Some(Known {
            name: v["name"].as_str()?.into(),
            id: v["id"].as_str()?.into(),
            tokens: tokens.collect::<Option<_>>()?,
        })
    };
    let numbers = |v: &Value| match v.as_array() {
        Some(all) => all.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>(),
        None => Some(Vec::new()),
    };
    Some(Last {
        answers: known(&v["answers"])?,
        replaced: if v["replaced"].is_null() { None } else { Some(known(&v["replaced"])?) },
        from: v["from"].as_u64(),
        owed: Owed { missed: numbers(&v["missed"])?, otherwise: numbers(&v["otherwise"])? },
        event: v["event"].as_str().map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::Clock;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_gate_started_again_finds_the_machine_that_answered_last() {
        let dir = std::env::temp_dir().join(format!("uchron-serving-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let up = |name: &str| {
            let addr = "127.0.0.1:80".parse().unwrap();
            Arc::new(Upstream::new(name.into(), format!("mch_{name}"), addr, Clock::new(addr, 1)))
        };
        let (old, new) = (up("shop"), up("shop-candidate-1"));
        new.tokens.lock().unwrap().insert(b"hers\xff".to_vec(), b"its".to_vec());
        let serving = Serving::at(&dir);
        assert_eq!(serving.last().unwrap(), None);
        let owed = Owed { missed: vec![12, 40], otherwise: vec![13] };
        serving.write(&new, Some((&old, Some(41), &owed, Some("n1")))).unwrap();
        let last = serving.last().unwrap().unwrap();
        assert_eq!(
            (last.answers.name.as_str(), last.answers.id.as_str()),
            ("shop-candidate-1", "mch_shop-candidate-1")
        );
        assert_eq!((last.from, last.owed), (Some(41), owed), "an undo that broke off is not forgotten");
        assert_eq!(last.event.as_deref(), Some("n1"), "whose swap it was is known after a restart");
        assert_eq!(last.replaced, Some(Known { name: "shop".into(), id: "mch_shop".into(), tokens: HashMap::new() }));
        assert_eq!(last.answers.tokens.get(&b"hers\xff"[..]), Some(&b"its".to_vec()));
        assert_eq!(fs::metadata(serving.path()).unwrap().permissions().mode() & 0o777, 0o600, "it holds logins");
        serving.write(&new, None).unwrap();
        let last = serving.last().unwrap().unwrap();
        assert_eq!((last.replaced, last.owed, last.event), (None, Owed::default(), None));
        fs::write(serving.path(), b"{\"answers\":").unwrap();
        assert!(serving.last().is_err(), "half a file is never taken for none");
        fs::remove_dir_all(&dir).unwrap();
    }
}
