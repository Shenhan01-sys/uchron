//! `uchron updates`: which security updates a machine lacks, and the files they come in, in a folder.
//!
//! The machine itself is asked nothing. A twin of its newest point is, and that has no way out. So this computer fetches
//! what the twin's apt needs, from the addresses the machine uses anyway: first the signed lists, and then the updates.
//! Those addresses, and whose signature is believed, come from the first point that is still there: whoever broke in since
//! may have written others. When the newest point tells something else, nothing is fetched by either.
//! What is missing, and whether the lists are signed by who the machine trusts, is for the twin's apt to say. A list that
//! could not be fetched, read or believed is an error and never "nothing is missing".

use crate::{Res, control::Line, points};
use futures_util::future::join_all;
use jiff::{Timestamp, fmt::strtime, tz::TimeZone};
use serde_json::{Value, json};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

/// What asks the apt of the twin.
const SCRIPT: (&str, &str) = ("missing.sh", include_str!("missing.sh"));
/// An archive whose list of security updates is older than this no longer gets any, or somebody serves an old one.
pub const STALE: i64 = 14 * 86400;
/// How far ahead of this computer's clock an archive's may be.
const AHEAD: i64 = 86400;
/// How large a list may be, and a signed list of lists.
const LIST: u64 = 512 << 20;
const LISTS: u64 = 16 << 20;
/// How many files are fetched at once, and how long one may take.
const ABREAST: usize = 6;
const PATIENCE: Duration = Duration::from_secs(900);
/// Canonical's list of its security notices. It is fetched whole, so nobody learns which of them somebody lacks.
const NOTICES: &str = "https://security-metadata.canonical.com/oval/com.ubuntu.CODENAME.usn.oval.xml.bz2";
/// How a machine tells what it is made of, so nothing else goes into a command or a file's name.
const NAME: &str = "+.-:_~%";

/// What stands beside an update that a replay cannot say much about.
const UNUSED: &str = "no program that runs has it open, so a rehearsal says little about it";

/// What to look at, and where the files go.
pub struct Ask<'a> {
    /// The control socket of the running watch.
    pub socket: &'a Path,
    /// Which of the machines that belong together, when it is not the one that visitors reach.
    pub inside: Option<&'a str>,
    /// A folder that is not there yet, or empty.
    pub into: &'a Path,
}

/// Goes to whoever waits, on the way.
type Tell<'a> = &'a (dyn Fn(&str) + Sync);

/// One archive's part for one release, such as `http://archive.ubuntu.com/ubuntu` and `noble-security`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Source {
    base: String,
    suite: String,
    /// Which lists of it the machine reads: component and architecture.
    lists: BTreeSet<(String, String)>,
}

/// What the twin says of itself.
#[derive(Debug, Default)]
struct Machine {
    system: String,
    codename: String,
    sources: Vec<Source>,
    /// Suites whose address holds a password. The twin keeps the address to itself.
    private: Vec<String>,
    /// Suites at addresses that are not of the web.
    odd: Vec<String>,
    /// The key files that a source names, by its address and its suite.
    keys: BTreeMap<(String, String), BTreeSet<String>>,
    /// What is in the key files, by their paths: in those that a source names, and in those that apt believes for all.
    named: BTreeMap<String, String>,
    common: BTreeMap<String, String>,
}

/// Whether a text is made of nothing but letters, digits and these.
fn plain(text: &str, also: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || also.contains(c))
}

/// Text of the twin's, for a person to read: no control characters, and no password that stands in an address.
fn readable(text: &str) -> String {
    let words = text.split_inclusive(char::is_whitespace).map(|word| match (word.find("://"), word.rfind('@')) {
        (Some(from), Some(at)) if from < at => format!("{}…{}", &word[..from + 3], &word[at..]),
        _ => word.to_string(),
    });
    words.collect::<String>().chars().filter(|c| !c.is_control() || *c == '\n').collect()
}

impl Machine {
    fn read(said: &[String]) -> Res<Self> {
        let mut m = Machine::default();
        let mut lists: BTreeMap<(String, String), BTreeSet<(String, String)>> = BTreeMap::new();
        for line in said {
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            match word {
                "system" => {
                    let (system, codename) = rest.split_once(' ').unwrap_or((rest, ""));
                    (m.system, m.codename) = (system.to_string(), codename.to_string());
                }
                "private" => m.private.push(if plain(rest, "/.-_") { rest } else { "without a name" }.to_string()),
                "key" => {
                    if let [base, suite, key] = rest.splitn(3, ' ').collect::<Vec<_>>()[..] {
                        let of = (base.trim_end_matches('/').to_string(), suite.to_string());
                        m.keys.entry(of).or_default().extend(key.split(',').map(String::from));
                    }
                }
                "sum" => {
                    if let [of, sum, path] = rest.splitn(3, ' ').collect::<Vec<_>>()[..] {
                        let of = if of == "all" { &mut m.common } else { &mut m.named };
                        of.insert(path.to_string(), sum.to_string());
                    }
                }
                "from" => {
                    // A folder of packages without releases has no security updates of its own.
                    let Some((base, path)) = rest.rsplit_once("/dists/") else { continue };
                    let is_web = base.starts_with("http://") || base.starts_with("https://");
                    if let Some(suite) = path.strip_suffix("/InRelease") {
                        match is_web && plain(base, "/.-_:~%+[]") && plain(suite, "/.-_") && !suite.contains("..") {
                            true => drop(lists.entry((base.to_string(), suite.to_string())).or_default()),
                            false => m.odd.push(if plain(suite, "/.-_") { suite } else { "without a name" }.into()),
                        }
                    } else if let Some((at, _)) = path.rsplit_once("/Packages")
                        && let Some((component, arch)) = at.rsplit_once("/binary-")
                        && arch != "all"
                        && plain(at, "/.-_")
                    {
                        // The suite comes first and may have slashes in it, and so may the component.
                        let suites = lists.iter_mut().filter(|((b, _), _)| b == base);
                        let of = suites.filter_map(|((_, suite), all)| {
                            Some((component.strip_prefix(suite.as_str())?.strip_prefix('/')?, all))
                        });
                        for (component, all) in of {
                            all.insert((component.to_string(), arch.to_string()));
                        }
                    }
                }
                _ => {}
            }
        }
        let source = |((base, suite), lists)| Source { base, suite, lists };
        m.sources = lists.into_iter().map(source).filter(|s: &Source| !s.lists.is_empty()).collect();
        Ok(m)
    }

    /// Whose signature is believed for a source: the key files, and what is in them.
    fn believes(&self, s: &Source) -> BTreeMap<&str, Option<&String>> {
        let of = (s.base.trim_end_matches('/').to_string(), s.suite.clone());
        let named: BTreeMap<_, _> =
            self.keys.get(&of).into_iter().flatten().map(|k| (&**k, self.named.get(k))).collect();
        // A key may also be named by its number, and is then one of those for all.
        match named.keys().all(|k| k.starts_with('/')) && !named.is_empty() {
            true => named,
            false => named.into_iter().chain(self.common.iter().map(|(k, sum)| (&**k, Some(sum)))).collect(),
        }
    }

    /// What of these sources, and of all that have security updates, is not as this machine had it before.
    fn changed(&self, before: &Machine, used: &[&Source]) -> Option<String> {
        let ours = |m: &Machine| m.sources.iter().filter(|s| stem(s).is_some()).cloned().collect::<BTreeSet<_>>();
        let kept = |m: &Machine| {
            let closes = |all: &[String]| all.iter().filter(|s| closes_holes(s)).cloned().collect::<BTreeSet<_>>();
            (closes(&m.private), closes(&m.odd))
        };
        let named = |s: &Source| format!("{} {}", s.base, s.suite);
        let (was, is) = (ours(before), ours(self));
        if let Some(s) = is.symmetric_difference(&was).next() {
            return Some(named(s));
        }
        if kept(self) != kept(before) {
            return Some("an archive that uchron cannot ask".into());
        }
        let other = |s: &&&Source| !self.sources.contains(s) || self.believes(s) != before.believes(s);
        used.iter().find(other).map(|s| match self.sources.contains(s) {
            true => format!("whose signature is believed for {}", named(s)),
            false => named(s),
        })
    }

    fn key(&self, base: &str, suite: &str) -> Res<String> {
        let of = (base.trim_end_matches('/').to_string(), suite.to_string());
        let Some(keys) = self.keys.get(&of) else { return Ok(String::new()) };
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        match keys.iter().all(|k| *k != "inside" && plain(k, "/.-_+")) {
            true => Ok(format!(" signed-by={}", keys.join(","))),
            false => {
                Err(format!("the key of {suite} is written into its source, which uchron cannot carry over").into())
            }
        }
    }
}

/// Whether a suite that uchron cannot ask may have updates that close a hole.
fn closes_holes(suite: &str) -> bool {
    suite.contains("security")
}

/// What a suite of security updates builds on, or nothing when it is none.
fn stem(s: &Source) -> Option<&str> {
    let (stem, rest) = s.suite.split_once('/').unwrap_or((&s.suite, ""));
    let host = host(&s.base).unwrap_or_default();
    stem.strip_suffix("-security").or_else(|| (host == "security.debian.org" && rest == "updates").then_some(stem))
}

/// The host in an address, when there is no doubt about it: in `http://a:80@b/` it is not the first.
fn host(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split('/').next().filter(|a| !a.contains('@'))?;
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then_some(host)
}

/// What tells curl where a host is, so that it does not ask again.
fn pinned(host: &str, port: u16, there: &[IpAddr]) -> String {
    let all = there.iter().map(|ip| if ip.is_ipv6() { format!("[{ip}]") } else { ip.to_string() });
    format!("{host}:{port}:{}", all.collect::<Vec<_>>().join(","))
}

fn port(url: &str) -> Option<u16> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    let behind = authority.rsplit_once(']').map_or(authority, |(_, behind)| behind);
    match behind.rsplit_once(':') {
        Some((_, port)) => port.parse().ok(),
        None => Some(if scheme == "https" { 443 } else { 80 }),
    }
}

/// Why something was not fetched.
#[derive(Debug, PartialEq)]
enum Not {
    There,
    /// Whoever keeps it asks for a password.
    Ours,
    /// It is of somebody else's archive, who calls a release by the same name.
    Kin,
    Because(String),
}

impl Not {
    fn told(self, what: &str) -> String {
        match self {
            Not::There => format!("{what} is not there"),
            Not::Ours => format!("{what} is only given for a password"),
            Not::Kin => format!("{what} is somebody else's"),
            Not::Because(why) => format!("{what} could not be fetched: {why}"),
        }
    }
}

/// Fetches files with curl, which speaks http and https to every archive, by way of whatever proxy this computer uses.
#[derive(Default)]
struct Web {
    /// For tests: a proxy that is an archive itself, and a curl that goes where it likes.
    proxy: Option<String>,
    curl: Option<PathBuf>,
}

impl Web {
    async fn is_there() -> Res<()> {
        let version = Command::new("curl").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().await;
        match version {
            Ok(done) if done.success() => Ok(()),
            _ => Err("uchron fetches updates with curl, and there is none on this computer: install it".into()),
        }
    }

    /// Whether somebody else than curl finds the names, and fetches.
    fn by_proxy(&self) -> bool {
        const NAMES: [&str; 5] = ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"];
        self.proxy.is_some() || NAMES.iter().any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
    }

