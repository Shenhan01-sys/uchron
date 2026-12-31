//! Everything uchron asks of virtax, through its Rust SDK: find a machine, take a point of it, give birth to a twin
//! from a point on a network it cannot leave, run a command inside, and clear the twin away.
//!
//! An application may live in several machines, one that visitors reach and others that it asks: a database. They are
//! taken, born, swapped and cleared away together, and have one id together: `mch_…+mch_…`, the one that visitors reach
//! first. A point of all of them has one like it. Nobody but this file looks into such an id.

use crate::Res;
use futures_util::future::join_all;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    future::IntoFuture,
    io,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use virtax::{
    Arrival, Block, Client, DiskState, Egress, Ended, Exec, Kind, Machine, Net, Phase, Point, PointState, RemoveDisks,
    Size, Typed, UsesService, Written,
};

/// How long virtax may take over a point that nobody waits for; over a twin; and over clearing a machine away.
pub const UNHURRIED: Duration = Duration::from_secs(900);
const TWIN: Duration = Duration::from_secs(120);
const CLEAR: Duration = Duration::from_secs(60);

/// How often a twin is given another address when it cannot have the one that was chosen for it.
const TRIES: usize = 5;

/// The one net a twin has.
const TWIN_NET: &str = "eth0";

/// What stands between the ids of machines that belong together.
const AND: &str = "+";

/// What the clock helper is called in the cluster's configuration, when its operator offers it.
pub const CLOCK_SERVICE: &str = "uchron-clock";

/// How much of the beginning and of the end of what a command says is kept, when it says a lot.
const SAID: usize = 256 << 10;
/// How much of a file goes to a machine at a time.
const CHUNK: usize = 256 << 10;

/// The id and the name of each.
#[cfg(test)]
pub type Pretended = std::sync::Arc<Mutex<Vec<(String, String)>>>;

pub struct Virt {
    /// What the networks made for twins are called, each with its twin's name behind it.
    nets: String,
    client: Client,
    passing: Passing,
    /// What the machines are called that belong together, the one that visitors reach first; or nothing when there is only
    /// that one.
    together: Vec<String>,
    /// The addresses that were given to twins, and are given to nobody again.
    given: Mutex<HashSet<Ipv4Addr>>,
    /// The machines there are, id and name, in tests that have no virtax.
    #[cfg(test)]
    pub pretended: Option<Pretended>,
}

/// The names of the twins that are only there for a flow, kept in a file next to the journal. A name is written down
/// before its twin is born and goes when the twin is cleared away, or when it takes the machine's place. So whatever
/// ends the gate in between, the next one knows what nobody needs, and never takes another machine for it.
#[derive(Default)]
struct Passing {
    file: Option<PathBuf>,
    names: Mutex<BTreeSet<String>>,
}

impl Passing {
    fn at(dir: &Path) -> io::Result<Self> {
        let file = dir.join("twins");
        let names = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            read => read?,
        };
        Ok(Passing { file: Some(file), names: Mutex::new(names.lines().map(str::to_string).collect()) })
    }

    fn change(&self, change: impl FnOnce(&mut BTreeSet<String>) -> bool) -> io::Result<()> {
        let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        if !change(&mut names) {
            return Ok(());
        }
        let Some(file) = &self.file else { return Ok(()) };
        let half = file.with_extension("half");
        std::fs::write(&half, names.iter().map(|n| format!("{n}\n")).collect::<String>())?;
        std::fs::File::open(&half)?.sync_all()?;
        std::fs::rename(&half, file)
    }
}

/// A net of a machine, and what may leave it there.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// Which of the machines that belong together.
    machine: usize,
    net: String,
    egress: Egress,
}

/// Every net of machines that belong together. The first of each machine is the one it is reached by.
pub type WaysOut = Vec<Way>;

/// The same nets, with nothing allowed out.
pub fn shut(ways: &WaysOut) -> WaysOut {
    ways.iter().map(|way| Way { egress: Egress::Nothing, ..way.clone() }).collect()
}

fn firsts(ways: &WaysOut) -> impl Iterator<Item = &Way> {
    ways.iter().enumerate().filter(|(i, way)| ways[..*i].iter().all(|w| w.machine != way.machine)).map(|(_, way)| way)
}

/// What twins get that take the place of the machines with these ways: each the first way of its own.
pub fn for_twins(ways: &WaysOut) -> WaysOut {
    firsts(ways).map(|way| Way { net: TWIN_NET.to_string(), ..way.clone() }).collect()
}

/// The ways of these machines, each under its place among them, also when one before it is gone.
fn ways_of<'a>(machines: impl Iterator<Item = Option<&'a Machine>>) -> WaysOut {
    let mut all = Vec::new();
    for (machine, m) in machines.enumerate() {
        let mut nets: Vec<&Net> = m.into_iter().flat_map(|m| m.shape.nets()).collect();
        nets.sort_by_key(|n| n.address.is_none());
        all.extend(nets.into_iter().map(|n| Way { machine, net: n.name.clone(), egress: n.egress.clone() }));
    }
    all
}

/// These nets again, open where those of the machines are that took their place. Whatever else they have stays shut.
pub fn open_as(shut: WaysOut, theirs: &WaysOut) -> WaysOut {
    let first: Vec<Way> = firsts(&shut).cloned().collect();
    let opened = |way: Way| match firsts(theirs).find(|w| w.machine == way.machine && first.contains(&way)) {
        Some(theirs) => Way { egress: theirs.egress.clone(), ..way },
        None => way,
    };
    shut.into_iter().map(opened).collect()
}

/// The machines, or the points, that this id is of.
pub fn each(id: &str) -> impl Iterator<Item = &str> {
    id.split(AND)
}

/// The id of these machines together, the one that visitors reach first.
pub fn id(machines: &[Machine]) -> String {
    machines.iter().map(|m| m.id.to_string()).collect::<Vec<_>>().join(AND)
}

/// Whether all of a point is there.
pub fn there(points: &HashSet<String>, id: &str) -> bool {
    each(id).all(|point| points.contains(point))
}

fn ipv4(net: &Net) -> Option<Ipv4Addr> {
    net.address.as_deref()?.split('/').next()?.parse().ok()
}

/// The next address after the old ones that nobody has and that was not given before, unless all the old ones are taken.
fn next_besides(old: &[Ipv4Addr], taken: &HashSet<Ipv4Addr>, given: &mut HashSet<Ipv4Addr>) -> Option<Ipv4Addr> {
    let first = old.iter().min().filter(|_| old.iter().any(|ip| !taken.contains(ip)))?;
    let free = |ip: &Ipv4Addr| !old.contains(ip) && !taken.contains(ip) && !given.contains(ip);
    let next = (u32::from(*first)..u32::MAX).map(Ipv4Addr::from).find(free)?;
    given.insert(next);
    Some(next)
}

