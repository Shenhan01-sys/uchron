//! Everything uchron asks of virtax, through its Rust SDK: find a machine, take a point of it, give birth to a twin
//! from a point on a network it cannot leave, run a command inside, and clear the twin away.

use crate::Res;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashSet},
    future::IntoFuture,
    io,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio_stream::StreamExt;
use virtax::{
    Arrival, Client, Egress, Ended, Exec, Machine, Net, PointState, RemoveDisks, Typed, UsesService, Written,
};

/// How long virtax may take over a point, while visitors wait; over a twin; and over clearing a machine away.
const POINT: Duration = Duration::from_secs(30);
const TWIN: Duration = Duration::from_secs(120);
const CLEAR: Duration = Duration::from_secs(60);

/// The one net a twin has.
pub const TWIN_NET: &str = "eth0";

/// What the clock helper is called in the cluster's configuration, when its operator offers it.
pub const CLOCK_SERVICE: &str = "uchron-clock";

/// How much of the beginning and of the end of what a command says is kept, when it says a lot.
const SAID: usize = 256 << 10;
/// How much of a file goes to a machine at a time.
const CHUNK: usize = 256 << 10;

pub struct Virt {
    /// What the networks made for twins are called, each with its twin's name behind it.
    nets: String,
    client: Client,
    passing: Passing,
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

/// The nets of a machine, and what it may send to the outside through each.
pub type WaysOut = Vec<(String, Egress)>;

/// The same nets, with nothing allowed out.
pub fn shut(ways: &WaysOut) -> WaysOut {
    ways.iter().map(|(net, _)| (net.clone(), Egress::Nothing)).collect()
}

/// A twin as virtax made it.
pub struct Born {
    pub id: String,
    pub ip: IpAddr,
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

impl Virt {
    pub async fn connect(nets: &str) -> Res<Self> {
        Ok(Virt { nets: format!("{nets}-"), client: Client::from_env().await?, passing: Passing::default() })
    }

    /// One that nobody answers, for tests of what needs none.
    #[cfg(test)]
    pub async fn nowhere() -> Self {
        let key: virtax::ApiKey = "none".parse().unwrap();
        let client = Client::connect(&"127.0.0.1".parse().unwrap(), key).await.unwrap();
        Virt { nets: "none-".into(), client, passing: Passing::default() }
    }

    /// Writes down in this folder, from now on, which twins are only passing, and reads what an earlier gate wrote there.
    pub fn remember_in(&mut self, dir: &Path) -> Res<()> {
        self.passing = Passing::at(dir).map_err(|e| format!("{}: {e}", dir.join("twins").display()))?;
        Ok(())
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
        self.passing.change(|names| names.remove(name)).map_err(|e| format!("{name} could not be kept: {e}").into())
    }