    /// Where a host is, for curl to go there and nowhere else. The address is the machine's word, and somebody who broke
    /// into that could have this computer ask itself, or whoever hands it the keys to its cloud. Such a name may also be
    /// somewhere else when it was looked at than a moment later.
    async fn whereabouts(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Not> {
        let near = |ip: &IpAddr| match ip.to_canonical() {
            IpAddr::V4(ip) => ip.is_loopback() || ip.is_link_local() || ip.is_unspecified(),
            IpAddr::V6(ip) => ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unspecified(),
        };
        let all: Vec<IpAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => tokio::net::lookup_host((host, port))
                .await
                .map(|all| all.map(|at| at.ip()).collect())
                .unwrap_or_default(),
        };
        if host == "localhost" || host.ends_with(".localhost") || all.iter().any(near) {
            return Err(Not::Because(format!("{host} is this computer, or next to it")));
        }
        match all.is_empty() && !self.by_proxy() {
            true => Err(Not::Because(format!("this computer does not know where {host} is"))),
            false => Ok(all),
        }
    }

    async fn fetch(&self, url: &str, to: &Path, most: u64) -> Result<(), Not> {
        let mut url = url.to_string();
        for _ in 0..3 {
            let (host, port) = host(&url).zip(port(&url)).ok_or(Not::Because("its address has no host".into()))?;
            let (host, there) = (host.to_string(), self.whereabouts(host, port).await?);
            let mut curl = Command::new(self.curl.as_deref().unwrap_or(Path::new("curl")));
            curl.args(["-q", "--silent", "--show-error", "--globoff", "--proto", "=http,https", "--retry", "2"]);
            curl.args(["--connect-timeout", "20", "--max-time", &PATIENCE.as_secs().to_string()]);
            curl.args([
                "--max-filesize",
                &most.to_string(),
                "--write-out",
                "%{http_code} %{remote_ip} %{redirect_url}",
            ]);
            curl.args(
                there.first().map(|_| ["--resolve".to_string(), pinned(&host, port, &there)]).into_iter().flatten(),
            );

            curl.arg("--output").arg(to).args(["--url", &url]).stdin(Stdio::null()).kill_on_drop(true);
            if let Some(proxy) = &self.proxy {
                curl.args(["--noproxy", "", "--proxy", proxy]);
            }
            let ran = curl.output().await.map_err(|e| Not::Because(format!("curl: {e}")))?;
            if !ran.status.success() {
                return Err(Not::Because(readable(String::from_utf8_lossy(&ran.stderr).trim())));
            }
            let told = String::from_utf8_lossy(&ran.stdout).into_owned();
            let mut told = told.trim().splitn(3, ' ');
            let [code, from, on] = [told.next(), told.next(), told.next()].map(Option::unwrap_or_default);
            if !self.by_proxy() && !from.parse().is_ok_and(|ip: IpAddr| there.contains(&ip)) {
                return Err(Not::Because(format!("{host} answered from {}, which it is not at", readable(from))));
            }
            match code {
                "200" => {
                    // An old curl looks at the size only when it is told beforehand.
                    let size = std::fs::metadata(to).map_err(|e| Not::Because(e.to_string()))?.len();
                    return if size <= most { Ok(()) } else { Err(Not::Because("it is larger than it may be".into())) };
                }
                "404" => return Err(Not::There),
                "401" => return Err(Not::Ours),
                // The same archive, by https. Another address is none that the machine uses.
                "301" | "302" | "307" | "308" if self::host(on) == Some(&host) => url = on.to_string(),
                "301" | "302" | "307" | "308" => {
                    let other = self::host(on).unwrap_or("nowhere");
                    return Err(Not::Because(format!(
                        "{host} sends on to {}, which the machine does not use",
                        readable(other)
                    )));
                }
                code => return Err(Not::Because(format!("{host} answered {code}"))),
            }
        }
        Err(Not::Because("it is sent on again and again".into()))
    }
}

/// The part of a signed list of lists that is signed, as far as uchron reads it. The twin's apt looks at the signature.
#[derive(Debug, Default)]
struct Release {
    /// Whose it is, such as `Ubuntu`.
    origin: String,
    date: i64,
    until: Option<i64>,
    by_hash: bool,
    /// The SHA-256 and the size of every list, by its path.
    files: BTreeMap<String, (String, u64)>,
}

/// A time as archives write it: `Sun, 27 Dec 2026  7:44:42 UTC`.
fn dated(text: &str) -> Res<i64> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let read = text.strip_suffix(" UTC").or(text.strip_suffix(" GMT")).or(text.strip_suffix(" +0000"));
    let civil = read.and_then(|t| strtime::parse("%a, %d %b %Y %H:%M:%S", t).ok()?.to_datetime().ok());
    let at: Option<Timestamp> = civil.and_then(|t| TimeZone::UTC.to_timestamp(t).ok());
    Ok(at.ok_or_else(|| format!("{:?} is no date", readable(&text)))?.as_second())
}

impl Release {
    fn read(text: &str) -> Res<Self> {
        let signed = text
            .strip_prefix("-----BEGIN PGP SIGNED MESSAGE-----")
            .and_then(|t| t.split_once("\n\n")?.1.split_once("-----BEGIN PGP SIGNATURE-----"))
            .ok_or("it is not signed")?
            .0;
        let (mut r, mut part, mut date) = (Release::default(), "", None);
        for line in signed.lines() {
            if let Some(entry) = line.strip_prefix(' ') {
                let mut words = entry.split_whitespace();
                if part == "SHA256"
                    && let (Some(sum), Some(size), Some(path)) = (words.next(), words.next(), words.next())
                {
                    r.files.insert(path.to_string(), (sum.to_lowercase(), size.parse()?));
                }
                continue;
            }
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            part = name;
            match name {
                "Origin" => r.origin = value.trim().to_string(),
                "Date" => date = Some(dated(value)?),
                "Valid-Until" => r.until = Some(dated(value)?),
                "Acquire-By-Hash" => r.by_hash = value.trim() == "yes",
                _ => {}
            }
        }
        r.date = date.ok_or("it has no date")?;
        Ok(r)
    }

    /// The twin's apt cannot tell whether a list is old: its clock may be. Somebody between here and the archive could
    /// serve one from before the update that matters, signed and all.
    fn is_fresh(&self, now: i64) -> Res<()> {
        let from = || points::shown(self.date as f64);
        if self.date > now + AHEAD {
            return Err(
                format!("it is from {}, which is still to come: is this computer's clock right?", from()).into()
            );
        }
        if now - self.date > STALE || self.until.is_some_and(|until| until < now) {
            return Err(format!(
                "it is from {}, which is too long ago. Either nobody looks after the release any more, or something \
                 hands out an old list",
                from()
            )
            .into());
        }
        Ok(())
    }

    /// The list of a component for an architecture in the smallest form that every apt can read.
    fn list(&self, component: &str, arch: &str) -> Option<(String, &(String, u64))> {
        let named = |end: &&str| format!("{component}/binary-{arch}/Packages{end}");
        [".xz", ".gz", ""].iter().map(named).find_map(|path| self.files.get(&path).map(|f| (path, f)))
    }
}

pub(crate) fn sha256(file: &Path) -> Res<String> {
    let sum = ring::digest::digest(&ring::digest::SHA256, &std::fs::read(file)?);
    Ok(sum.as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// A file with this content, or none.
fn whole(file: &Path, sum: &str, what: &str) -> Res<()> {
    if sha256(file)? == sum {
        return Ok(());
    }
    std::fs::remove_file(file)?;
    Err(format!("{what} is not what the signed list says it is, so it is thrown away").into())
}

/// One archive's lists on this computer, and where they go in the twin.
struct Fetched {
    source: Source,
    release: Release,
    /// The signed list and the lists it names: the file here, and its path below the archive's address.
    files: Vec<(PathBuf, String)>,
    /// Which of the lists the machine reads there are.
    lists: Vec<(String, String)>,
}

/// Fetches an archive's signed list, and every list of it that the machine reads, when it is of one of these origins.
async fn lists_of(
    web: &Web,
    source: &Source,
    of: Option<&BTreeSet<String>>,
    no: usize,
    dir: &Path,
) -> Result<Fetched, Not> {
    let because = |e: Box<dyn std::error::Error + Send + Sync>| Not::Because(e.to_string());
    let below = format!("dists/{}", source.suite);
    let signed = dir.join(format!("s{no}-InRelease"));
    web.fetch(&format!("{}/{below}/InRelease", source.base), &signed, LISTS).await?;
    let text = std::fs::read(&signed).map_err(|e| Not::Because(e.to_string()))?;
    let release = Release::read(&String::from_utf8_lossy(&text)).map_err(because)?;
    if of.is_some_and(|of| !of.contains(&release.origin)) {
        return Err(Not::Kin);
    }
    let (mut files, mut lists) = (vec![(signed, format!("{below}/InRelease"))], Vec::new());
    for (n, (component, arch)) in source.lists.iter().enumerate() {
        // An archive need not have every component for every architecture.
        let Some((path, (sum, size))) = release.list(component, arch) else { continue };
        if *size > LIST {
            return Err(Not::Because(format!("the list {path} is larger than uchron takes")));
        }
        let file = dir.join(format!("s{no}-{n}"));
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let (first, second) = (format!("{folder}/by-hash/SHA256/{sum}"), path.clone());
        // By its name a list may already be the next one, when the archive is just being renewed.
        let got = match release.by_hash && plain(sum, "") {
            true => match web.fetch(&format!("{}/{below}/{first}", source.base), &file, *size).await {
                Err(Not::There) => web.fetch(&format!("{}/{below}/{second}", source.base), &file, *size).await,
                got => got,
            },
            false => web.fetch(&format!("{}/{below}/{second}", source.base), &file, *size).await,
        };
        got?;
        whole(&file, sum, &format!("the list {path}")).map_err(because)?;
        files.push((file, format!("{below}/{path}")));
        lists.push((component.clone(), arch.clone()));
    }
    Ok(Fetched { source: source.clone(), release, files, lists })
}

/// A line of apt's for something it would install.
#[derive(Clone, Debug, PartialEq)]
struct Goes {
    /// As apt calls it: with its architecture when that is not the machine's.
    name: String,
    old: Option<String>,
    new: String,
    arch: String,
}

impl Goes {
    /// `nginx [1.24.0-2ubuntu7.15] (1.24.0-2ubuntu7.18 Ubuntu:24.04/noble-security [amd64])`
    fn read(line: &str) -> Option<Self> {
        let (name, rest) = line.split_once(' ')?;
        let (old, rest) = match rest.strip_prefix('[') {
            Some(rest) => rest.split_once("] ").map(|(old, rest)| (Some(old.to_string()), rest))?,
            None => (None, rest),
        };
        let inner = rest.strip_prefix('(')?.split_once(')')?.0;
        let new = inner.split(' ').next()?.to_string();
        let arch = inner.rsplit_once('[')?.1.strip_suffix(']')?.to_string();
        let fine = plain(name, NAME) && plain(&new, NAME) && plain(&arch, "-");
        fine.then(|| Goes { name: name.to_string(), old, new, arch })
    }

    fn package(&self) -> &str {
        self.name.split(':').next().unwrap_or(&self.name)
    }
}

/// What the list says of one package.
type Entry = BTreeMap<String, String>;

/// What the twin's apt says is missing.
#[derive(Debug, Default)]
struct Missing {
    now: Vec<Goes>,
    /// Without the holds and pins of the machine.
    all: Vec<Goes>,
    /// What apt keeps back by itself, for something it needs is not to be had or would have to go.
    back: Vec<String>,
    held: BTreeSet<String>,
    /// Where each file is: the number of the archive, and the address below it, by the path that the list has.
    places: BTreeMap<String, (usize, String)>,
    entries: Vec<Entry>,
    /// The source of each installed package, and the version of that.
    had: BTreeMap<String, (String, String)>,
}

fn source_of(e: &Entry) -> (String, String) {
    let (package, version) = (e.get("Package").cloned(), e.get("Version").cloned());
    let source = e.get("Source").cloned().or(package).unwrap_or_default();
    match source.split_once(" (") {
        Some((name, version)) => (name.to_string(), version.trim_end_matches(')').to_string()),
        None => (source, version.unwrap_or_default()),
    }
}

/// `%7e` is `~`. Archives name files in one way, and apt asks for them in the other.
fn unescaped(path: &str) -> String {
    let (mut out, mut rest) = (String::new(), path);
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        let code = after.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok()).filter(u8::is_ascii);
        match code {
            Some(c) => (out.push(c as char), rest = &after[2..]).1,
            None => (out.push('%'), rest = after).1,
        }
    }
    out + rest
}