/// A twin as virtax made it.
pub struct Born {
    pub id: String,
    pub ip: IpAddr,
    /// Where the machines are that were born with it.
    pub others: Vec<IpAddr>,
    /// Where all of them were at the point, and nobody is now. Connections to there are open in their memory still.
    pub gone: Vec<Ipv4Addr>,
    /// Whether every net of it may send nothing to the outside, as the API reads it back.
    pub shut_in: bool,
}

pub fn address(m: &Machine) -> Res<IpAddr> {
    let address = m.shape.nets().find_map(|n| n.address.clone()).ok_or(format!("{} has no address", m.name))?;
    Ok(address.split('/').next().unwrap_or(&address).parse()?)
}

/// virtax itself waits for as long as a thing takes. A worker whose disk is nearly full, for one, holds back every
/// write of its machines, and a new machine then never comes up, without a word to whoever waits for it.
async fn within<T, E: Into<Box<dyn std::error::Error + Send + Sync>>>(
    limit: Duration,
    what: &str,
    done: impl IntoFuture<Output = Result<T, E>>,
) -> Res<T> {
    match tokio::time::timeout(limit, done).await {
        Ok(done) => done.map_err(Into::into),
        Err(_) => Err(format!(
            "{what} was not done within {} seconds. What virtax waits for is in the worker's log (journalctl -u \
             'virtax*'); often its disk is nearly full",
            limit.as_secs()
        )
        .into()),
    }
}

/// A disk that is being filled and has no machine yet. When nobody waits for it any more it would come all the same, and
/// stay for good, for whatever is cleared away is found by the names of machines.
struct LooseDisk {
    client: Client,
    name: Option<String>,
}

