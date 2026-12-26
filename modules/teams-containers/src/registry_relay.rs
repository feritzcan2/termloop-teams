//! Private package relay for managed runner jobs.
use std::collections::BTreeMap;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use termloop_platform::PipedProcess;
use termloop_teams_registry::{
    RELAY_BRIDGE, RegistryClient, RegistryHost, RegistryRelay, RelayedRegistry, RelayedUse,
};

use super::lock;
const START_TIMEOUT: Duration = Duration::from_secs(60);
struct Running {
    relay: RegistryRelay,
    _bridge: PipedProcess,
}

/// What one warm-up may reach, and how that went.
pub struct RegistryAccess {
    registries: Vec<RelayedRegistry>,
    /// Which password it was, for each.
    given: BTreeMap<RegistryHost, u64>,
    settings: BTreeMap<String, String>,
    client: RegistryClient,
    /// By the name of the container it is for.
    running: Mutex<BTreeMap<String, Running>>,
    uses: Mutex<BTreeMap<RegistryHost, RelayedUse>>,
}

impl RegistryAccess {
    pub fn new(
        registries: Vec<RelayedRegistry>,
        given: BTreeMap<RegistryHost, u64>,
        settings: BTreeMap<String, String>,
        client: RegistryClient,
    ) -> Self {
        Self {
            registries,
            given,
            settings,
            client,
            running: Mutex::default(),
            uses: Mutex::default(),
        }
    }

    pub fn given_at(&self, host: &RegistryHost) -> Option<u64> {
        self.given.get(host).copied()
    }

    /// What the registries answered, once the container is gone.
    pub fn uses(&self) -> BTreeMap<RegistryHost, RelayedUse> {
        let mut uses = lock(&self.uses).clone();
        for running in lock(&self.running).values() {
            for (host, used) in running.relay.uses() {
                let known = uses.entry(host).or_default();
                known.accepted |= used.accepted;
                known.rejected |= used.rejected;
                known.unreachable |= used.unreachable;
            }
        }
        uses
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn answered(&self, host: &RegistryHost, used: RelayedUse) {
        lock(&self.uses).insert(host.clone(), used);
    }

    pub(super) fn end(&self, name: &str) {
        let Some(running) = lock(&self.running).remove(name) else {
            return;
        };
        let mut uses = lock(&self.uses);
        for (host, used) in running.relay.uses() {
            let known = uses.entry(host).or_default();
            known.accepted |= used.accepted;
            known.rejected |= used.rejected;
            known.unreachable |= used.unreachable;
        }
    }
}

fn doors(registries: &[RelayedRegistry]) -> Vec<(String, String, u16)> {
    let mut names = Vec::<&str>::new();
    registries
        .iter()
        .map(|registry| {
            let name = registry.host.name();
            let at = names.iter().position(|known| *known == name);
            let at = at.unwrap_or_else(|| {
                names.push(name);
                names.len() - 1
            });
            let address = format!("127.77.0.{}", at + 1);
            (name.to_owned(), address, registry.host.port())
        })
        .collect()
}

/// The relay's container: the run's network and nothing else. What it is told
impl RegistryAccess {
    fn connect(
        &self,
        name: &str,
        pipes: (
            PipedProcess,
            std::process::ChildStdin,
            std::process::ChildStdout,
        ),
        has_proxy: bool,
    ) -> Option<()> {
        let (bridge, to, from) = pipes;
        let (registries, client) = (self.registries.clone(), self.client.clone());
        let (started, starts) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = started.send(RegistryRelay::start(
                registries, &client, from, to, has_proxy,
            ));
        });
        // Dropping the bridge ends a start that nobody waits for any more.
        let Ok(Ok(relay)) = starts.recv_timeout(START_TIMEOUT) else {
            return None;
        };
        let running = Running {
            relay,
            _bridge: bridge,
        };
        lock(&self.running).insert(name.to_owned(), running);
        Some(())
    }

    /// The VM only sees the relay's public certificate and loopback routes.
    /// No credentials or host filesystem mounts enter the guest.
    pub(super) fn connect_guest(
        &self,
        id: &str,
        slot: usize,
        shell: impl Fn(&str) -> Option<termloop_platform::CommandRequest>,
    ) -> Option<()> {
        let mut routes = doors(&self.registries);
        for (_, ip, _) in &mut routes {
            *ip = ip.replace("127.77.0.", &format!("127.77.{}.", slot + 1));
        }
        if routes
            .iter()
            .any(|(host, _, _)| host.parse::<std::net::IpAddr>().is_ok())
        {
            return None;
        }
        let bridge = shell(r#"program=$1; shift; exec sudo -n perl -e "$program" -- "$@""#)?;
        let bridge = bridge
            .args([RELAY_BRIDGE])
            .args(routes.iter().map(|(_, ip, port)| format!("{ip}:{port}")));
        self.connect(id, termloop_platform::spawn_piped(&bridge).ok()?, false)?;
        let pem = lock(&self.running)
            .get(id)?
            .relay
            .authority_pem()
            .to_owned();
        let routes = routes
            .iter()
            .map(|(host, ip, _)| format!("{ip} {host}"))
            .collect::<std::collections::BTreeSet<_>>();
        let mut files = routes.into_iter().collect::<Vec<_>>().join("\n");
        files.push_str("\n--ENV--\n");
        for (key, value) in &self.settings {
            files.push_str(&format!("{key}={value}\n"));
        }
        files.push_str("--CERT--\n");
        files.push_str(&pem);
        let write = shell(
            &r#"exec sudo -n sh -ec '
d=/run/termloop-registry-LEASE
mkdir -m 755 "$d"
cat > "$d/input"
sed "/^--ENV--/,$ d" "$d/input" > "$d/hosts"
cat /etc/hosts >> "$d/hosts"
sed -n "/^--ENV--/,/^--CERT--/{ /^--/!p; }" "$d/input" > "$d/env"
sed "1,/^--CERT--/d" "$d/input" > "$d/ca.pem"
test -s "$d/ca.pem"
cat /etc/ssl/certs/ca-certificates.crt "$d/ca.pem" > "$d/all.pem"
'"#
            .replace("LEASE", id),
        )?
        .stdin(files.into_bytes());
        termloop_platform::run_command(write.timeout(START_TIMEOUT).output_limit(1024))
            .ok()?
            .success()
            .then_some(())
    }
}

impl RegistryAccess {
    pub(super) fn probe_indexes(&self) -> impl Iterator<Item = String> + '_ {
        use termloop_teams_registry::RegistryKind;
        self.registries.iter().filter_map(|registry| {
            let (_, path) = registry.feeds.iter().find(|(kind, path)| {
                matches!(kind, RegistryKind::Nuget | RegistryKind::Composer)
                    && path.ends_with(".json")
            })?;
            Some(format!("https://{}{path}", registry.host))
        })
    }
}