impl Missing {
    fn read(said: &[String]) -> Res<Self> {
        let mut m = Missing::default();
        let mut entry = Entry::new();
        let wrong = |line: &str| format!("apt in the twin said something uchron cannot read: {:?}", readable(line));
        for line in said {
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            match word {
                "now" => m.now.push(Goes::read(rest).ok_or_else(|| wrong(line))?),
                "all" => m.all.push(Goes::read(rest).ok_or_else(|| wrong(line))?),
                "back" if plain(rest, NAME) => m.back.push(rest.to_string()),
                "hold" => drop(m.held.insert(rest.to_string())),
                "uri" => {
                    let address = rest.trim_start_matches('\'').split('\'').next().unwrap_or_default();
                    let place = address.split_once("/repo/s").and_then(|(_, at)| at.split_once('/'));
                    let (no, path) = place.ok_or_else(|| wrong(line))?;
                    if !plain(path, "/.-_+~%:") || path.contains("..") {
                        return Err(wrong(line).into());
                    }
                    m.places.insert(unescaped(path), (no.parse()?, path.to_string()));
                }
                "had" => {
                    let words: Vec<&str> = rest.split(' ').collect();
                    if let [name, arch, _, source, version] = words[..] {
                        for name in [name.to_string(), format!("{}:{arch}", name.split(':').next().unwrap_or(name))] {
                            m.had.insert(name, (source.to_string(), version.to_string()));
                        }
                    }
                }
                "show" => match rest.split_once(": ") {
                    Some((name, value)) => _ = entry.insert(name.to_string(), value.to_string()),
                    None => m.entries.push(std::mem::take(&mut entry)),
                },
                _ => {}
            }
        }
        m.entries.push(entry);
        m.entries.retain(|e| !e.is_empty());
        Ok(m)
    }

    fn entry(&self, g: &Goes) -> Option<&Entry> {
        let is = |e: &&Entry| {
            let has = |field: &str, value: &str| e.get(field).is_some_and(|v| v == value);
            has("Package", g.package()) && has("Version", &g.new) && has("Architecture", &g.arch)
        };
        let mut same = self.entries.iter().filter(is);
        let first = same.next()?;
        // The same version may lie in two places. The one apt would fetch counts.
        let fetched = |e: &&Entry| e.get("Filename").is_some_and(|f| self.places.contains_key(f));
        Some([first].into_iter().chain(same).find(fetched).unwrap_or(first))
    }
}

/// virtax brings the kernel, so a machine's own is never run.
fn is_kernel(source: &str) -> bool {
    source == "linux" || source.starts_with("linux-")
}

/// A file of an update, and where to fetch it.
#[derive(Clone, Debug, PartialEq)]
struct File {
    name: String,
    sha256: String,
    size: u64,
    /// The number of its archive, and its address below that.
    place: (usize, String),
}

/// Everything that comes from one source package.
#[derive(Debug, Default, PartialEq)]
struct Update {
    from: Option<String>,
    to: String,
    /// As apt calls them.
    packages: Vec<String>,
    files: Vec<File>,
    advisories: Vec<String>,
    /// Whether a program that runs has something of it open.
    used: bool,
}

/// What is not among the updates: why, and whether the machine is or may be open for the want of it.
type Skipped = BTreeMap<String, (String, bool)>;

/// The updates by their source, those that were left out and why, and what is not on the machine yet but needed.
#[derive(Debug, Default)]
struct Sorted {
    updates: BTreeMap<String, Update>,
    skipped: Skipped,
    new: BTreeMap<String, (String, File)>,
}

fn file_of(m: &Missing, g: &Goes) -> Res<(String, String, File)> {
    let e = m.entry(g).ok_or_else(|| format!("the list has no entry for {} {}", g.name, g.new))?;
    let field = |name: &str| e.get(name).ok_or_else(|| format!("the list has no {name} for {}", g.name));
    let (path, sum) = (field("Filename")?, field("SHA256")?.to_lowercase());
    let place = m.places.get(path).ok_or_else(|| format!("apt names no address for {}", g.name))?.clone();
    let name = path.rsplit('/').next().unwrap_or_default().to_string();
    if !plain(&name, "+.-_~") || name.starts_with(['.', '-']) || !name.ends_with(".deb") || sum.len() != 64 {
        return Err(format!("the list has a file for {} that uchron does not take", g.name).into());
    }
    let (source, version) = source_of(e);
    if !plain(&source, NAME) || !plain(&version, NAME) {
        return Err(format!("the list has a source for {} that uchron does not take", g.name).into());
    }
    Ok((source, version, File { name, sha256: sum, size: field("Size")?.parse()?, place }))
}

/// Left out, and nothing on the machine is open for the want of it.
const KERNEL: &str = "virtax brings the kernel";
const HELD: &str = "somebody holds it back on the machine: apt-mark showhold";

fn sorted(m: &Missing) -> Res<Sorted> {
    let mut s = Sorted::default();
    for g in &m.now {
        let source = m.entry(g).map(source_of).ok_or_else(|| format!("the list has no entry for {}", g.name))?.0;
        if is_kernel(&source) {
            s.skipped.insert(source, (KERNEL.into(), false));
            continue;
        }
        let (source, version, file) = file_of(m, g)?;
        if g.old.is_none() {
            s.new.insert(g.name.clone(), (source, file));
            continue;
        }
        let from = m.had.get(&g.name).map(|(_, version)| version.clone()).or(g.old.clone());
        // Where a package counts otherwise than its source, dpkg may only know the version of the package.
        let from = from.map(|from| match (from.split_once(':'), version.contains(':')) {
            (Some((_, rest)), false) => rest.to_string(),
            _ => from,
        });
        let u = s.updates.entry(source).or_default();
        // An upgrade that was broken off leaves packages of one source in two versions. The older one counts.
        u.from = match (u.from.take(), from) {
            (Some(a), Some(b)) => Some(if versions(&a, &b).is_gt() { b } else { a }),
            (a, b) => a.or(b),
        };
        u.to = version;
        u.packages.push(g.name.clone());
        u.files.push(file);
    }
    let goes: BTreeSet<&str> = m.now.iter().map(|g| g.name.as_str()).collect();
    for g in m.all.iter().filter(|g| !goes.contains(g.name.as_str())) {
        let source = m.entry(g).map_or_else(|| g.name.clone(), |e| source_of(e).0);
        let why = match m.held.contains(&g.name) {
            _ if is_kernel(&source) => KERNEL,
            true => HELD,
            false => "a pin of the machine keeps it back, or it goes with something that is held back",
        };
        // A hold says more than what follows from it.
        if m.held.contains(&g.name) || !s.skipped.contains_key(&source) {
            s.skipped.insert(source, (why.into(), why != KERNEL));
        }
    }
    for name in &m.back {
        let source = m.had.get(name).map_or(name, |(source, _)| source).clone();
        let why = match m.held.contains(name) {
            true => HELD,
            false => "apt keeps it back: what it needs is not to be had, or something would have to go",
        };
        let (why, open) = if is_kernel(&source) { (KERNEL, false) } else { (why, true) };
        s.skipped.entry(source).or_insert_with(|| (why.into(), open));
    }
    Ok(s)
}

/// Compares two versions the way dpkg does.
fn versions(a: &str, b: &str) -> Ordering {
    fn split(v: &str) -> (u64, &str, &str) {
        let (epoch, rest) = v.split_once(':').unwrap_or(("0", v));
        let (upstream, revision) = rest.rsplit_once('-').unwrap_or((rest, ""));
        (epoch.parse().unwrap_or(0), upstream, revision)
    }
    // A tilde comes before the end, letters come before everything else.
    let weight = |c: Option<char>| match c {
        Some('~') => -1,
        None => 0,
        Some(c) if c.is_ascii_digit() => 0,
        Some(c) if c.is_ascii_alphabetic() => c as i32,
        Some(c) => c as i32 + 256,
    };
    let part = |mut a: &str, mut b: &str| {
        while !a.is_empty() || !b.is_empty() {
            let word = |s: &str| s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len());
            let (x, y) = (a.split_at(word(a)), b.split_at(word(b)));
            for i in 0..x.0.len().max(y.0.len()) {
                match weight(x.0.chars().nth(i)).cmp(&weight(y.0.chars().nth(i))) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            let number = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            let (x, y) = (x.1.split_at(number(x.1)), y.1.split_at(number(y.1)));
            let (n, m) = (x.0.trim_start_matches('0'), y.0.trim_start_matches('0'));
            match n.len().cmp(&m.len()).then(n.cmp(m)) {
                Ordering::Equal => (a, b) = (x.1, y.1),
                other => return other,
            }
        }
        Ordering::Equal
    };
    let (a, b) = (split(a), split(b));
    a.0.cmp(&b.0).then_with(|| part(a.1, b.1)).then_with(|| part(a.2, b.2))
}

/// The number of Canonical's notice that a line begins, and what a line says was repaired: the source and the version.
fn notice(line: &str) -> Option<&str> {
    let id = line.trim().strip_prefix("<title>")?.split_once(" -- ")?.0;
    (id.starts_with("USN-") && plain(id, "-")).then_some(id)
}

fn repaired(line: &str) -> Option<(&str, &str)> {
    let comment = line.split_once("comment=\"")?.1;
    let (source, rest) = comment.split_once(" source package in ")?;
    Some((source, rest.split_once("(note: '")?.1.split_once('\'')?.0))
}