    /// Clears away the networks of twins that were never born, or are gone.
    pub async fn clear_networks(&self, twins: impl Iterator<Item = &String>) {
        let mut names: BTreeSet<String> = twins.cloned().collect();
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

    /// The ids and names of all machines whose name is one of these.
    pub async fn named(&self, wanted: impl Fn(&str) -> bool) -> Res<Vec<(String, String)>> {
        let all = within(CLEAR, "the list of machines", self.client.machines().list()).await?;
        Ok(all.into_iter().filter(|m| wanted(&m.name)).map(|m| (m.id.to_string(), m.name)).collect())
    }

    /// The machine with this id, when it runs.
    pub async fn runs(&self, id: &str) -> Res<Machine> {
        let m = self.client.machine(id.parse::<virtax::MachineId>()?).get().await?;
        if m.phase.to_string() == "running" { Ok(m) } else { Err(format!("{} is {}", m.name, m.phase).into()) }
    }

    /// Takes a point and waits until it is ready: only then is the instant it holds certain. A point that takes too
    /// long is given up, because every visitor waits for it.
    pub async fn capture(&self, machine: &str, name: &str) -> Res<String> {
        let machine = self.client.machine(machine.parse::<virtax::MachineId>()?);
        let point = match within(POINT, "the point", machine.capture().name(name).wait()).await {
            Ok(point) => point,
            Err(e) => {
                for p in self.client.points().list().await.unwrap_or_default() {
                    if p.name == name && p.state != PointState::Ready {
                        let _ = tokio::time::timeout(CLEAR, self.client.point(p.id).remove()).await;
                    }
                }
                return Err(e);
            }
        };
        if let PointState::Failed { why } = point.state {
            let _ = self.client.point(point.id).remove().await;
            return Err(format!("the point could not be kept: {why}").into());
        }
        Ok(point.id.to_string())
    }

    /// A point of a twin, for others to be born from. Like the twin it is only passing, and its name is written down.
    pub async fn halfway(&self, twin: &str, name: &str) -> Res<String> {
        self.passing.change(|names| names.insert(name.to_string()))?;
        let point = self.capture(twin, name).await;
        if point.is_err() {
            self.passing.change(|names| names.remove(name))?;
        }
        point
    }

    /// Lets go of such a point when no twin is left that was born from it.
    pub async fn forget_halfway(&self, point: &str, name: &str) -> Res<()> {
        self.forget(point).await?;
        Ok(self.passing.change(|names| names.remove(name))?)
    }

    /// Lets go of points of twins that nobody needs any more.
    pub async fn clear_points(&self, names: &BTreeSet<String>) {
        for p in self.client.points().list().await.unwrap_or_default() {
            if names.contains(&p.name) {
                let _ = self.forget(p.id.as_ref()).await;
            }
        }
    }

    /// Every point virtax has that a machine can be born from.
    pub async fn points(&self) -> Res<HashSet<String>> {
        let all = within(CLEAR, "the list of points", self.client.points().list()).await?;
        Ok(all.into_iter().filter(|p| p.state == PointState::Ready).map(|p| p.id.to_string()).collect())
    }

    /// Lets go of a point. One that is gone already is no failure.
    pub async fn forget(&self, point: &str) -> Res<()> {
        let id: virtax::PointId = point.parse()?;
        match within(CLEAR, "letting go of a point", self.client.point(id).remove()).await {
            Err(e) if self.points().await?.contains(point) => Err(e),
            _ => Ok(()),
        }
    }

    /// The pool's size, how much of it is used, and what virtax keeps for what is new.
    pub async fn room(&self) -> Res<(u128, u128, u128)> {
        let pool = within(CLEAR, "the pool's state", self.client.pool()).await?;
        let sum = |of: fn(&virtax::PoolVolumeSeen) -> virtax::Bytes| pool.volumes.iter().map(|v| of(v).whole()).sum();
        Ok((sum(|v| v.size), sum(|v| v.used), pool.reserve.whole()))
    }

    /// A machine that carries on from the point, on its own copy of the point's boot disk, and unable to send anything
    /// out. It has a network to itself: a twin that patches are tried on, or an agent looks around in, must not reach
    /// another, and least of all one that answers visitors since a swap. A twin that fails halfway is cleared away,
    /// disk, network and all.
    pub async fn twin(&self, point: &str, name: &str) -> Res<Born> {
        if !self.named(|n| n == name).await?.is_empty() {
            return Err(format!("there is a machine named {name} already").into());
        }
        self.passing.change(|names| names.insert(name.to_string())).map_err(|e| format!("{name} is not born: {e}"))?;
        let network = within(CLEAR, "a network", self.client.networks().create().name(format!("{}{name}", self.nets)));
        let network = network.await?.id;
        let born = self.born(point, name, &network).await;
        if born.is_err() {
            let _ = self.client.network(network).remove().await;
        }
        born
    }

    async fn born(&self, point: &str, name: &str, network: &virtax::NetworkId) -> Res<Born> {
        let point: virtax::PointId = point.parse()?;
        let disk = within(TWIN, "a copy of the point's disk", self.client.point(point.clone()).boot_disk()).await?;
        let net = Net::new(TWIN_NET, network.clone()).egress(Egress::Nothing);
        let made = self.client.machines().create_from_point(point, disk.id.clone()).name(name).net(net).wait();
        let made = within(TWIN, &format!("the birth of {name}"), made).await;
        let born = match made {
            Ok(Arrival::Arrived(m)) => match (address(&m), self.shut_in(m.id.as_ref()).await) {
                (Ok(ip), Ok(shut_in)) => return Ok(Born { id: m.id.to_string(), ip, shut_in }),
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

    pub async fn shut_in(&self, machine: &str) -> Res<bool> {
        let m = self.client.machine(machine.parse::<virtax::MachineId>()?).get().await?;
        Ok(m.shape.nets().all(|n| matches!(n.egress, Egress::Nothing)))
    }

    /// The net visitors reach the machine by comes first.
    pub async fn ways_out(&self, machine: &str) -> Res<WaysOut> {
        let m = self.client.machine(machine.parse::<virtax::MachineId>()?).get().await?;
        let mut nets: Vec<&Net> = m.shape.nets().collect();
        nets.sort_by_key(|n| n.address.is_none());
        Ok(nets.into_iter().map(|n| (n.name.clone(), n.egress.clone())).collect())
    }

    /// Changes what a running machine may send to the outside.
    pub async fn let_out(&self, machine: &str, ways: WaysOut) -> Res<()> {
        let handle = self.client.machine(machine.parse::<virtax::MachineId>()?);
        for (net, egress) in ways {
            within(CLEAR, "changing a machine's way out", handle.egress(&net, egress)).await?;
        }
        Ok(())
    }

    /// Puts a file into a folder inside the machine.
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
        let handle = self.client.machine(machine.parse::<virtax::MachineId>()?);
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

    /// Stops a machine and removes it with its disks, and the network it had to itself. Failures are only reported:
    /// clearing away never stops the flow.
    pub async fn remove(&self, machine: &str) -> Option<String> {
        let id: virtax::MachineId = machine.parse().ok()?;
        let handle = self.client.machine(id);
        let seen = handle.get().await.ok();
        let nets: Vec<virtax::NetworkId> =
            seen.iter().flat_map(|m| m.shape.nets().map(|n| n.network.clone()).collect::<Vec<_>>()).collect();
        let _ = tokio::time::timeout(CLEAR, handle.stop().force().wait()).await;
        let gone = within(CLEAR, "clearing a machine away", handle.remove().disks(RemoveDisks::All)).await;
        for net in nets {
            let handle = self.client.network(net);
            if gone.is_ok() && handle.get().await.is_ok_and(|n| n.name.starts_with(&self.nets)) {
                let _ = handle.remove().await;
            }
        }
        if gone.is_ok() {
            let _ = self.passing.change(|names| seen.is_some_and(|m| names.remove(&m.name)));
        }
        gone.err().map(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
