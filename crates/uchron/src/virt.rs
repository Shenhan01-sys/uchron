//! Everything uchron asks of virtax, through its Rust SDK: find a machine, take a point of it, give birth to a twin
//! from a point on a network it cannot leave, run a command inside, and clear the twin away.

use crate::Res;
use std::net::IpAddr;
use tokio_stream::StreamExt;
use virtax::{Arrival, Client, Egress, Ended, Exec, Machine, Net, PointState, RemoveDisks, Typed, Written};

/// How much of a file goes to a machine at a time.
const CHUNK: usize = 256 << 10;

pub struct Virt {
    client: Client,
}

/// A twin as virtax made it.
pub struct Born {
    pub id: String,
    pub ip: IpAddr,
    /// Whether every net of it may send nothing to the outside, as the API reads it back.
    pub shut_in: bool,
    /// How many processors it has, as the machine it carries on from had, and how many it may have while it runs.
    pub cpus: u32,
    pub most: u32,
}

pub fn address(m: &Machine) -> Res<IpAddr> {
    let address = m.shape.nets().find_map(|n| n.address.clone()).ok_or(format!("{} has no address", m.name))?;
    Ok(address.split('/').next().unwrap_or(&address).parse()?)
}

fn born(m: &Machine, ip: IpAddr, shut_in: bool) -> Born {
    let most = m.shape.most.as_ref().and_then(|most| most.cpus).unwrap_or(m.shape.cpus);
    Born { id: m.id.to_string(), ip, shut_in, cpus: m.shape.cpus, most: most.max(m.shape.cpus) }
}

impl Virt {
    pub async fn connect() -> Res<Self> {
        Ok(Virt { client: Client::from_env().await? })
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

    /// Takes a point and waits until it is ready: only then is the instant it holds certain.
    pub async fn capture(&self, machine: &str, name: &str) -> Res<String> {
        let point = self.client.machine(machine.parse::<virtax::MachineId>()?).capture().name(name).wait().await?;
        if let PointState::Failed { why } = point.state {
            return Err(format!("the point could not be kept: {why}").into());
        }
        Ok(point.id.to_string())
    }

    /// The network of this name, made when there is none.
    pub async fn network(&self, name: &str) -> Res<virtax::NetworkId> {
        if let Some(n) = self.client.networks().list().await?.into_iter().find(|n| n.name == name) {
            return Ok(n.id);
        }
        Ok(self.client.networks().create().name(name).await?.id)
    }

    /// A machine that carries on from the point, on its own copy of the point's boot disk, on `network`, and unable to
    /// send anything out. A twin that fails halfway is cleared away, disk and all.
    pub async fn twin(&self, point: &str, name: &str, network: &virtax::NetworkId) -> Res<Born> {
        let point: virtax::PointId = point.parse()?;
        let disk = self.client.point(point.clone()).boot_disk().await?;
        let net = Net::new("eth0", network.clone()).egress(Egress::Nothing);
        let made = self.client.machines().create_from_point(point, disk.id.clone()).name(name).net(net).wait().await;
        let born = match made {
            Ok(Arrival::Arrived(m)) => match (address(&m), self.shut_in(m.id.as_ref()).await) {
                (Ok(ip), Ok(shut_in)) => return Ok(born(&m, ip, shut_in)),
                (Err(e), _) | (_, Err(e)) => Err(e),
            },
            Ok(other) => Err(format!("{name} did not come up: {:?}", other.machine().phase).into()),
            Err(e) => Err(e.into()),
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

    /// Changes how many processors a running machine has.
    pub async fn resize(&self, machine: &str, cpus: u32) -> Res<()> {
        self.client.machine(machine.parse::<virtax::MachineId>()?).resize().cpus(cpus).await?;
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
                Written::Output(b) | Written::Errors(b) => said.extend(b),
                Written::Exited(Ended::Code(c)) => code = Some(c),
                Written::Exited(Ended::Signal(s)) => said.extend(format!("\nended by signal {s}").into_bytes()),
                _ => {} // taken by another reader, or news a newer cluster sends
            }
        }
        Ok((code, String::from_utf8_lossy(&said).into_owned()))
    }

    /// Stops a machine and removes it with its disks. Failures are only reported: clearing away never stops the flow.
    pub async fn remove(&self, machine: &str) -> Option<String> {
        let id: virtax::MachineId = machine.parse().ok()?;
        let handle = self.client.machine(id);
        let _ = handle.stop().force().wait().await;
        handle.remove().disks(RemoveDisks::All).await.err().map(|e| e.to_string())
    }
}