/// Which notices are about these updates: those that repaired something after the version that is there, and not after
/// the one that comes. They are only good to know, so nothing fails without them.
async fn advisories(
    web: &Web,
    codename: &str,
    updates: &mut BTreeMap<String, Update>,
    dir: &Path,
) -> Result<(), String> {
    let (file, url) = (dir.join("notices.bz2"), NOTICES.replace("CODENAME", codename));
    web.fetch(&url, &file, LISTS).await.map_err(|not| not.told("Canonical's list of them"))?;
    let mut unpacked = Command::new("bzip2")
        .args(["-dc", "--"])
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("bzip2 is needed to read them: {e}"))?;
    let out = unpacked.stdout.take().ok_or("bzip2 says nothing")?;
    let (mut lines, mut of, mut found) = (BufReader::new(out).lines(), String::new(), BTreeMap::new());
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        if let Some(id) = notice(&line) {
            of = id.to_string();
        } else if let Some((source, version)) = repaired(&line)
            && let Some(u) = updates.get(source)
            && u.from.as_ref().is_some_and(|from| versions(version, from).is_gt())
            && versions(version, &u.to).is_le()
        {
            found.entry(source.to_string()).or_insert_with(BTreeSet::new).insert(of.clone());
        }
    }
    if !unpacked.wait().await.is_ok_and(|done| done.success()) {
        return Err("Canonical's list of them is damaged".into());
    }
    for (source, ids) in found {
        updates.entry(source).or_default().advisories = ids.into_iter().collect();
    }
    Ok(())
}

/// A twin of the newest point, on the other end of the control socket.
struct Bench {
    line: Line,
    brief: Value,
}

impl Bench {
    async fn open(ask: &Ask<'_>, first: bool, dir: &Path, tell: Tell<'_>) -> Res<Self> {
        let mut line = Line::open(ask.socket).await?;
        let brief = line.ask(&format!("bench {}", json!({"in": ask.inside, "first": first})), tell).await?;
        if let Some(e) = brief["error"].as_str() {
            return Err(e.into());
        }
        let (mut bench, script) = (Bench { line, brief }, dir.join(SCRIPT.0));
        std::fs::write(&script, SCRIPT.1)?;
        bench.put(&[&script]).await?;
        Ok(bench)
    }

    async fn put(&mut self, files: &[&PathBuf]) -> Res<()> {
        for file in files {
            let done = self.line.ask(&format!("put {}", json!([file])), |_| ()).await?;
            if let Some(e) = done["error"].as_str() {
                return Err(e.into());
            }
        }
        Ok(())
    }

    /// What the script says, and behind it how many lines that are. Of a long answer the middle is lost on the way, and
    /// what stood there would seem not to be missing.
    async fn ask(&mut self, what: &str) -> Res<Vec<String>> {
        let run = format!("sh {} {what} >out 2>aside", SCRIPT.0);
        let look = format!("{run} && cat out && echo end $(wc -l <out) || {{ code=$?; cat out aside; exit $code; }}");
        let done = self.line.ask(&format!("look {}", json!([look])), |_| ()).await?;
        let said = done["said"].as_str().or(done["error"].as_str()).unwrap_or_default();
        let mut lines: Vec<String> = said.lines().map(str::to_string).collect();
        let end = lines.pop().and_then(|l| l.strip_prefix("end ")?.trim().parse::<usize>().ok());
        if done["exit"] != 0 || end != Some(lines.len()) {
            let mut last: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).rev().take(6).collect();
            last.reverse();
            return Err(
                format!("apt in the twin could not tell what is missing: {}", readable(&last.join("\n"))).into()
            );
        }
        Ok(lines)
    }

    /// Does the work, ends the bench whatever came of it, and waits until the twin is gone: only then can somebody
    /// undo a swap, or patch.
    async fn until_done<T>(mut self, work: impl AsyncFnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let came = work(&mut self).await;
        let ended = self.line.ask("done", |_| ()).await;
        let came = came?; // what went wrong with the work says more than what went wrong with the end
        ended?;
        Ok(came)
    }
}

/// A folder on the way to being whole. When something goes wrong nothing of it stays.
struct Half(PathBuf);

impl Half {
    fn of(into: &Path) -> Res<Self> {
        if std::fs::read_dir(into).is_ok_and(|mut there| there.next().is_some()) {
            return Err(format!("{} is not empty: give a folder that is not there yet", into.display()).into());
        }
        let name = into.file_name().and_then(|n| n.to_str()).ok_or("--into needs the name of a folder")?;
        let beside = match into.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(parent) => std::fs::canonicalize(parent).map_err(|e| format!("{}: {e}", parent.display()))?,
            None => std::env::current_dir()?,
        };
        let half = beside.join(format!(".{name}.half-{}", std::process::id()));
        // What a server lacks is a map of how to get into it, so nobody else may read it.
        std::fs::DirBuilder::new().mode(0o700).create(&half).map_err(|e| format!("{}: {e}", half.display()))?;
        Ok(Half(half))
    }

    fn whole(self, into: &Path) -> Res<()> {
        std::fs::rename(&self.0, into).map_err(|e| format!("{}: {e}", into.display()).into())
    }
}

impl Drop for Half {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // it is not there any more when it became whole
    }
}

/// What apt in the twin says is missing, and how many more there are that close no hole, when that can be told.
async fn count(
    bench: &mut Bench,
    lists: &Lists,
    machine: &Machine,
    dir: &Path,
    tell: Tell<'_>,
) -> Res<(Sorted, Option<usize>)> {
    let files = carry(lists, machine, dir)?;
    bench.put(&files.iter().collect::<Vec<_>>()).await?;
    tell("apt in the twin checks the signatures, and counts");
    let missing = Missing::read(&bench.ask("count").await?)?;
    let mut found = sorted(&missing)?;
    with_new(bench, &mut found).await?;
    let mut packages: Vec<&String> = found.updates.values().flat_map(|u| &u.packages).collect();
    packages.sort();
    if !packages.is_empty() {
        let names = packages.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(" ");
        let open: BTreeSet<String> = told(&bench.ask(&format!("open {names}")).await?, "open").collect();
        found.updates.values_mut().for_each(|u| u.used = u.packages.iter().any(|p| open.contains(p)));
    }
    if lists.ordinary.is_empty() {
        return Ok((found, None));
    }
    // How many more there are that close no hole is only good to know.
    let missed: BTreeSet<&String> = missing.all.iter().map(|g| &g.name).chain(&missing.back).collect();
    let said = bench.ask("ordinary").await.ok();
    Ok((found, said.map(|said| told(&said, "other").filter(|o| !missed.contains(o)).count())))
}

/// Fills a folder with the security updates that the machine lacks and an `updates.json` that tells what they are, and
/// gives what stands in there.
pub async fn gather(ask: &Ask<'_>, tell: Tell<'_>) -> Res<Value> {
    gather_from(&Web::default(), ask, Timestamp::now().as_second(), tell).await
}

async fn gather_from(web: &Web, ask: &Ask<'_>, now: i64, tell: Tell<'_>) -> Res<Value> {
    Web::is_there().await?;
    let half = Half::of(ask.into)?;
    let dir = half.0.join("lists");
    std::fs::create_dir(&dir)?;

    // Fetching takes a while, and while there is a bench nobody can undo a swap. So there are two, a short one each. The
    // first is of the first point: whoever broke in since could have this computer ask an archive of their own, and what
    // comes from there would go into a past that they had not touched.
    let bench = Bench::open(ask, true, &dir, tell).await?;
    let since = bench.brief["at"].as_f64().map(points::shown).unwrap_or_default();
    let machine = bench.until_done(async |bench| Machine::read(&bench.ask("ask").await?)).await?;
    let mut lists = fetch_lists(web, &machine, &dir, now, tell).await?;

    let bench = Bench::open(ask, false, &dir, tell).await?;
    let asked = format!(
        "machine {}, point {} from {}",
        bench.brief["machine"].as_str().unwrap_or("?"),
        bench.brief["point"].as_str().unwrap_or("?"),
        bench.brief["at"].as_f64().map(points::shown).unwrap_or_default()
    );
    let work = async |bench: &mut Bench| {
        let today = Machine::read(&bench.ask("ask").await?)?;
        let used: Vec<&Source> = lists.security.iter().map(|f| &f.source).collect();
        if let Some(what) = today.changed(&machine, &used) {
            return Err(format!(
                "where this machine gets its security updates is not what it was on {since}: {}. Whoever broke in could have \
                 done that, so nothing is taken from there, and nobody can tell what is missing. If it was you, get the \
                 updates yourself and give their folder with --updates",
                readable(&what)
            )
            .into());
        }
        let more = today.sources.iter().filter(|s| !machine.sources.iter().any(|old| old.base == s.base));
        let more: BTreeSet<String> = more.map(|s| readable(&s.base)).collect();
        Ok((count(bench, &lists, &machine, &dir, tell).await?, more))
    };
    let ((mut found, others), more) = bench.until_done(work).await?;
    for base in more {
        let why = (format!("the machine did not ask it yet on {since}, and it was not looked into"), false);
        lists.skipped.insert(base, why);
    }

    fetch_updates(web, &lists, &found, &half.0, tell).await?;
    if machine.system == "ubuntu"
        && !found.updates.is_empty()
        && plain(&machine.codename, "")
        && let Err(why) = advisories(web, &machine.codename, &mut found.updates, &dir).await
    {
        tell(&format!("the numbers of the security notices are left out: {why}"));
    }
    let mut skipped = found.skipped;
    skipped.extend(lists.skipped);
    let written = json!({
        "listed": Timestamp::from_second(lists.date)?.to_string(),
        "asked": asked,
        "from": lists.security.iter().map(|f| format!("{} {}", f.source.base, f.source.suite)).collect::<Vec<_>>(),
        "from_since": since,
        "updates": found.updates.iter().map(|(source, u)| written(source, u)).collect::<Vec<_>>(),
        "skipped": skipped.iter().map(|(source, (why, open))| json!({"source": source, "why": why, "open": open})).collect::<Vec<_>>(),
        "others": others,
    });
    std::fs::remove_dir_all(&dir)?;
    let mut file = std::fs::OpenOptions::new();
    let mut file = file.write(true).create_new(true).mode(0o600).open(half.0.join("updates.json"))?;
    std::io::Write::write_all(&mut file, format!("{written:#}\n").as_bytes())?;
    half.whole(ask.into)?;
    Ok(written)
}

fn written(source: &str, u: &Update) -> Value {
    let files: Vec<Value> = u.files.iter().map(|f| json!({"name": f.name, "sha256": f.sha256})).collect();
    let mut v = json!({"source": source, "from": u.from, "to": u.to, "advisories": u.advisories, "files": files});
    if !u.used {
        v["note"] = json!(UNUSED);
    }
    v
}

/// The second words of the lines that begin with this one.
fn told<'a>(said: &'a [String], word: &'a str) -> impl Iterator<Item = String> + 'a {
    said.iter().filter_map(move |line| Some(line.strip_prefix(word)?.strip_prefix(' ')?.to_string()))
}

/// The lists of every archive that is needed.
struct Lists {
    /// Those with security updates, and what they build on.
    security: Vec<Fetched>,
    /// The ordinary updates.
    ordinary: Vec<Fetched>,
    /// Archives that were not looked into.
    skipped: Skipped,
    /// The oldest of the security lists.
    date: i64,
}

impl Lists {
    /// By its number, which names its folder in the twin.
    fn base(&self, no: usize) -> Option<&str> {
        self.security.iter().chain(&self.ordinary).nth(no).map(|f| f.source.base.as_str())
    }
}