impl Drop for LooseDisk {
    fn drop(&mut self) {
        let Some(name) = self.name.take() else { return };
        let client = self.client.clone();
        tokio::spawn(async move {
            for _ in 0..UNHURRIED.as_secs() / 5 {
                let all = client.disks().list().await.unwrap_or_default();
                for disk in all.into_iter().filter(|disk| disk.name == name) {
                    if client.disk(disk.id).remove().await.is_ok() {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

/// A machine that was started from nothing on copies of another one's disks, and where it is.
pub struct Cold {
    pub id: String,
    pub ip: IpAddr,
}

/// What a cold machine is made of, for as long as somebody waits for it: itself, the copies of the disks and its network,
/// each by its name. Whoever goes away meanwhile leaves none of them behind.
pub struct Passes {
    client: Client,
    name: String,
    net: String,
    over: bool,
}

impl Passes {
    /// Clears away what there is of it, and gives how many things that were. What is gone already is no failure.
    async fn clear(&self) -> Res<usize> {
        let gone = |done: Res<()>| match done {
            Err(e) if matches!(e.downcast_ref(), Some(virtax::Error::Missing(_))) => Ok(()),
            done => done,
        };
        let (what, mut were) = (format!("clearing {} away", self.name), 0);
        for m in within(CLEAR, "the list of machines", self.client.machines().list()).await? {
            if m.name == self.name {
                let handle = self.client.machine(m.id);
                let _ = tokio::time::timeout(CLEAR, handle.stop().force().wait()).await;
                gone(within(CLEAR, &what, handle.remove().disks(RemoveDisks::All)).await.map(drop))?;
                were += 1;
            }
        }
        for disk in within(CLEAR, "the list of disks", self.client.disks().list()).await? {
            if disk.name == self.name && !disk.frozen {
                gone(within(CLEAR, &what, self.client.disk(disk.id).remove()).await.map(drop))?;
                were += 1;
            }
        }
        for n in within(CLEAR, "the list of networks", self.client.networks().list()).await? {
            if n.name == self.net {
                gone(within(CLEAR, &what, self.client.network(n.id).remove()).await.map(drop))?;
                were += 1;
            }
        }
        Ok(were)
    }
}

impl Drop for Passes {
    fn drop(&mut self) {
        if self.over {
            return;
        }
        let left = Passes { client: self.client.clone(), name: self.name.clone(), net: self.net.clone(), over: true };
        tokio::spawn(async move {
            // What was only being made may come a moment later, so it is looked for until nothing came for a while.
            let mut calm = 0;
            for _ in 0..UNHURRIED.as_secs() / 5 {
                calm = if matches!(left.clear().await, Ok(0)) { calm + 1 } else { 0 };
                if calm == 3 {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

impl Virt {
    pub async fn connect(nets: &str) -> Res<Self> {
        let (nets, client) = (format!("{nets}-"), Client::from_env().await?);
        Ok(Virt {
            nets,
            client,
            passing: Passing::default(),
            together: Vec::new(),
            given: Mutex::default(),
            #[cfg(test)]
            pretended: None,
        })
    }

    /// One that nobody answers, for tests of what needs none.
    #[cfg(test)]
    pub async fn nowhere() -> Self {
        let key: virtax::ApiKey = "none".parse().unwrap();
        let client = Client::connect(&"127.0.0.1".parse().unwrap(), key).await.unwrap();
        Virt {
            nets: "none-".into(),
            client,
            passing: Passing::default(),
            together: Vec::new(),
            given: Mutex::default(),
            pretended: None,
        }
    }

    /// Writes down in this folder, from now on, which twins are only passing, and reads what an earlier gate wrote there.
    pub fn remember_in(&mut self, dir: &Path) -> Res<()> {
        self.passing = Passing::at(dir).map_err(|e| format!("{}: {e}", dir.join("twins").display()))?;
        Ok(())
    }

    /// From now on the first of these machines never goes anywhere without the others.
    pub fn belong_together(&mut self, names: Vec<String>) {
        self.together = names;
    }

    /// What the machines of a twin are called, or their points, when the first is called this: `shop-control-3` and
    /// `db-control-3`.
    pub fn called(&self, name: &str) -> Vec<String> {
        let Some((first, others)) = self.together.split_first() else { return vec![name.to_string()] };
        let rest = name.strip_prefix(first.as_str()).unwrap_or(name);
        [name.to_string()].into_iter().chain(others.iter().map(|other| format!("{other}{rest}"))).collect()
    }

    /// What the first of the machines is called when one of them is called this, and which of them that one is.
    fn belongs_to(&self, name: &str) -> (usize, String) {
        let is = |(at, one): (usize, &String)| {
            let rest = name.strip_prefix(one.as_str())?;
            // `db` is not where `db-backup` belongs to, but `db-control-3` is a twin of it.
            (rest.is_empty() || rest.starts_with('-')).then(|| (at, one.len(), format!("{}{rest}", self.together[0])))
        };
        let nearest = self.together.iter().enumerate().filter_map(is).max_by_key(|(_, len, _)| *len);
        nearest.map_or_else(|| (0, name.to_string()), |(at, _, first)| (at, first))
    }

    /// The machine called this, of these that belong together; without a name, the one that visitors reach.
    pub fn one_of<'a>(&self, machines: &'a str, name: Option<&str>) -> Res<&'a str> {
        let at = match name {
            None => 0,
            Some(name) => self.together.iter().position(|known| known == name).ok_or_else(|| {
                let known = match self.together.is_empty() {
                    true => "any but the one that visitors reach".to_string(),
                    false => self.together.join(" and "),
                };
                format!("this gate does not take {name} along, only {known}: uchron watch --with {name} would")
            })?,
        };
        each(machines).nth(at).ok_or_else(|| format!("{machines} is one machine").into())
    }

    /// Whether the cluster offers uchron's clock helper as a guest service, and may put it into this machine.
    pub async fn offers_clock(&self, machine: &Machine) -> bool {
        let offered = within(CLEAR, "the list of guest services", self.client.guest_services().list()).await;
        machine.inside.is_some() && offered.is_ok_and(|all| all.iter().any(|s| s.name == CLOCK_SERVICE))
    }

    /// Has virtax run the clock helper in this machine, with this configuration, beside the services that it has. Tells
    /// whether anything had to be changed for that.
    pub async fn give_clock(&self, machine: &Machine, config: &Value) -> Res<bool> {
        let has = machine.inside.iter().flat_map(|inside| &inside.services);
        let (ours, mut all): (Vec<UsesService>, Vec<UsesService>) =
            has.cloned().partition(|s| s.service == CLOCK_SERVICE);
        let same =
            |s: &UsesService| s.config.as_deref().and_then(|c| serde_json::from_str(c).ok()).as_ref() == Some(config);
        if ours.iter().any(same) {
            return Ok(false);
        }
        all.push(UsesService::new(CLOCK_SERVICE).config(config.to_string()));
        within(CLEAR, "giving the machine its clock helper", self.client.machine(machine.id.clone()).set_services(all))
            .await?;
        Ok(true)
    }

    /// The names of the twins that were born and neither cleared away nor kept.
    pub fn leftovers(&self) -> BTreeSet<String> {
        self.passing.names.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// This twin takes the machine's place, and is passing no more. Called before it does.
    pub fn keep(&self, name: &str) -> Res<()> {
        let ours = self.called(name);
        let kept = self.passing.change(|names| {
            let before = names.len();
            names.retain(|name| !ours.contains(name));
            names.len() < before
        });
        kept.map_err(|e| format!("{name} could not be kept: {e}").into())
    }

    /// Clears away the networks of twins that were never born, or are gone, and disks that were copied for them.
    pub async fn clear_networks(&self, twins: impl Iterator<Item = &String>) {
        let mut names: BTreeSet<String> = twins.cloned().collect();
        // A copy of a disk that no machine took yet goes by the name of that machine. One of a point is frozen.
        let Ok(disks) = within(CLEAR, "the list of disks", self.client.disks().list()).await else { return };
        for disk in disks.into_iter().filter(|disk| !disk.frozen) {
            if names.contains(&disk.name) && self.client.disk(disk.id).remove().await.is_err() {
                names.remove(&disk.name); // next time
            }
        }
        let Ok(there) = within(CLEAR, "the list of networks", self.client.networks().list()).await else { return };
        for n in there {
            if let Some(name) = n.name.strip_prefix(&self.nets).filter(|name| names.contains(*name)).map(str::to_string)
                && self.client.network(n.id).remove().await.is_err()
            {
                names.remove(&name); // next time
            }
        }
        let _ = self.passing.change(|all| {
            all.retain(|name| !names.contains(name));
            true
        });
    }

    /// The running machine of this name.
    pub async fn running(&self, name: &str) -> Res<Machine> {
        let named: Vec<Machine> = self.client.machines().list().await?.into_iter().filter(|m| m.name == name).collect();
        let mut running: Vec<Machine> = named.iter().filter(|m| m.phase.to_string() == "running").cloned().collect();
        match (running.len(), named.len()) {
            (1, _) => Ok(running.remove(0)),
            (_, 0) => Err(format!("no machine is named {name}").into()),
            (0, _) => Err(format!("{name} does not run").into()),
            (n, _) => Err(format!("{n} running machines are named {name}").into()),
        }
    }

    /// The ids and names of all machines whose name is one of these. Machines that belong together are one, by the name of
    /// the first, also when that one is gone already.
    pub async fn named(&self, wanted: impl Fn(&str) -> bool) -> Res<Vec<(String, String)>> {
        #[cfg(test)]
        if let Some(all) = &self.pretended {
            return Ok(self.as_one(all.lock().unwrap().clone().into_iter().map(|(id, name)| (name, id)), wanted));
        }
        let all = within(CLEAR, "the list of machines", self.client.machines().list()).await?;
        Ok(self.as_one(all.into_iter().map(|m| (m.name, m.id.to_string())), wanted))
    }

    fn as_one(
        &self,
        all: impl Iterator<Item = (String, String)>,
        wanted: impl Fn(&str) -> bool,
    ) -> Vec<(String, String)> {
        let mut found: BTreeMap<String, BTreeMap<usize, String>> = BTreeMap::new();
        for (name, id) in all {
            let (at, first) = self.belongs_to(&name);
            if wanted(&first) {
                found.entry(first).or_default().insert(at, id);
            }
        }
        found.into_iter().map(|(name, ids)| (ids.into_values().collect::<Vec<_>>().join(AND), name)).collect()
    }

    /// The machines with this id, when all of them run.
    pub async fn runs(&self, id: &str) -> Res<Vec<Machine>> {
        let all = self.there(id).await?;
        match all.iter().find(|m| m.phase.to_string() != "running") {
            Some(m) => Err(format!("{} is {}", m.name, m.phase).into()),
            None => Ok(all),
        }
    }

    /// What is left of the machines with this id, and whether all of them are there and run. After the server itself was
    /// started again that takes them a while. Only what virtax says is gone counts as gone. When it does not tell how one
    /// of them is, that is an error, for whoever takes it for gone forgets somebody's way back.
    pub async fn waited_for(&self, id: &str, limit: Duration) -> Res<(Vec<Machine>, bool)> {
        let runs = |all: &Vec<Option<Machine>>| all.iter().flatten().all(|m| m.phase.to_string() == "running");
        let all = until_known(limit, || self.left_of(id), runs).await?;
        let whole = all.iter().all(Option::is_some) && runs(&all);
        Ok((all.into_iter().flatten().collect(), whole))
    }

    /// Each of the machines with this id, or nothing in the place of one that is gone.
    async fn left_of(&self, id: &str) -> Res<Vec<Option<Machine>>> {
        // All at once: one that answers slowly takes no time from the others.
        let one = async |id: &str| -> Res<Option<Machine>> {
            match self.client.machine(id.parse::<virtax::MachineId>()?).get().await {
                Err(virtax::Error::Missing(_)) => Ok(None),
                told => Ok(Some(told?)),
            }
        };
        join_all(each(id).map(one)).await.into_iter().collect()
    }

    /// The machines with this id, whether they run or not. Fails when one of them is gone.
    pub async fn there(&self, id: &str) -> Res<Vec<Machine>> {
        let all = self.left_of(id).await?.into_iter().zip(each(id));
        all.map(|(m, id)| m.ok_or_else(|| format!("{id} is gone").into())).collect()
    }

    /// Takes a point of all machines with this id at once, and waits until all of it is ready: only then is the instant it
    /// holds certain. Nobody may ask them anything meanwhile, or one of them may hold what another has not heard of. So it
    /// may take no longer than `limit`. Of one that did, or that could not be kept, something may be left to
    /// [`Virt::discard`].
    pub async fn capture(&self, limit: Duration, machines: &str, name: &str) -> Res<String> {
        let names = self.called(name);
        let all = each(machines).zip(&names).map(|(machine, name)| self.capture_one(limit, machine, name));
        let taken: Res<Vec<String>> = join_all(all).await.into_iter().collect();
        Ok(taken?.join(AND))
    }

    async fn capture_one(&self, limit: Duration, machine: &str, name: &str) -> Res<String> {
        let machine = self.client.machine(machine.parse::<virtax::MachineId>()?);
        let point = within(limit, "the point", machine.capture().name(name).wait()).await?;
        match point.state {
            PointState::Failed { why } => Err(format!("the point could not be kept: {why}").into()),
            _ => Ok(point.id.to_string()),
        }
    }

    /// Lets go of what there is of a point that was not taken. virtax may still be at it, and then this takes a while:
    /// nobody should have to wait for it. Its name stays written down when that fails, for the next gate to try.
    pub async fn discard(&self, name: &str) {
        if self.clear_points(&self.called(name).into_iter().collect(), &HashSet::new()).await {
            let _ = self.keep(name);
        }
    }

    /// Takes a point only to let go of it again. With the first point of a machine all the memory it uses is written out, a
    /// gigabyte in seconds, and with every later one only what it wrote since.
    pub async fn warm_up(&self, limit: Duration, machines: &str, name: &str) -> Res<()> {
        self.passes(name)?;
        match self.capture(limit, machines, name).await {
            Ok(point) => self.forget_halfway(&point, name).await,
            Err(e) => {
                self.discard(name).await;
                Err(e)
            }
        }
    }

    /// A point of a twin, for others to be born from. Like the twin it is only passing, and its name is written down.
    pub async fn halfway(&self, twin: &str, name: &str) -> Res<String> {
        self.passes(name)?;
        let point = self.capture(CLEAR, twin, name).await;
        if point.is_err() {
            self.discard(name).await;
        }
        point
    }

    /// Lets go of such a point when no twin is left that was born from it.
    pub async fn forget_halfway(&self, point: &str, name: &str) -> Res<()> {
        self.forget(point).await?;
        self.keep(name)
    }

    /// Writes down that what is called this is only there for a flow, or not known to anybody yet.
    pub fn passes(&self, name: &str) -> io::Result<()> {
        let ours = self.called(name);
        self.passing.change(|names| {
            names.extend(ours);
            true
        })
    }

    /// Lets go of points that nobody needs any more, but for those that are known. Gives whether all of them are gone.
    pub async fn clear_points(&self, names: &BTreeSet<String>, known: &HashSet<String>) -> bool {
        let Ok(there) = within(CLEAR, "the list of points", self.client.points().list()).await else { return false };
        let mut gone = true;
        for p in there.iter().filter(|p| names.contains(&p.name) && !known.contains(p.id.as_ref())) {
            gone &= self.forget(p.id.as_ref()).await.is_ok();
        }
        gone
    }

    /// Every point virtax has that a machine can be born from.
    pub async fn points(&self) -> Res<HashSet<String>> {
        let all = within(CLEAR, "the list of points", self.client.points().list()).await?;
        Ok(all.into_iter().filter(|p| p.state == PointState::Ready).map(|p| p.id.to_string()).collect())
    }

    /// Lets go of a point. One that is gone already is no failure.
    pub async fn forget(&self, point: &str) -> Res<()> {
        for one in each(point) {
            let id: virtax::PointId = one.parse()?;
            if let Err(e) = within(CLEAR, "letting go of a point", self.client.point(id).remove()).await
                && self.points().await?.contains(one)
            {
                return Err(e);
            }
        }
        Ok(())
    }

    /// The pool's size, how much of it is used, and what virtax keeps for what is new.
    pub async fn room(&self) -> Res<(u128, u128, u128)> {
        let pool = within(CLEAR, "the pool's state", self.client.pool()).await?;
        let sum = |of: fn(&virtax::PoolVolumeSeen) -> virtax::Bytes| pool.volumes.iter().map(|v| of(v).whole()).sum();
        Ok((sum(|v| v.size), sum(|v| v.used), pool.reserve.whole()))
    }

    /// A machine that carries on from the point, on its own copy of the point's boot disk, and unable to send anything
    /// out. It has a network to itself: a twin that patches are tried on, or an agent looks around in, must not reach
    /// another, and least of all one that answers visitors since a swap. Where several machines belong together, all of
    /// them are born, and that network is theirs. A twin that fails halfway is cleared away, disk, network and all.
    pub async fn twin(&self, point: &str, name: &str) -> Res<Born> {
        let (names, points) = (self.called(name), each(point).collect::<Vec<_>>());
        if points.len() != names.len() {
            return Err(format!("{point} is not of {}: another watch took it", names.join(" and ")).into());
        }
        if let Some((_, name)) = self.named(|n| names.iter().any(|name| name == n)).await?.first() {
            return Err(format!("there is a machine named {name} already").into());
        }
        self.passes(name).map_err(|e| format!("{name} is not born: {e}"))?;
        let network = within(CLEAR, "a network", self.client.networks().create().name(format!("{}{name}", self.nets)));
        let network = network.await?.id;
        let mut of = Vec::new();
        for point in points {
            of.push(
                within(CLEAR, "a look at the point", self.client.point(point.parse::<virtax::PointId>()?).get())
                    .await?,
            );
        }
        let old: Vec<Ipv4Addr> = of.iter().flat_map(|p| p.shape.nets()).filter_map(ipv4).collect();
        let mut tries = 0;
        let born = loop {
            let addresses = self.besides(&old, names.len()).await?;
            let chosen = addresses.iter().any(Option::is_some);
            let each = of.iter().zip(&names).zip(addresses);
            let born = join_all(each.map(|((of, name), address)| self.born(of, name, &network, address))).await;
            tries += 1;
            // Somebody else may have been faster with an address, or keeps it for another network.
            if !chosen || tries == TRIES || born.iter().all(Result::is_ok) {
                break born;
            }
            for twin in born.into_iter().flatten() {
                self.remove_one(&twin.id).await;
            }
        };
        let (alive, dead): (Vec<_>, Vec<_>) = born.into_iter().partition(Result::is_ok);
        let alive: Vec<Born> = alive.into_iter().flatten().collect();
        let id = alive.iter().map(|b| b.id.as_str()).collect::<Vec<_>>().join(AND);
        let why = match dead.into_iter().find_map(Result::err) {
            Some(why) => why,
            None => {
                let shut_in = alive.iter().all(|b| b.shut_in);
                let mut all = alive.into_iter().map(|b| b.ip);
                let ip = all.next().ok_or("a twin was not born")?;
                let others: Vec<IpAddr> = all.collect();
                let gone = match others.is_empty() {
                    true => Vec::new(), // it had nobody to lose
                    false => old.into_iter().filter(|old| ip != *old && others.iter().all(|ip| ip != old)).collect(),
                };
                return Ok(Born { id, ip, others, gone, shut_in });
            }
        };
        if !id.is_empty() {
            self.remove(&id).await;
        }
        let _ = self.client.network(network).remove().await;
        Err(why)
    }

    /// Addresses for as many new twins that none of these machines had. Virtax gives a new machine the first address that
    /// is free, and once a machine is gone its address is: a twin of the shop would get the one that its own memory knows
    /// as the database's. Nothing where that cannot happen, because all the old ones are somebody's still.
    async fn besides(&self, old: &[Ipv4Addr], many: usize) -> Res<Vec<Option<Ipv4Addr>>> {
        if self.together.is_empty() {
            return Ok(vec![None; many]);
        }
        let all = within(CLEAR, "the list of machines", self.client.machines().list()).await?;
        let taken = all.iter().flat_map(|m| m.shape.nets()).filter_map(ipv4).collect();
        let mut given = self.given.lock().unwrap_or_else(|e| e.into_inner());
        Ok((0..many).map(|_| next_besides(old, &taken, &mut given)).collect())
    }

    async fn born(&self, of: &Point, name: &str, network: &virtax::NetworkId, chosen: Option<Ipv4Addr>) -> Res<Born> {
        let point = of.id.clone();
        let disk = within(TWIN, "a copy of the point's disk", self.client.point(point.clone()).boot_disk()).await?;
        let mut net = Net::new(TWIN_NET, network.clone()).egress(Egress::Nothing);
        if !self.together.is_empty() {
            let names = of.shape.nets().flat_map(|n| n.names.clone()).collect::<BTreeSet<String>>();
            net = names.into_iter().fold(net, Net::found_as);
        }
        if let Some(address) = chosen {
            net = net.address(address.to_string());
        }
        let made = self.client.machines().create_from_point(point, disk.id.clone()).name(name).net(net).wait();
        let made = within(TWIN, &format!("the birth of {name}"), made).await;
        let born = match made {
            Ok(Arrival::Arrived(m)) => match (address(&m), self.shut_in(m.id.as_ref()).await) {
                (Ok(ip), Ok(shut_in)) => {
                    return Ok(Born { id: m.id.to_string(), ip, others: Vec::new(), gone: Vec::new(), shut_in });
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            },
            Ok(other) => Err(format!("{name} did not come up: {:?}", other.machine().phase).into()),
            Err(e) => Err(e),
        };
        let mut named = 0;
        if let Ok(all) = self.client.machines().list().await {
            for m in all.into_iter().filter(|m| m.name == name) {
                named += 1;
                self.remove(m.id.as_ref()).await;
            }
        }
        if named == 0 {
            let _ = self.client.disk(disk.id).remove().await; // no machine took the copy
        }
        born
    }

    /// A new machine out of an image, without any network device: nobody can be reached from it. It counts as passing
    /// until it is cleared away.
    pub async fn without_a_net(&self, image: &str, name: &str) -> Res<String> {
        self.passes(name).map_err(|e| format!("{name} is not born: {e}"))?;
        // An image that nobody used here before has to be fetched.
        let disk =
            within(UNHURRIED, "a disk out of the image", self.client.disks().from_image(image).name(name).wait());
        let mut loose = LooseDisk { client: self.client.clone(), name: Some(name.to_string()) };
        let disk = disk.await.map_err(|e| format!("{image}: {e}"))?;
        let size = virtax::Size::new(1, virtax::Bytes::gib(1));
        let made = self.client.machines().create_oci(disk.id.clone(), size).name(name);
        let made = made.command(["sleep"]).args(["infinity"]).wait();
        loose.name = None; // from here on it goes with the machine, or below
        let made = match within(TWIN, &format!("the birth of {name}"), made).await {
            Ok(Arrival::Arrived(m)) if m.shape.nets().next().is_none() => match self.answers(m.id.as_ref()).await {
                Ok(()) => return Ok(m.id.to_string()),
                Err(e) => Err(e),
            },
            Ok(Arrival::Arrived(_)) => Err(format!("{name} has a network device, so no agent goes in").into()),
            Ok(other) => Err(format!("{name} did not come up: {:?}", other.machine().phase).into()),
            Err(e) => Err(e),
        };
        let there = self.named(|n| n == name).await.unwrap_or_default();
        for (id, _) in &there {
            self.remove(id).await;
        }
        if there.is_empty() {
            let _ = self.client.disk(disk.id).remove().await;
        }
        made
    }

    /// Whether other machines belong to the one that visitors reach.
    pub fn has_others(&self) -> bool {
        !self.together.is_empty()
    }

    /// Holds whatever comes to be under this name, a machine that starts cold with its disks and network, until
    /// [`Virt::clear_cold`] has cleared it away.
    pub fn passing_by(&self, name: &str) -> io::Result<Passes> {
        self.passes(name)?;
        let net = format!("{}{name}", self.nets);
        Ok(Passes { client: self.client.clone(), name: name.to_string(), net, over: false })
    }

    /// Clears such a machine away, also when it was never born. Gives why something of it is still there, when it is. Of one
    /// whose birth was given up, `born` is false: it may come a moment later all the same, and is looked for again then.
    pub async fn clear_cold(&self, mut cold: Passes, born: bool) -> Option<String> {
        #[cfg(test)]
        if let Some(all) = &self.pretended {
            all.lock().unwrap().retain(|(_, name)| *name != cold.name);
            cold.over = true;
            return None;
        }
        match cold.clear().await {
            Ok(_) if born => {
                cold.over = true;
                let _ = self.keep(&cold.name);
                None
            }
            Ok(_) => None,
            Err(e) => Some(format!("{} is not cleared away yet: {e}", cold.name)), // it is tried again behind us
        }
    }

    /// Starts a machine from nothing on copies of this one's disks, as this one would be after its server was turned off
    /// and on: the same size, command, environment and services, but nothing of what it had in memory. It has a network
    /// to itself, and can send nothing out.
    pub async fn cold(&self, like: &str, new: &Passes) -> Res<Cold> {
        let m = self.runs(like).await?.into_iter().next().ok_or("there is no such machine")?;
        let inside = m.inside.clone().filter(|_| m.shape.kind == Kind::Oci);
        let inside = inside.ok_or_else(|| format!("{} is not a machine that runs a command", m.name))?;
        // A copy of a disk is what a power cut would leave. A server that is started again writes out first what it still
        // holds for the disk, and a patch that was written a moment ago must not pass for one that is only in memory.
        match within(CLEAR, "writing out what the disk has not got yet", self.exec(like, "sync", None)).await? {
            (Some(0), _) => {}
            (code, said) => return Err(format!("sync ended with {code:?} in {}: {said}", m.name).into()),
        }
        let network = within(CLEAR, "a network", self.client.networks().create().name(&new.net)).await?.id;
        let mut copies = Vec::new();
        for block in m.shape.blocks() {
            copies.push(self.copied(block, &new.name).await?);
        }
        let (boot, others): (Vec<Block>, Vec<Block>) = copies.into_iter().partition(Block::is_boot);
        let boot = boot.into_iter().next().ok_or("it has no disk to start from")?.disk;
        let mut size = Size::new(m.shape.cpus, m.shape.memory);
        size.most = m.shape.most;
        let mut made = self.client.machines().create_oci(boot, size).name(&new.name);
        made = made.net(Net::new(TWIN_NET, network).egress(Egress::Nothing));
        made = others.into_iter().fold(made, |made, block| made.block(block));
        made = made.command(inside.run.command).args(inside.run.args);
        if let Some(folder) = inside.run.workdir {
            made = made.workdir(folder);
        }
        if let Some(user) = inside.run.user {
            made = made.user(user);
        }
        if let Some(when) = inside.run.when_it_ends {
            made = made.when_it_ends(when);
        }
        if let Some(signal) = inside.run.stop_signal {
            made = made.stop_signal(signal);
        }
        // They hold secrets: they are passed on, and told to nobody.
        made = inside.environment.env.into_iter().fold(made, |made, (name, value)| made.env(name, value));
        made = inside.environment.env_from.into_iter().fold(made, |made, store| made.env_from(store));
        made = inside.environment.files.into_iter().fold(made, |made, file| made.file(file));
        made = inside.services.into_iter().fold(made, |made, service| made.service(service));
        if let Some(controller) = m.needs.interrupt_controller {
            made = made.interrupt_controller(controller);
        }
        let id = within(TWIN, &format!("the birth of {}", new.name), made).await?.id;
        let born = within(TWIN, &format!("the start of {}", new.name), self.begins(id)).await?;
        if let Some(off) = &born.called_off {
            return Err(format!("{} was not started: {}", new.name, off.why).into());
        }
        match self.shut_in(born.id.as_ref()).await? {
            true => Ok(Cold { ip: address(&born)?, id: born.id.to_string() }),
            false => Err(format!("virtax reads back a way out for {}, so it is asked nothing", new.name).into()),
        }
    }

    /// Waits until a new machine runs, or did. Its command may end as soon as it began, and that such a one answers nobody is
    /// for whoever asks it to find out.
    async fn begins(&self, id: virtax::MachineId) -> Res<Machine> {
        loop {
            let m = self.client.machine(id.clone()).get().await?;
            if m.phase == Phase::Running || m.ended.is_some() || m.called_off.is_some() {
                return Ok(m);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The same block, on a copy of its disk that goes by this name.
    async fn copied(&self, block: &Block, name: &str) -> Res<Block> {
        let copy = self.client.disk(block.disk.clone()).copy().name(name).wait();
        let copy = within(TWIN, "a copy of a twin's disk", copy).await?;
        if let DiskState::Failed { why } = copy.state {
            return Err(format!("the disk of a twin could not be copied: {why}").into());
        }
        let mut block = block.clone();
        block.disk = copy.id;
        Ok(block)
    }

    /// Whether the machine is there and does not run any more.
    pub async fn has_stopped(&self, machine: &str) -> bool {
        self.there(machine).await.is_ok_and(|all| all.iter().any(|m| m.phase.to_string() != "running"))
    }

    /// Waits until a machine that just started does what it is told: it is there before anything in it is.
    async fn answers(&self, machine: &str) -> Res<()> {
        let began = Instant::now();
        loop {
            match self.exec(machine, "true", None).await {
                Ok(_) => return Ok(()),
                Err(e) if began.elapsed() > CLEAR => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    }

    /// Runs a program inside for as long as somebody holds the ends of the line to it: what goes in, and what it writes.
    pub async fn line(&self, machine: &str, command: &[&str]) -> Res<(mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>)> {
        let handle = self.client.machine(machine.parse::<virtax::MachineId>()?);
        let ((say, said), (tell, told)) = (mpsc::channel(16), mpsc::channel(16));
        let typed = tokio_stream::wrappers::ReceiverStream::new(said).map(Typed::Chunk);
        let mut out = handle.exec(Exec::new(command.iter().copied()), typed).await?;
        tokio::spawn(async move {
            while let Some(Ok(written)) = out.next().await {
                match written {
                    Written::Output(b) if tell.send(b.to_vec()).await.is_err() => break,
                    Written::Exited(_) => break,
                    _ => {}
                }
            }
        });
        Ok((say, told))
    }

    /// Tells a command inside a text, and gives how it ended, what it answered, and what it complained of.
    pub async fn tell(
        &self,
        machine: &str,
        command: &str,
        folder: &str,
        env: &[(&str, &str)],
        text: &[u8],
    ) -> Res<(Option<i32>, String, String)> {
        let handle = self.client.machine(machine.parse::<virtax::MachineId>()?);
        let exec = env.iter().fold(Exec::new(["sh", "-c", command]).cwd(folder), |exec, (k, v)| exec.env(*k, *v));
        let typed: Vec<Typed> = text.chunks(CHUNK).map(|c| Typed::Chunk(c.to_vec())).chain([Typed::End]).collect();
        let mut out = handle.exec(exec, tokio_stream::iter(typed)).await?;
        let (mut said, mut complains, mut code) = (Vec::new(), Vec::new(), None);
        while let Some(written) = out.next().await {
            match written? {
                Written::Output(b) => said.extend(b),
                Written::Errors(b) if complains.len() < SAID => complains.extend(b),
                Written::Exited(Ended::Code(c)) => code = Some(c),
                _ => {}
            }
            if said.len() > 4 * SAID {
                return Err(format!("it said more than {} KiB", (4 * SAID) >> 10).into());
            }
        }
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        Ok((code, text(said), text(complains)))
    }

    async fn shut_in(&self, machine: &str) -> Res<bool> {
        let m = self.client.machine(machine.parse::<virtax::MachineId>()?).get().await?;
        Ok(m.shape.nets().all(|n| matches!(n.egress, Egress::Nothing)))
    }

    /// The net a machine is reached by comes first.
    pub async fn ways_out(&self, machines: &str) -> Res<WaysOut> {
        Ok(ways_of(self.there(machines).await?.iter().map(Some)))
    }

    /// The same of those that are left, when some of them are gone.
    pub async fn ways_left(&self, machines: &str) -> Res<WaysOut> {
        Ok(ways_of(self.left_of(machines).await?.iter().map(Option::as_ref)))
    }

    /// Changes what running machines may send to the outside. One that cannot be changed keeps nobody from the others.
    pub async fn let_out(&self, machines: &str, ways: WaysOut) -> Res<()> {
        #[cfg(test)]
        if let Some(all) = &self.pretended {
            let refuses = all.lock().unwrap().iter().any(|(id, _)| id == "virtax refuses");
            return if refuses { Err("refused".into()) } else { Ok(()) };
        }
        let ids: Vec<&str> = each(machines).collect();
        let change = async |Way { machine, net, egress }: Way| -> Res<()> {
            let id = ids.get(machine).ok_or("there is no such machine to let out")?;
            let handle = self.client.machine(id.parse::<virtax::MachineId>()?);
            let done = within(CLEAR, "changing a machine's way out", handle.egress(&net, egress)).await;
            done.map(drop).map_err(|e| format!("{id} by {net}: {e}").into())
        };
        let failed: Vec<String> = join_all(ways.into_iter().map(change))
            .await
            .into_iter()
            .filter_map(Result::err)
            .map(|e| e.to_string())
            .collect();
        if failed.is_empty() { Ok(()) } else { Err(failed.join("; ").into()) }
    }

    /// Puts a file into a folder inside the machine, or the one that visitors reach.
    pub async fn put(&self, machine: &str, folder: &str, name: &str, bytes: &[u8]) -> Res<()> {
        let receive = Exec::new(["sh", "-c", r#"mkdir -p "$1" && cat >"$1/$2""#, "sh", folder, name]);
        let typed = bytes.chunks(CHUNK).map(|c| Typed::Chunk(c.to_vec())).chain([Typed::End]).collect();
        match self.run(machine, receive, typed).await? {
            (Some(0), _) => Ok(()),
            (code, said) => Err(format!("{name} could not be put into the machine (exit {code:?}): {said}").into()),
        }
    }

    /// Runs a shell command inside the machine, in `folder` when given: its exit code, and what it wrote.
    pub async fn exec(&self, machine: &str, command: &str, folder: Option<&str>) -> Res<(Option<i32>, String)> {
        let exec = Exec::new(["sh", "-c", command]);
        self.run(machine, if let Some(folder) = folder { exec.cwd(folder) } else { exec }, vec![Typed::End]).await
    }

    async fn run(&self, machine: &str, exec: Exec, typed: Vec<Typed>) -> Res<(Option<i32>, String)> {
        let handle = self.client.machine(self.one_of(machine, None)?.parse::<virtax::MachineId>()?);
        let mut out = handle.exec(exec, tokio_stream::iter(typed)).await?;
        let (mut said, mut code) = (Vec::new(), None);
        while let Some(written) = out.next().await {
            match written? {
                Written::Output(b) | Written::Errors(b) => {
                    said.extend(b);
                    if said.len() > 4 * SAID {
                        said.drain(SAID..said.len() - SAID); // a command that never stops talking must not fill us up
                    }
                }
                Written::Exited(Ended::Code(c)) => code = Some(c),
                Written::Exited(Ended::Signal(s)) => said.extend(format!("\nended by signal {s}").into_bytes()),
                _ => {} // taken by another reader, or news a newer cluster sends
            }
        }
        Ok((code, String::from_utf8_lossy(&said).into_owned()))
    }

    /// Stops machines and removes them with their disks, and the network they had to themselves. Failures are only
    /// reported: clearing away never stops the flow.
    pub async fn remove(&self, machines: &str) -> Option<String> {
        let gone = join_all(each(machines).map(|machine| self.remove_one(machine))).await;
        let (nets, why): (Vec<_>, Vec<_>) = gone.into_iter().unzip();
        let why: Vec<String> = why.into_iter().flatten().collect();
        let nets: HashSet<virtax::NetworkId> = nets.into_iter().flatten().collect();
        for net in nets {
            let handle = self.client.network(net);
            if why.is_empty() && handle.get().await.is_ok_and(|n| n.name.starts_with(&self.nets)) {
                let _ = handle.remove().await;
            }
        }
        (!why.is_empty()).then(|| why.join("; "))
    }

    /// The networks that the machine was on, and why it is still there when it is.
    async fn remove_one(&self, machine: &str) -> (Vec<virtax::NetworkId>, Option<String>) {
        #[cfg(test)]
        if let Some(all) = &self.pretended {
            all.lock().unwrap().retain(|(id, _)| id != machine);
            return (Vec::new(), None);
        }
        let handle = self.client.machine(virtax::MachineId::from(machine));
        let seen = handle.get().await.ok();
        let nets = seen.iter().flat_map(|m| m.shape.nets().map(|n| n.network.clone()).collect::<Vec<_>>()).collect();
        let _ = tokio::time::timeout(CLEAR, handle.stop().force().wait()).await;
        let gone = within(CLEAR, "clearing a machine away", handle.remove().disks(RemoveDisks::All)).await;
        // One that is gone already is no failure.
        let gone = match gone {
            Err(e) if matches!(e.downcast_ref::<virtax::Error>(), Some(virtax::Error::Missing(_))) => Ok(()),
            gone => gone.map(drop),
        };
        if gone.is_ok() {
            let _ = self.passing.change(|names| seen.is_some_and(|m| names.remove(&m.name)));
        }
        (nets, gone.err().map(|e| e.to_string()))
    }
}

/// Asks until the answer is `good`. When the time is over, the last answer stands, and an error is one. A question that was
/// cut short is none.
async fn until_known<T>(limit: Duration, ask: impl AsyncFn() -> Res<T>, good: impl Fn(&T) -> bool) -> Res<T> {
    let until = tokio::time::Instant::now() + limit;
    let mut told = Err("no answer".into());
    loop {
        // When half of the time goes by without an answer, it is asked once more, and whichever comes first counts.
        let first = ask();
        tokio::pin!(first);
        let half = until.min(tokio::time::Instant::now() + limit / 2);
        let heard = match tokio::time::timeout_at(half, &mut first).await {
            Ok(now) => Some(now),
            Err(_) => tokio::select! {
                now = first => Some(now),
                now = ask() => Some(now),
                () = tokio::time::sleep_until(until) => None,
            },
        };
        if let Some(now) = heard {
            told = now;
        }
        if told.as_ref().is_ok_and(&good) || tokio::time::Instant::now() >= until {
            return told;
        }
        tokio::time::sleep_until(until.min(tokio::time::Instant::now() + limit / 20)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn who_waits_for_an_answer_takes_no_error_for_one_and_waits_no_longer_than_that() {
        let limit = Duration::from_millis(200);
        let ask = async |answers: &[Result<&'static str, &'static str>]| {
            let asked = std::sync::atomic::AtomicUsize::new(0);
            let next = async || {
                let n = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                answers[n.min(answers.len() - 1)].map_err(Into::into)
            };
            until_known(limit, next, |m| *m == "running").await.map_err(|e| e.to_string())
        };
        assert_eq!(ask(&[Err("busy"), Err("busy"), Ok("running")]).await, Ok("running"));
        assert_eq!(ask(&[Ok("starting"), Ok("running")]).await, Ok("running"));
        assert_eq!(ask(&[Ok("stopped")]).await, Ok("stopped"));
        assert_eq!(ask(&[Err("busy")]).await, Err("busy".into()), "nobody knows, and that is no answer");
        // Each answer takes a while, so the time is over in the middle of one. What was told before that still stands.
        for takes in [7, 13, 30, 120, 160] {
            let slow = async || {
                tokio::time::sleep(Duration::from_millis(takes)).await;
                Ok("stopped")
            };
            let told = until_known(limit, slow, |m| *m == "running").await.map_err(|e| e.to_string());
            assert_eq!(told, Ok("stopped"), "{takes} ms for each");
        }
        let (began, asked) = (Instant::now(), std::sync::atomic::AtomicUsize::new(0));
        let never = until_known(
            limit,
            async || {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::future::pending::<Res<()>>().await
            },
            |()| true,
        );
        assert_eq!(never.await.map_err(|e| e.to_string()), Err("no answer".into()));
        assert!(began.elapsed() < limit * 3 / 2, "{:?}", began.elapsed());
        assert_eq!(asked.into_inner(), 2);
    }

    #[tokio::test]
    async fn machines_that_belong_together_go_by_one_id_and_are_called_alike() {
        let mut v = Virt::nowhere().await;
        assert_eq!(v.called("shop-control-3"), ["shop-control-3"]);
        assert_eq!(v.one_of("mch_a", None).unwrap(), "mch_a");
        assert!(v.one_of("mch_a", Some("db")).unwrap_err().to_string().contains("--with db"));
        v.belong_together(vec!["shop".into(), "db".into()]);
        assert_eq!(v.called("shop-control-3"), ["shop-control-3", "db-control-3"]);
        let of = |name: Option<&str>| v.one_of("mch_a+mch_b", name).map_err(|e| e.to_string());
        assert_eq!((of(None), of(Some("shop")), of(Some("db"))), (Ok("mch_a"), Ok("mch_a"), Ok("mch_b")));
        assert!(of(Some("mail")).unwrap_err().contains("only shop and db"));
        assert!(v.one_of("mch_a", Some("db")).is_err(), "from before the two belonged together");
        // Whoever looks for a twin finds both, and the second also when the first is gone.
        let all = ["db", "db-backup-7", "db-control-7", "shop-control-7", "shop", "db-without-7", "shopping-control-7"];
        let machines = all.map(|name| (name.to_string(), format!("mch_{name}"))).into_iter();
        assert_eq!(
            v.as_one(machines, |name| name.starts_with("shop-control-") || name.starts_with("shop-without-")),
            [
                ("mch_shop-control-7+mch_db-control-7".to_string(), "shop-control-7".to_string()),
                ("mch_db-without-7".to_string(), "shop-without-7".to_string())
            ]
        );
        // What is written down of one is written down of both, and goes with both.
        v.passes("shop-control-3").unwrap();
        v.passes("shop-control-30").unwrap();
        v.keep("shop-control-3").unwrap();
        assert_eq!(v.leftovers().into_iter().collect::<Vec<_>>(), ["db-control-30", "shop-control-30"]);
        let points = HashSet::from(["pnt_a".to_string(), "pnt_b".to_string()]);
        assert!(there(&points, "pnt_a+pnt_b") && there(&points, "pnt_b") && !there(&points, "pnt_a+pnt_c"));
    }

    #[test]
    fn each_machine_that_takes_a_place_gets_the_way_out_of_the_one_before_it() {
        let way = |machine, net: &str, open| Way {
            machine,
            net: net.into(),
            egress: if open { Egress::Everything } else { Egress::Nothing },
        };
        let was = vec![way(0, "eth0", true), way(0, "eth1", true), way(1, "lan", false)];
        assert_eq!(for_twins(&was), [way(0, "eth0", true), way(1, "eth0", false)]);
        assert_eq!(shut(&was), [way(0, "eth0", false), way(0, "eth1", false), way(1, "lan", false)]);
        assert!(ways_of([None, None].into_iter()).is_empty(), "nobody is left");
        // A gate that starts again finds the old ones shut in, and reads what they had from those in their place.
        let now = vec![way(0, "eth0", true), way(1, "eth0", false)];
        assert_eq!(open_as(shut(&was), &now), [way(0, "eth0", true), way(0, "eth1", false), way(1, "lan", false)]);
    }

    #[test]
    fn a_twin_never_gets_an_address_that_its_own_memory_knows_as_somebody_elses() {
        let ip = |last: u8| Ipv4Addr::new(10, 64, 0, last);
        let (old, mut given) = ([ip(3), ip(2)], HashSet::new());
        let mut next = |taken: &[u8]| next_besides(&old, &taken.iter().map(|last| ip(*last)).collect(), &mut given);
        assert_eq!(next(&[2, 3, 9]), None, "virtax cannot give what somebody has");
        // The machines of the point are gone. Virtax would give 2 and 3 to the next ones that come.
        assert_eq!([next(&[4]), next(&[4])], [Some(ip(5)), Some(ip(6))]);
        assert_eq!(next(&[3, 4]), Some(ip(7)), "one that is free is enough, and none is given twice");
    }

    #[test]
    fn which_twins_are_only_passing_outlives_the_gate() {
        let dir = std::env::temp_dir().join(format!("uchron-passing-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let passing = Passing::at(&dir).unwrap();
        for name in ["shop-control-1", "shop-candidate-1", "shop-without-1"] {
            passing.change(|names| names.insert(name.into())).unwrap();
        }
        passing.change(|names| names.remove("shop-candidate-1")).unwrap(); // swapped in
        passing.change(|names| names.remove("shop-control-1")).unwrap(); // cleared away
        drop(passing); // the gate broke off
        let left = Passing::at(&dir).unwrap().names.into_inner().unwrap();
        assert_eq!(left.into_iter().collect::<Vec<_>>(), ["shop-without-1"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn what_never_ends_is_given_up_with_a_word_on_where_to_look() {
        let never = std::future::pending::<Result<(), std::io::Error>>();
        let e = within(Duration::from_millis(20), "the birth of shop-control-1", never).await.unwrap_err().to_string();
        assert!(e.starts_with("the birth of shop-control-1 was not done within") && e.contains("journalctl"), "{e}");
        let fine = within(Duration::from_secs(1), "a thing", async { Ok::<_, std::io::Error>(7) }).await;
        assert_eq!(fine.unwrap(), 7);
    }
}