async fn fetch_lists(web: &Web, machine: &Machine, dir: &Path, now: i64, tell: Tell<'_>) -> Res<Lists> {
    let mut skipped = Skipped::new();
    for suite in &machine.private {
        let why = ("its address holds a password".to_string(), closes_holes(suite));
        skipped.insert(format!("a private archive ({suite})"), why);
    }
    for suite in &machine.odd {
        let why = ("its address is none of the web".to_string(), closes_holes(suite));
        skipped.insert(format!("an archive ({suite})"), why);
    }
    let ours: Vec<&Source> = machine.sources.iter().filter(|s| stem(s).is_some()).collect();
    let nobody = "so nobody can tell what is missing";
    if ours.is_empty() {
        let none = "the machine asks no archive for security updates that uchron can ask as well";
        let but = skipped.keys().cloned().collect::<Vec<_>>().join(", ");
        return Err(match but.is_empty() {
            true => format!("{none}, {nobody}"),
            false => format!("{none}, only {but}, {nobody}"),
        }
        .into());
    }
    let stems: BTreeSet<&str> = ours.iter().filter_map(|s| stem(s)).collect();
    let (mut bases, mut usual, mut elsewhere) = (Vec::new(), Vec::new(), BTreeSet::new());
    for s in machine.sources.iter().filter(|s| stem(s).is_none()) {
        match s.suite.strip_suffix("-updates") {
            _ if stems.contains(s.suite.as_str()) => bases.push(s),
            Some(stem) if stems.contains(stem) => usual.push(s),
            _ if stems.iter().any(|stem| s.suite.starts_with(&format!("{stem}-"))) => {} // backports, proposed
            _ => drop(elsewhere.insert(&s.base)),
        }
    }
    tell("fetching the signed lists of the archives");
    let mut lists = Lists { security: Vec::new(), ordinary: Vec::new(), skipped, date: 0 };
    let what = |s: &Source| format!("the list {} of {}", s.suite, host(&s.base).unwrap_or("nobody"));
    let (mut date, mut origins) = (None::<i64>, BTreeSet::new());
    let got = join_all(ours.iter().enumerate().map(|(no, s)| lists_of(web, s, None, no, dir))).await;
    for (s, got) in ours.iter().zip(got) {
        match got {
            Ok(f) => {
                let is_fresh = f.release.is_fresh(now);
                is_fresh.map_err(|e| format!("{} cannot be used: {e}, {nobody}", what(s)))?;
                if f.lists.is_empty() {
                    return Err(format!("{} has nothing for this machine, {nobody}", what(s)).into());
                }
                date = Some(date.map_or(f.release.date, |d| d.min(f.release.date)));
                origins.insert(f.release.origin.clone());
                lists.security.push(f);
            }
            Err(Not::Ours) => {
                let why = ("it asks for a password".to_string(), true);
                lists.skipped.insert(format!("a private archive ({})", s.suite), why);
            }
            Err(not) => return Err(format!("{}, {nobody}", not.told(&what(s))).into()),
        }
    }
    // Anybody may call a release `noble`. What the security updates build on comes from the same hands as they do, and
    // an archive of somebody else's may be gone without anything being unknown.
    let others: Vec<&Source> = bases.iter().chain(&usual).copied().collect();
    let first = ours.len();
    let all = others.iter().enumerate().map(|(no, s)| lists_of(web, s, Some(&origins), first + no, dir));
    let (mut built_on, mut failed) = (false, None);
    for ((no, s), got) in others.iter().enumerate().zip(join_all(all).await) {
        match got {
            Ok(f) if no < bases.len() => {
                built_on = true;
                lists.security.push(f);
            }
            Ok(f) => lists.ordinary.push(f),
            Err(Not::Kin) => drop(elsewhere.insert(&s.base)),
            Err(not) if no < bases.len() => {
                elsewhere.insert(&s.base);
                failed = Some(not.told(&what(s)));
            }
            Err(_) => {} // they are only counted
        }
    }
    if let Some(why) = failed.filter(|_| !built_on) {
        return Err(format!("{why}, {nobody}").into());
    }
    if !elsewhere.is_empty() {
        let source = match elsewhere.len() {
            1 => "an archive of somebody else's".to_string(),
            n => format!("{n} archives of others"),
        };
        // That is so every night, and on many a machine. It is told, and is no news.
        lists.skipped.insert(source, ("it is not known which updates there close a hole".to_string(), false));
    }
    lists.date = date.ok_or_else(|| format!("every archive with security updates asks for a password, {nobody}"))?;
    Ok(lists)
}

/// The files to carry into the twin, with one that says where each belongs, and the sources that apt reads there.
fn carry(lists: &Lists, machine: &Machine, dir: &Path) -> Res<Vec<PathBuf>> {
    let (mut files, mut places, mut sources) = (Vec::new(), String::new(), [String::new(), String::new()]);
    for (no, f) in lists.security.iter().chain(&lists.ordinary).enumerate() {
        for (file, path) in &f.files {
            let name = file.file_name().and_then(|n| n.to_str()).ok_or("a list has no name")?;
            places.push_str(&format!("{name} s{no}/{path}\n"));
            files.push(file.clone());
        }
        let key = machine.key(&f.source.base, &f.source.suite)?;
        for (component, arch) in &f.lists {
            let line = format!("deb [arch={arch}{key}] file:HERE/repo/s{no} {} {component}\n", f.source.suite);
            if no < lists.security.len() {
                sources[0].push_str(&line);
            }
            sources[1].push_str(&line);
        }
    }
    for (name, text) in [("places", &places), ("security.list", &sources[0]), ("ordinary.list", &sources[1])] {
        std::fs::write(dir.join(name), text)?;
        files.push(dir.join(name));
    }
    Ok(files)
}

/// What an update needs that is not on the machine goes with every update that needs it.
async fn with_new(bench: &mut Bench, found: &mut Sorted) -> Res<()> {
    let mut left: BTreeSet<String> = found.new.keys().cloned().collect();
    if left.is_empty() {
        return Ok(());
    }
    for u in found.updates.values_mut() {
        for name in told(&bench.ask(&format!("with {}", u.packages.join(" "))).await?, "with") {
            if let Some((_, file)) = found.new.get(&name) {
                u.files.push(file.clone());
                left.remove(&name);
            }
        }
    }
    match left.is_empty() {
        true => Ok(()),
        false => Err(format!("apt would put in {left:?}, and nobody can tell what for").into()),
    }
}

async fn fetch_updates(web: &Web, lists: &Lists, found: &Sorted, to: &Path, tell: Tell<'_>) -> Res<()> {
    let files: BTreeMap<&str, &File> =
        found.updates.values().flat_map(|u| &u.files).map(|f| (f.name.as_str(), f)).collect();
    if files.is_empty() {
        return Ok(());
    }
    let size: u64 = files.values().map(|f| f.size).sum();
    tell(&format!("fetching {} files, {:.1} MB", files.len(), size as f64 / 1e6));
    let files: Vec<&File> = files.into_values().collect();
    for some in files.chunks(ABREAST) {
        let got = join_all(some.iter().map(|f| async {
            let (no, path) = &f.place;
            let base = lists.base(*no).ok_or("apt names an archive that uchron did not give it")?;
            let file = to.join(&f.name);
            web.fetch(&format!("{base}/{path}"), &file, f.size).await.map_err(|not| not.told(&f.name))?;
            whole(&file, &f.sha256, &f.name)
        }));
        got.await.into_iter().collect::<Res<Vec<()>>>()?;
    }
    Ok(())
}

/// What a person is told of an `updates.json`.
pub fn text(v: &Value, into: &Path) -> String {
    let word = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let all = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let (updates, skipped) = (all("updates"), all("skipped"));
    let listed = v["listed"].as_str().and_then(|t| t.parse::<Timestamp>().ok()).map(|t| t.as_second() as f64);
    let by = format!("by the list of {}", listed.map_or("?".into(), points::shown));
    let mut out = match updates.len() {
        0 if skipped.is_empty() => format!("no security update is missing, {by} ({})\n", word(&v["asked"])),
        0 => format!("no security update is missing but what is named below, {by} ({})\n", word(&v["asked"])),
        1 => format!("1 security update is missing, {by} ({}):\n", word(&v["asked"])),
        n => format!("{n} security updates are missing, {by} ({}):\n", word(&v["asked"])),
    };
    for u in &updates {
        let (from, to) = (word(&u["from"]), word(&u["to"]));
        let ids: Vec<&str> = u["advisories"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let mark = if u["note"].is_string() { " *" } else { "" };
        out.push_str(format!("  {} {from} -> {to}{mark}  {}", word(&u["source"]), ids.join(" ")).trim_end());
        out.push('\n');
    }
    if updates.iter().any(|u| u["note"].is_string()) {
        out.push_str(&format!("  * {UNUSED}\n"));
    }
    if !skipped.is_empty() {
        out.push_str("Left out:\n");
        skipped.iter().for_each(|s| out.push_str(&format!("  {}: {}\n", word(&s["source"]), word(&s["why"]))));
    }
    let from: Vec<String> = all("from").iter().map(word).collect();
    if !from.is_empty() {
        out.push_str(&format!(
            "Asked: {}, as the machine does since {} or longer.\n",
            from.join(", "),
            word(&v["from_since"])
        ));
    }
    if let Some(n) = v["others"].as_u64().filter(|n| *n > 0) {
        out.push_str(&format!("{n} packages have ordinary updates, which are not looked at.\n"));
    }
    out.push_str(&format!(
        "The files are in {}. Keep it to yourself: it tells what this server is open to.",
        into.display()
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, Ordering::SeqCst},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, UnixListener},
    };

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(|l| l.trim_start().to_string()).filter(|l| !l.is_empty()).collect()
    }

    /// What a machine says of itself: Ubuntu's own archive, one with a password, one that is a mere folder, and one of
    /// somebody else's.
    const MACHINE: &str = "
        system ubuntu noble
        from http://archive.test/ubuntu/dists/noble-backports/InRelease
        from http://archive.test/ubuntu/dists/noble-backports/main/binary-amd64/Packages.gz
        from http://archive.test/ubuntu/dists/noble-security/InRelease
        from http://archive.test/ubuntu/dists/noble-security/main/binary-all/Packages.gz
        from http://archive.test/ubuntu/dists/noble-security/main/binary-amd64/Packages.gz
        from http://archive.test/ubuntu/dists/noble-security/universe/binary-amd64/Packages.gz
        from http://archive.test/ubuntu/dists/noble-updates/InRelease
        from http://archive.test/ubuntu/dists/noble-updates/main/binary-amd64/Packages.gz
        from http://archive.test/ubuntu/dists/noble/InRelease
        from http://archive.test/ubuntu/dists/noble/main/binary-amd64/Packages.gz
        from http://flat.test/debs/./InRelease
        from http://php.test/apt/dists/noble/InRelease
        from http://php.test/apt/dists/noble/main/binary-amd64/Packages.gz
        from mirror+file:/etc/apt/mirrors/dists/noble-security/InRelease
        private noble-apps-security
        key http://archive.test/ubuntu/ noble-security /usr/share/keyrings/ubuntu-archive-keyring.gpg
        key http://archive.test/ubuntu/ noble /usr/share/keyrings/ubuntu-archive-keyring.gpg
        key http://php.test/apt noble /x.gpg";

    #[test]
    fn a_machine_tells_which_archives_it_asks() {
        let m = Machine::read(&lines(MACHINE)).unwrap();
        let of = |suite: &str| m.sources.iter().filter(|s| s.suite == suite).collect::<Vec<_>>();
        let list = |c: &str| (c.to_string(), "amd64".to_string());
        assert_eq!(of("noble-security")[0].lists, BTreeSet::from([list("main"), list("universe")]));
        assert_eq!(of("noble").len(), 2, "two archives may call a release alike");
        assert_eq!(m.sources.len(), 5, "a folder without releases is none: {:?}", m.sources);
        assert_eq!((m.private, m.odd), (vec!["noble-apps-security".to_string()], vec!["noble-security".to_string()]));
        assert_eq!((m.system.as_str(), m.codename.as_str()), ("ubuntu", "noble"));
    }

    #[test]
    fn what_a_machine_says_does_not_become_an_address_or_a_command() {
        for from in ["file:///etc", "http://a.test/$(reboot)", "http://a.test/x y", "ftp://a.test"] {
            let said = format!(
                "from {from}/dists/noble-security/InRelease\nfrom {from}/dists/noble-security/main/binary-amd64/Packages.gz"
            );
            assert!(Machine::read(&lines(&said)).unwrap().sources.is_empty(), "{from}");
        }
        let key = |key: &str| {
            let said = lines(&format!("key http://a.test/x/ noble-security {key}"));
            Machine::read(&said).unwrap().key("http://a.test/x", "noble-security")
        };
        assert_eq!(key("/a.gpg").unwrap(), " signed-by=/a.gpg");
        assert!(key("inside").is_err() && key("/a.gpg] trusted=yes").is_err());
        assert_eq!(
            Machine::default().key("http://a.test/x", "noble-security").unwrap(),
            "",
            "then apt goes by the keys it trusts for all"
        );
        for line in [
            "now nginx [1] (2;reboot X [amd64])",
            "now $(reboot) [1] (2 X [amd64])",
            "uri 'file:/w/repo/s0/../../x.deb' x 1",
        ] {
            assert!(Missing::read(&lines(line)).is_err(), "{line}");
        }
        assert_eq!(readable("at https://me:secret@a.test/x\u{1b}[2J\n"), "at https://…@a.test/x[2J\n");
    }

    /// The script itself, with an apt that only names addresses, on sources written in every way there is.
    #[test]
    fn a_password_never_leaves_the_twin_and_every_source_keeps_its_own_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("uchron-ask-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("etc/apt/sources.list.d")).unwrap();
        std::fs::create_dir_all(dir.join("etc/apt/trusted.gpg.d")).unwrap();
        let there = dir.join("two.gpg");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write("missing.sh", SCRIPT.1);
        write("etc/os-release", "ID=ubuntu\nVERSION_CODENAME=noble\n");
        write(
            "etc/apt/sources.list",
            "# deb [signed-by=/no.gpg] http://no.test/x noble main\n\
             deb [arch=amd64 signed-by=/p.gpg] https://me:secret@p.test/x noble-security main\n\
             deb [signed-by=/one.gpg arch=amd64]   http://one.test/x   noble main\ndeb http://bare.test/x noble main\n",
        );
        write(
            "etc/apt/sources.list.d/two.sources",
            &"Types: deb\nURIs: http://two.test/x https://me:secret@q.test/x\nSuites: noble noble-security\nSigned-By: THERE\n\n\
             # by hand\nTypes: deb\nURIs: http://three.test/x\nSuites: noble\nSigned-By:\n -----BEGIN PGP PUBLIC KEY BLOCK-----\n .\n abc\n"
                .replace("THERE", there.to_str().unwrap()),
        );
        write("two.gpg", "a\n");
        write("etc/apt/trusted.gpg.d/all.gpg", "b\n");
        let names = "'https://me:secret@p.test/x/dists/noble-security/InRelease' a 0\n\
                     'https://me:secret@p.test/x/dists/noble-security/main/binary-amd64/Packages.gz' b 0\n\
                     'https://me:secret@q.test/flat/InRelease' b 0\n'http://one.test/x/dists/noble/InRelease' c 0\n";
        write("bin/apt-get", &format!("#!/bin/sh\ncat <<'E'\n{names}E\n"));
        write("bin/dpkg-query", "#!/bin/sh\n");
        for tool in ["bin/apt-get", "bin/dpkg-query"] {
            std::fs::set_permissions(dir.join(tool), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:{}", dir.join("bin").display(), std::env::var("PATH").unwrap());
        let run = |what: &[&str]| {
            let mut sh = std::process::Command::new("sh");
            sh.arg("missing.sh").args(what).current_dir(&dir).env("ETC", dir.join("etc")).env("PATH", &path);
            sh.output().unwrap()
        };
        let said = String::from_utf8(run(&["ask"]).stdout).unwrap();
        assert!(run(&["open", "unused"]).status.success(), "that nothing uses a package is no failure");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!said.contains("secret") && !said.contains("me:"), "{said}");
        let sums: Vec<&str> = said.lines().filter(|l| l.starts_with("sum ")).collect();
        let two = format!(
            "sum only {} {}",
            "87428fc522803d31065e7bce3cf03fe475096631e5e07bbd7a0fde60c4cf25c7",
            there.display()
        );
        assert!(
            sums.len() == 2 && sums[0].starts_with("sum all ") && sums[0].ends_with("/apt/trusted.gpg.d/all.gpg"),
            "{sums:?}"
        );
        assert_eq!(sums[1], two);
        let mut keys: Vec<&str> = said.lines().filter(|l| l.starts_with("key ")).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "key http://one.test/x noble /one.gpg",
                "key http://three.test/x noble inside",
                &format!("key http://two.test/x noble {}", there.display()),
                &format!("key http://two.test/x noble-security {}", there.display())
            ]
        );
        let rest: Vec<&str> = said.lines().filter(|l| !l.starts_with("key ") && !l.starts_with("sum ")).collect();
        let private = ["private noble-security", "private"];
        assert_eq!(
            rest,
            ["system ubuntu noble", "from http://one.test/x/dists/noble/InRelease", private[0], private[1]]
        );
    }

    #[test]
    fn security_updates_have_suites_of_their_own() {
        let stem = |base: &str, suite: &str| {
            let s = Source { base: base.into(), suite: suite.into(), lists: BTreeSet::new() };
            super::stem(&s).map(str::to_string)
        };
        assert_eq!(stem("http://security.ubuntu.com/ubuntu", "noble-security").as_deref(), Some("noble"));
        assert_eq!(stem("http://deb.debian.org/debian-security", "bookworm-security").as_deref(), Some("bookworm"));
        assert_eq!(stem("http://security.debian.org", "buster/updates").as_deref(), Some("buster"));
        for other in ["noble", "noble-updates", "noble-backports", "stable"] {
            assert_eq!(stem("http://archive.ubuntu.com/ubuntu", other), None);
        }
    }

    const NOW: i64 = 1_798_357_482; // 27 December 2026, 07:44:42 UTC

    fn release(date: &str, files: &str) -> String {
        format!(
            "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\nOrigin: Ubuntu\nSuite: noble-security\nDate: {date}\nMD5Sum:\n 00 3 main/x\n\
             SHA256:\n{files}-----BEGIN PGP SIGNATURE-----\n\nabc\n-----END PGP SIGNATURE-----\n"
        )
    }

    #[test]
    fn a_list_that_is_old_or_from_the_future_or_unsigned_is_none() {
        let at = |date: &str| Release::read(&release(date, "")).unwrap();
        assert_eq!(at("Sun, 27 Dec 2026  7:44:42 UTC").date, NOW);
        assert!(at("Sun, 27 Dec 2026  7:44:42 UTC").is_fresh(NOW + 3600).is_ok());
        assert!(at("Mon, 14 Dec 2026 07:44:42 UTC").is_fresh(NOW).is_ok(), "nothing came for a while");
        for (old, why) in
            [("Sat, 05 Sep 2026 00:00:00 UTC", "too long ago"), ("Tue, 29 Dec 2026 12:00:00 UTC", "still to come")]
        {
            let e = at(old).is_fresh(NOW).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        let until = release("Sun, 27 Dec 2026 07:00:00 UTC\nValid-Until: Sun, 27 Dec 2026 07:30:00 UTC", "");
        assert!(Release::read(&until).unwrap().is_fresh(NOW).is_err(), "the archive says itself until when it is good");
        let signed = release("Sun, 27 Dec 2026 07:44:42 UTC", "");
        for bad in
            ["", "Date: Sun, 27 Dec 2026 07:44:42 UTC\n", &format!("Date: x\n{signed}"), &release("yesterday", "")]
        {
            assert!(Release::read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn versions_are_compared_as_dpkg_does() {
        for (older, newer) in [
            ("1.24.0-2ubuntu7.15", "1.24.0-2ubuntu7.18"),
            ("1.24.0-2ubuntu7.9", "1.24.0-2ubuntu7.15"),
            ("9.9-1", "1:1.0-1"),
            ("1.0~rc1-1", "1.0-1"),
            ("2.39.3-9ubuntu6", "2.39.3-9ubuntu6.7"),
            ("1.3.0-2build2", "1.3.0-2ubuntu0.1"),
            ("14.2.0-4ubuntu2~24.04.1", "14.2.0-4ubuntu2"),
            ("1.0a", "1.0+"),
            ("2.9.14+dfsg-1.3ubuntu3.8", "2.9.14+dfsg-1.3ubuntu3.10"),
        ] {
            assert_eq!(
                (versions(older, newer), versions(newer, older)),
                (Ordering::Less, Ordering::Greater),
                "{older}"
            );
        }
        assert!(versions("1.0-01", "1.0-1").is_eq() && versions("0:1.0-1", "1.0-1").is_eq());
    }

    /// An entry of the list, as the script passes it on.
    fn entry(package: &str, version: &str, source: &str, sum: &str, size: usize) -> String {
        let file = version.split_once(':').map_or(version, |(_, v)| v);
        format!(
            "uri 'file:/root/uchron-bench/repo/s0/pool/{package}_{file}_amd64.deb' x {size} MD5Sum:00\nshow Package: {package}\n\
             show Source: {source}\nshow Architecture: amd64\nshow Version: {version}\nshow Filename: pool/{package}_{file}_amd64.deb\n\
             show Size: {size}\nshow SHA256: {sum}\nshow\n"
        )
    }

    #[test]
    fn updates_go_by_their_source_and_what_stays_out_is_named() {
        let sum = "a".repeat(64);
        let goes = |name: &str, new: &str| format!("{name} [1:1.0-1] ({new} Ubuntu:24.04/noble-security [amd64]) []\n");
        let new = "libnew (2.0-1 Ubuntu:24.04/noble-security [amd64])\n";
        let now =
            [goes("nginx", "1:2.0-1"), goes("nginx-common", "1:2.0-1"), goes("linux-libc-dev", "6.8-9"), new.into()];
        let held = [goes("curl", "2.0-1"), goes("libcurl4", "2.0-1"), goes("tar", "2.0-1")];
        let mut said: String = now.iter().map(|l| format!("now {l}all {l}")).collect();
        said += &held.iter().map(|l| format!("all {l}")).collect::<String>();
        said += "back greedy\nhold curl\nhad greedy amd64 1 greedy-source 1\nhad nginx amd64 1:1.0-1 nginx 1:1.0-1\n\
                 had nginx-common all 1:0.9-1 nginx 1:0.9-1\n";
        for (package, version, source) in [
            ("nginx", "1:2.0-1", "nginx (2.0-1)"),
            ("nginx-common", "1:2.0-1", "nginx (2.0-1)"),
            ("linux-libc-dev", "6.8-9", "linux"),
            ("libnew", "2.0-1", "new"),
            ("curl", "2.0-1", "curl"),
            ("libcurl4", "2.0-1", "curl"),
            ("tar", "2.0-1", "tar"),
        ] {
            said += &entry(package, version, source, &sum, 7);
        }
        let s = sorted(&Missing::read(&lines(&said)).unwrap()).unwrap();
        assert_eq!(s.updates.keys().collect::<Vec<_>>(), ["nginx"]);
        let u = &s.updates["nginx"];
        assert_eq!(
            (u.from.as_deref(), u.to.as_str()),
            (Some("0.9-1"), "2.0-1"),
            "the version of the source, the older one"
        );
        assert_eq!(
            u.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["nginx_2.0-1_amd64.deb", "nginx-common_2.0-1_amd64.deb"]
        );
        assert_eq!(s.new.keys().collect::<Vec<_>>(), ["libnew"], "what is not there yet has no version to come from");
        let why = |source: &str| s.skipped.get(source).map(|(why, _)| why.as_str()).unwrap_or_default();
        assert!(why("curl").contains("holds it back") && why("tar").contains("pin"), "{:?}", s.skipped);
        assert!(why("linux").contains("virtax") && why("greedy-source").contains("keeps it back"), "{:?}", s.skipped);
        let open: Vec<&String> = s.skipped.iter().filter(|(_, (_, open))| *open).map(|(source, _)| source).collect();
        assert_eq!((s.skipped.len(), open), (4, ["curl", "greedy-source", "tar"].map(String::from).iter().collect()));
    }

    #[test]
    fn an_update_that_nothing_running_uses_carries_a_note() {
        let mut u = Update { to: "2".into(), used: true, ..Default::default() };
        assert_eq!(written("nginx", &u)["note"], Value::Null);
        u.used = false;
        let v =
            json!({"listed": "2026-12-27T07:44:42Z", "asked": "x", "updates": [written("tzdata", &u)], "skipped": []});
        assert!(v["updates"][0]["note"].as_str().unwrap().contains("no program that runs"));
        assert!(
            text(&v, Path::new("f")).contains("tzdata ? -> 2 *\n  * no program that runs"),
            "{}",
            text(&v, Path::new("f"))
        );
    }

    #[test]
    fn canonicals_notices_are_read_line_by_line() {
        assert_eq!(notice("        <title>USN-9796-1 -- nginx vulnerabilities</title>"), Some("USN-9796-1"));
        assert_eq!(notice("        <title>Ubuntu 24.04 is installed</title>"), None);
        let line = r#"<criterion test_ref="x" comment="nginx source package in noble, is affected and has been fixed (note: '1.24.0-2ubuntu7.23')." />"#;
        assert_eq!(repaired(line), Some(("nginx", "1.24.0-2ubuntu7.23")));
    }

    #[tokio::test]
    async fn nothing_is_fetched_from_this_computer_because_a_machine_says_so() {
        let web = Web::default();
        for url in [
            "http://127.0.0.1/x",
            "http://localhost/x",
            "http://169.254.169.254/latest",
            "http://[::1]:80/x",
            "http://[::ffff:127.0.0.1]/",
        ] {
            let got = web.fetch(url, Path::new("/nowhere/x"), 1).await;
            assert!(matches!(&got, Err(Not::Because(why)) if why.contains("is this computer")), "{url}: {got:?}");
        }
        // Nor from a host that stands behind the one it seems to be.
        for url in ["http://archive.test:80@169.254.169.254/", "http://[2001:db8::1]@169.254.169.254/x", "http://a@b/"]
        {
            let got = web.fetch(url, Path::new("/nowhere/x"), 1).await;
            assert!(matches!(&got, Err(Not::Because(why)) if why.contains("no host")), "{url}: {got:?}");
        }
        // A name that means nothing now may mean this computer a moment later, so curl never looks for itself.
        let got = web.fetch("http://nowhere.invalid/x", Path::new("/nowhere/x"), 1).await;
        assert!(matches!(&got, Err(Not::Because(why)) if why.contains("does not know where")), "{got:?}");
        let all = ["192.0.2.7", "2001:db8::1"].map(|ip| ip.parse().unwrap());
        assert_eq!(
            pinned("archive.test", port("https://archive.test/x").unwrap(), &all),
            "archive.test:443:192.0.2.7,[2001:db8::1]"
        );
        assert_eq!(
            (port("http://a:8080/x"), port("http://[::1]:81/"), port("http://a:/x")),
            (Some(8080), Some(81), None)
        );
    }

    /// An answer of the script, with how long it is.
    fn ended(said: &str) -> String {
        let said: Vec<&str> = said.lines().collect();
        said.iter().map(|l| format!("{l}\n")).chain([format!("end {}\n", said.len())]).collect()
    }

    /// An archive with one security update, and a gate with a twin that lacks it.
    struct Stage {
        dir: PathBuf,
        web: Web,
        /// What the archive serves, by path.
        serves: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
        /// What the twin's script answers, by its first word, and how it ends.
        answers: Arc<Mutex<BTreeMap<String, (i32, String)>>>,
        put: Arc<Mutex<Vec<String>>>,
        /// How many benches were opened and not ended.
        benches: Arc<Mutex<i32>>,
    }

    use std::sync::Arc;

    impl Stage {
        async fn new(name: &str) -> Self {
            // Short: the path of a socket may have no more than a hundred characters. Two tests may choose one name.
            static STAGES: AtomicU64 = AtomicU64::new(0);
            let n = STAGES.fetch_add(1, SeqCst);
            let dir = PathBuf::from("/tmp").join(format!("uchron-up-{name}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            let sum = |of: &[u8]| {
                let file = dir.join("sum");
                std::fs::write(&file, of).unwrap();
                sha256(&file).unwrap()
            };
            let (deb, list) = (b"the update".to_vec(), b"the list".to_vec());
            let mut serves = BTreeMap::new();
            for suite in ["noble", "noble-security", "noble-updates"] {
                let files = ["main", "universe"]
                    .map(|c| format!(" {} {} {c}/binary-amd64/Packages.xz\n", sum(&list), list.len()))
                    .concat();
                let signed = release("Sun, 27 Dec 2026  7:44:42 UTC", &files);
                serves.insert(format!("/ubuntu/dists/{suite}/InRelease"), signed.into_bytes());
                for c in ["main", "universe"] {
                    serves.insert(format!("/ubuntu/dists/{suite}/{c}/binary-amd64/Packages.xz"), list.clone());
                }
            }
            // Somebody else calls a release alike, and has a newer nginx.
            let theirs = release("Sun, 27 Dec 2026  7:44:42 UTC", "").replace("Origin: Ubuntu", "Origin: php");
            serves.insert("http://php.test/apt/dists/noble/InRelease".into(), theirs.into_bytes());
            serves.insert("/ubuntu/pool/nginx_2.0-1_amd64.deb".into(), deb.clone());
            serves.insert("/ubuntu/pool/libnew_1.0-1_amd64.deb".into(), deb.clone());
            let goes = "nginx [1.0-1] (2.0-1 Ubuntu:24.04/noble-security [amd64])";
            let new = "libnew (1.0-1 Ubuntu:24.04/noble [amd64])";
            let count = format!(
                "now {goes}\nall {goes}\nnow {new}\nall {new}\nhad nginx amd64 1.0-1 nginx 1.0-1\n{}{}",
                entry("nginx", "2.0-1", "nginx", &sum(&deb), deb.len()),
                entry("libnew", "1.0-1", "new", &sum(&deb), deb.len())
            );
            let machine = MACHINE.replace("system ubuntu", "system debian");
            let answers = [
                ("ask", ended(&lines(&machine).join("\n"))),
                ("count", ended(&count)),
                ("with", ended("with nginx\nwith libnew")),
                ("open", ended("open nginx")),
                ("ordinary", ended("other nginx\nother bash\nother vim")),
            ];
            let stage = Stage {
                web: Web::default(),
                serves: Arc::new(Mutex::new(serves)),
                answers: Arc::new(Mutex::new(answers.map(|(k, v)| (k.to_string(), (0, v))).into())),
                put: Arc::default(),
                benches: Arc::default(),
                dir,
            };
            stage.with_archive().await.with_gate()
        }

        async fn with_archive(mut self) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            self.web.proxy = Some(format!("http://{}", listener.local_addr().unwrap()));
            let serves = self.serves.clone();
            tokio::spawn(async move {
                while let Ok((mut s, _)) = listener.accept().await {
                    let serves = serves.clone();
                    tokio::spawn(async move {
                        let (mut got, mut buf) = (Vec::new(), [0; 4096]);
                        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                            match s.read(&mut buf).await {
                                Ok(n) if n > 0 => got.extend(&buf[..n]),
                                _ => return,
                            }
                        }
                        let asked = String::from_utf8_lossy(&got).split(' ').nth(1).unwrap_or_default().to_string();
                        let path = asked.strip_prefix("http://archive.test").unwrap_or(&asked);
                        let body = serves.lock().unwrap().get(path).cloned();
                        let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
                        let body = body.unwrap_or_default();
                        let head =
                            format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = s.write_all(&[head.as_bytes(), &body].concat()).await;
                    });
                }
            });
            self
        }

        fn with_gate(self) -> Self {
            let listener = UnixListener::bind(self.dir.join("control.sock")).unwrap();
            let (answers, put, benches) = (self.answers.clone(), self.put.clone(), self.benches.clone());
            tokio::spawn(async move {
                while let Ok((s, _)) = listener.accept().await {
                    let (answers, put, benches) = (answers.clone(), put.clone(), benches.clone());
                    tokio::spawn(async move {
                        let (rd, mut wr) = s.into_split();
                        let (mut lines, mut first) = (BufReader::new(rd).lines(), false);
                        while let Ok(Some(line)) = lines.next_line().await {
                            let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
                            let texts: Vec<String> = serde_json::from_str(rest).unwrap_or_default();
                            let answer = match word {
                                "bench" if rest.contains("\"first\":true") && !first => {
                                    first = true;
                                    match answers.lock().unwrap().get("bench") {
                                        Some((_, e)) => json!({"error": e}),
                                        None => {
                                            *benches.lock().unwrap() += 1;
                                            json!({"machine": "shop", "point": "pnt_1", "at": 1_798_200_000.0})
                                        }
                                    }
                                }
                                "bench" => match answers.lock().unwrap().get("bench") {
                                    Some((_, e)) => json!({"error": e}),
                                    None => {
                                        *benches.lock().unwrap() += 1;
                                        json!({"machine": "shop", "point": "pnt_12", "at": 1_798_350_000.0})
                                    }
                                },
                                "put" => {
                                    put.lock().unwrap().push(std::fs::read_to_string(&texts[0]).unwrap_or_default());
                                    json!({"put": 1})
                                }
                                "look" => {
                                    let what = texts[0].split(' ').nth(2).unwrap_or_default().to_string();
                                    let answers = answers.lock().unwrap();
                                    let today = answers.get(&format!("{what} today")).filter(|_| !first);
                                    let (exit, said) = today.unwrap_or_else(|| &answers[&what]).clone();
                                    json!({"exit": exit, "said": said})
                                }
                                _ => {
                                    *benches.lock().unwrap() -= 1;
                                    json!({"ended": true})
                                }
                            };
                            let _ = wr.write_all(format!("{answer}\n").as_bytes()).await;
                        }
                    });
                }
            });
            self
        }

        async fn gather(&self) -> Res<Value> {
            let (socket, into) = (self.dir.join("control.sock"), self.dir.join("into"));
            let done =
                gather_from(&self.web, &Ask { socket: &socket, inside: None, into: &into }, NOW + 60, &|_| ()).await;
            assert_eq!(*self.benches.lock().unwrap(), 0, "a twin was left to the gate to find");
            done
        }

        /// It must fail, say so, and leave nothing that somebody could take for an answer.
        async fn fails(&self, with: &str) {
            let e = self.gather().await.unwrap_err().to_string();
            assert!(e.contains(with), "{with:?} is not in {e:?}");
            assert!(!e.contains("nothing is missing") && !e.contains("no security update"), "{e}");
            let left: Vec<_> = std::fs::read_dir(&self.dir).unwrap().map(|f| f.unwrap().file_name()).collect();
            assert!(left.iter().all(|f| f == "control.sock" || f == "sum"), "{left:?}");
        }

        fn change(&self, path: &str) {
            let mut serves = self.serves.lock().unwrap();
            let file = serves.get_mut(path).unwrap();
            let last = file.len() - 1;
            file[last] ^= 1;
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn the_folder_holds_every_file_and_says_what_they_are() {
        let stage = Stage::new("good").await;
        let v = stage.gather().await.unwrap();
        let into = stage.dir.join("into");
        let mut files: Vec<_> = std::fs::read_dir(&into).unwrap().map(|f| f.unwrap().file_name()).collect();
        files.sort();
        assert_eq!(files, ["libnew_1.0-1_amd64.deb", "nginx_2.0-1_amd64.deb", "updates.json"]);
        assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(into.join("updates.json")).unwrap()).unwrap(), v);
        assert_eq!((&v["listed"], &v["others"]), (&json!("2026-12-27T07:44:42Z"), &json!(2)));
        assert!(v["asked"].as_str().unwrap().starts_with("machine shop, point pnt_12 from "));
        assert_eq!(v["updates"].as_array().unwrap().len(), 1, "what an update newly needs comes with it");
        let u = &v["updates"][0];
        assert_eq!((&u["source"], &u["from"], &u["to"]), (&json!("nginx"), &json!("1.0-1"), &json!("2.0-1")));
        assert_eq!(u["files"].as_array().unwrap().len(), 2);
        assert_eq!(v["skipped"].as_array().unwrap().len(), 3, "{}", v["skipped"]);
        assert!(v["skipped"].to_string().contains("an archive of somebody else's"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&into).unwrap().permissions().mode() & 0o777, 0o700, "nobody else reads it");
        // The twin's apt is to go by the machine's key, and is told of nothing but what was fetched.
        let put = stage.put.lock().unwrap().join("\n");
        let key = "signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg";
        assert!(put.contains(&format!("deb [arch=amd64 {key}] file:HERE/repo/s0 noble-security main\n")), "{put}");
        assert!(
            !put.contains("trusted=yes") && !put.contains("/x.gpg") && !put.contains("Origin: php"),
            "somebody else's list is none of Ubuntu's"
        );
        // A folder that is there is not mixed with another night's.
        assert!(stage.gather().await.unwrap_err().to_string().contains("is not empty"));
    }

    #[tokio::test]
    async fn a_file_or_a_list_that_was_changed_is_refused() {
        let stage = Stage::new("deb").await;
        stage.change("/ubuntu/pool/nginx_2.0-1_amd64.deb");
        stage.fails("nginx_2.0-1_amd64.deb is not what the signed list says").await;
        let stage = Stage::new("list").await;
        stage.change("/ubuntu/dists/noble-security/main/binary-amd64/Packages.xz");
        stage.fails("main/binary-amd64/Packages.xz is not what the signed list says").await;
        // Whether the signature is good, the twin's apt says.
        let stage = Stage::new("signed").await;
        let said = "W: GPG error: BADSIG 871920D1991BC93C\nE: The repository is not signed.\n";
        stage.answers.lock().unwrap().insert("count".into(), (100, said.into()));
        stage.fails("BADSIG").await;
    }

    /// Whoever got into a machine may write where its updates come from, and whom to believe. What they fetch is to go
    /// into a past that they had not touched.
    #[tokio::test]
    async fn a_machine_that_asks_somebody_else_since_the_first_point_is_not_believed() {
        let key =
            "\nsum only aa /usr/share/keyrings/ubuntu-archive-keyring.gpg\nsum all cc /etc/apt/trusted.gpg.d/x.gpg";
        let before = format!("{}{key}", lines(&MACHINE.replace("system ubuntu", "system debian")).join("\n"));
        let theirs = "\nfrom http://evil.test/x/dists/noble-security/InRelease\n\
                      from http://evil.test/x/dists/noble-security/main/binary-amd64/Packages.gz";
        for (name, today, what) in [
            ("more", format!("{before}{theirs}"), "http://evil.test/x noble-security"),
            ("other", before.replace("http://archive.test/ubuntu", "http://evil.test/x"), "test/"),
            ("key", before.replace("only aa", "only bb"), "whose signature is believed for http://archive.test/ubuntu"),
            ("nokey", before.replace("key http://archive.test/ubuntu/ noble-security", "key x y"), "whose signature"),
            ("less", before.replace("noble-security/universe", "noble-security/main"), "noble-security"),
            ("base", before.replace("ubuntu/dists/noble/", "ubuntu/dists/other/"), "http://archive.test/ubuntu noble"),
            ("private", before.replace("private noble-apps-security", "private a-security"), "that uchron cannot ask"),
        ] {
            let stage = Stage::new(name).await;
            stage.answers.lock().unwrap().insert("ask".into(), (0, ended(&before)));
            stage.answers.lock().unwrap().insert("ask today".into(), (0, ended(&today)));
            stage.fails(what).await;
            stage.fails("is not what it was on 2026-12-25").await;
            assert!(!stage.put.lock().unwrap().join("").contains("evil.test"));
        }
        // What has nothing to do with it may change. An archive that came later is named.
        let stage = Stage::new("later").await;
        let later = "\nfrom http://new.test/x/dists/tools/InRelease\nfrom http://new.test/x/dists/tools/main/binary-amd64/Packages.gz";
        let today = format!("{}{later}", before.replace("all cc", "all dd"));
        stage.answers.lock().unwrap().insert("ask".into(), (0, ended(&before)));
        stage.answers.lock().unwrap().insert("ask today".into(), (0, ended(&today)));
        let v = stage.gather().await.unwrap();
        assert!(v["skipped"].to_string().contains("http://new.test/x"), "{}", v["skipped"]);
        assert_eq!(v["from"], json!(["http://archive.test/ubuntu noble-security", "http://archive.test/ubuntu noble"]));
        assert!(text(&v, Path::new("f")).contains("Asked: http://archive.test/ubuntu noble-security, "));
        // Without a key of its own a source goes by those for all.
        let bare = |sum: &str| {
            let said = format!(
                "from http://a.test/x/dists/b-security/InRelease\n\
                 from http://a.test/x/dists/b-security/main/binary-amd64/Packages.gz\nsum all {sum} /etc/apt/trusted.gpg.d/x.gpg"
            );
            Machine::read(&lines(&said)).unwrap()
        };
        let (was, is) = (bare("aa"), bare("bb"));
        assert_eq!(bare("aa").changed(&was, &[&was.sources[0]]), None);
        assert!(is.changed(&was, &[&was.sources[0]]).unwrap().contains("whose signature"));
    }

    #[tokio::test]
    async fn an_answer_from_another_address_than_the_one_looked_up_is_refused() {
        if Web::default().by_proxy() {
            return; // then somebody else goes there
        }
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("uchron-curl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (curl, to) = (dir.join("curl"), dir.join("got"));
        for (from, fine) in [("192.0.2.7", true), ("127.0.0.1", false), ("", false)] {
            std::fs::write(&curl, format!("#!/bin/sh\necho x >{}\nprintf '200 {from} '\n", to.display())).unwrap();
            std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
            let got = Web { curl: Some(curl.clone()), proxy: None }.fetch("http://192.0.2.7/x", &to, 9).await;
            assert_eq!(got.is_ok(), fine, "{from:?}: {got:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn whoever_cannot_read_the_lists_does_not_say_that_nothing_is_missing() {
        let mut stage = Stage::new("offline").await;
        let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        stage.web.proxy = Some(format!("http://{nobody}")); // it is closed again
        stage.fails("so nobody can tell what is missing").await;

        let stage = Stage::new("gone").await;
        stage.serves.lock().unwrap().remove("/ubuntu/dists/noble-security/InRelease");
        stage.fails("is not there, so nobody can tell").await;

        let stage = Stage::new("stale").await;
        let old = release("Sat, 05 Sep 2026 00:00:00 UTC", "");
        stage.serves.lock().unwrap().insert("/ubuntu/dists/noble-security/InRelease".into(), old.into_bytes());
        stage.fails("too long ago").await;

        let stage = Stage::new("point").await;
        stage.answers.lock().unwrap().insert("bench".into(), (0, "there is no point of the machine".into()));
        stage.fails("there is no point").await;

        let stage = Stage::new("none").await;
        let bare = "system ubuntu noble\nfrom http://archive.test/ubuntu/dists/noble/InRelease\n\
                    from http://archive.test/ubuntu/dists/noble/main/binary-amd64/Packages.gz\nprivate noble-security";
        stage.answers.lock().unwrap().insert("ask".into(), (0, ended(bare)));
        stage.fails("asks no archive for security updates").await;

        // An answer that was cut off lacks its last line, and maybe the one that matters.
        let stage = Stage::new("cut").await;
        stage.answers.lock().unwrap().insert("count".into(), (0, "now bash [1] (2 X [amd64])\n".into()));
        stage.fails("could not tell what is missing").await;
        let lost = ended("now a\nnow b\nnow c").replace("now b\n", "");
        stage.answers.lock().unwrap().insert("count".into(), (0, lost));
        stage.fails("could not tell what is missing").await;
        // And one that went wrong is none, whatever stands in it.
        stage.answers.lock().unwrap().insert("count".into(), (1, ended("")));
        stage.fails("could not tell what is missing").await;
    }

    #[tokio::test]
    async fn somebody_elses_archive_may_be_gone_but_not_the_one_the_updates_build_on() {
        let stage = Stage::new("theirs").await;
        stage.serves.lock().unwrap().remove("http://php.test/apt/dists/noble/InRelease");
        assert_eq!(stage.gather().await.unwrap()["updates"].as_array().unwrap().len(), 1);
        let stage = Stage::new("base").await;
        stage.serves.lock().unwrap().remove("/ubuntu/dists/noble/InRelease");
        stage.serves.lock().unwrap().remove("http://php.test/apt/dists/noble/InRelease");
        stage.fails("so nobody can tell what is missing").await;
    }

    #[tokio::test]
    async fn only_a_list_that_was_read_can_say_that_nothing_is_missing() {
        let stage = Stage::new("nothing").await;
        stage.answers.lock().unwrap().insert("count".into(), (0, ended("")));
        let v = stage.gather().await.unwrap();
        assert_eq!(v["updates"], json!([]));
        let told = text(&v, Path::new("f"));
        assert!(
            told.starts_with("no security update is missing but what is named below, by the list of 2026-12-27"),
            "{told}"
        );
        for word in ["safe", "prove", "nobody"] {
            assert!(!told.to_lowercase().contains(word), "{told}");
        }
    }
}
