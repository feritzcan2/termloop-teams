//! The way of a warm-up to private package registries. A container of its own
//! in the run's network stands for them: it has no other network, no
//! password, and only hands connections to this process, which asks the
//! registry. See `termloop_teams_registry`.
//!
//! Every tool finds them where the repository says they are. In a network that
//! is the run's own, their names lead to addresses of its loopback, where the
//! relay listens on their ports. Where there is a proxy, that sends
//! connections for exactly those hosts and ports to the relay.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use termloop_platform::PipedProcess;
use termloop_teams_registry::{
    RELAY_BRIDGE, RELAY_PORT_FIRST, RegistryClient, RegistryHost, RegistryRelay, RelayedRegistry,
    RelayedUse,
};

use super::arguments::{FALLBACK_USER, labels};
use super::cache::RunCacheMount;
use super::proxy::network_name;
use super::public_only::{WayOut, holder_name};
use super::{CREATE_TIMEOUT, ContainerRuntime, RunContainerRequest, lock};
use termloop_domain::RunNetwork;

const RELAY_HOST: &str = "termloop-registry";
const START_TIMEOUT: Duration = Duration::from_secs(60);

/// Makes the tools of the container accept who the relay says it is. It says
/// so to login shells, which every command of a run has; the certificate is
/// good for this container alone and goes with it.
const TRUST: &str = r#"set -e
folder="$HOME/.termloop-registry"
mkdir -p "$folder"
cat > "$folder/own.pem"
all=
for file in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt /etc/ssl/cert.pem; do
  if [ -s "$file" ]; then all="$file"; break; fi
done
cat ${all:+"$all"} "$folder/own.pem" > "$folder/all.pem"
{
  for name in SSL_CERT_FILE CURL_CA_BUNDLE REQUESTS_CA_BUNDLE PIP_CERT GIT_SSL_CAINFO CARGO_HTTP_CAINFO BUNDLE_SSL_CA_CERT; do
    printf "export %s='%s'\n" "$name" "$folder/all.pem"
  done
  printf "export NODE_EXTRA_CA_CERTS='%s'\n" "$folder/own.pem"
  for setting; do printf "export %s\n" "$setting"; done
} >> "$HOME/.profile"
. "$HOME/.profile"
if command -v keytool > /dev/null; then
  java="${JAVA_HOME:-$(dirname "$(dirname "$(readlink -f "$(command -v keytool)")")")}"
  cat "$java/lib/security/cacerts" > "$folder/java"
  keytool -importcert -noprompt -alias termloop -file "$folder/own.pem" -keystore "$folder/java" -storepass changeit > /dev/null 2>&1
  printf 'export JAVA_TOOL_OPTIONS="$JAVA_TOOL_OPTIONS -Djavax.net.ssl.trustStore=%s -Djavax.net.ssl.trustStorePassword=changeit"\n' "$folder/java" >> "$HOME/.profile"
fi"#;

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

pub(super) fn relay_name(name: &str) -> String {
    format!("{name}-registry")
}

impl ContainerRuntime {
    /// What the next warm-up of this runtime may reach. It is said to a
    /// runtime of one setup only, see [`Self::limited`].
    pub fn reach_registries(&self, access: Option<Arc<RegistryAccess>>) {
        *lock(&self.registries) = access;
    }

    /// Only for filling a cache, which is where runs have it from, and not
    /// for one without any network.
    pub(super) fn registries_for(
        &self,
        request: &RunContainerRequest,
    ) -> Option<Arc<RegistryAccess>> {
        let fills = matches!(request.cache, RunCacheMount::Fill(_))
            && !request.makes_image
            && matches!(
                request.environment.network,
                RunNetwork::AllowList | RunNetwork::Internet
            );
        lock(&self.registries).clone().filter(|_| fills)
    }

    /// What the proxy's configuration begins with: connections to exactly
    /// these hosts and ports go to the relay, whatever their address is.
    pub(super) fn registry_routes(&self, request: &RunContainerRequest) -> String {
        let Some(access) = self.registries_for(request) else {
            return String::new();
        };
        access
            .registries
            .iter()
            .zip(RELAY_PORT_FIRST..)
            .map(|(registry, relay)| {
                let (name, port) = (registry.host.name(), registry.host.port());
                format!(
                    "cache_peer {RELAY_HOST} parent {relay} 0 no-query no-digest no-netdb-exchange name=registry{relay}\n\
                     acl registry_host{relay} dstdomain -n {name}\n\
                     acl registry_port{relay} port {port}\n\
                     cache_peer_access registry{relay} allow CONNECT registry_host{relay} registry_port{relay}\n\
                     cache_peer_access registry{relay} deny all\n\
                     never_direct allow CONNECT registry_host{relay} registry_port{relay}\n\
                     http_access allow CONNECT registry_host{relay} registry_port{relay}\n"
                )
            })
            .collect()
    }

    /// The names that lead to the relay in a network of the run's own.
    pub(super) fn registry_hosts(&self, request: &RunContainerRequest) -> Vec<(String, String)> {
        let access = self.registries_for(request);
        let doors = access.map_or_else(Vec::new, |access| doors(&access.registries));
        doors
            .into_iter()
            .map(|(name, address, _)| (name, address))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Whether one is named by its number alone. No name can lead to the relay
    /// then, which a proxy does.
    pub(super) fn has_numbered_registry(&self, request: &RunContainerRequest) -> bool {
        self.registries_for(request).is_some_and(|access| {
            let mut hosts = access
                .registries
                .iter()
                .map(|registry| registry.host.name());
            hosts.any(|name| name.parse::<std::net::Ipv4Addr>().is_ok())
        })
    }

    /// Starts the relay in the run's network, before anything that needs it.
    pub(super) fn start_relay(
        &self,
        server_id: &str,
        name: &str,
        request: &RunContainerRequest,
        way: WayOut<'_>,
    ) -> Option<()> {
        let Some(access) = self.registries_for(request) else {
            return Some(());
        };
        let arguments = relay_arguments(server_id, name, request, way, &access.registries)?;
        let has_proxy = matches!(way, WayOut::Proxy(_));
        let (bridge, to, from) = self.cli.converse(&arguments)?;
        access
            .connect(name, (bridge, to, from), has_proxy)
            .or_else(|| {
                (self.warn)("the relay to private package registries did not start");
                None
            })
    }

    /// Prepares the run's own container for the relay.
    pub(super) fn trust_relay(&self, name: &str, request: &RunContainerRequest) -> Option<()> {
        let Some(access) = self.registries_for(request) else {
            return Some(());
        };
        let authority = lock(&access.running)
            .get(name)
            .map(|running| running.relay.authority_pem().to_owned())?;
        let mut arguments = ["exec", "--interactive", "--", name, "sh", "-c", TRUST, "sh"]
            .map(str::to_owned)
            .to_vec();
        arguments.extend(
            access
                .settings
                .iter()
                .map(|(name, value)| format!("{name}={value}")),
        );
        self.cli
            .call_with(
                &arguments,
                Some(authority.as_bytes()),
                &self.limits.cancelled,
                CREATE_TIMEOUT,
                super::ANSWER_MAX_BYTES,
            )
            .filter(super::ContainerAnswer::success)
            .map(|_| ())
    }

    pub(super) fn end_relay(&self, name: &str) {
        let access = lock(&self.registries).clone();
        if let Some(access) = access {
            access.end(name);
        }
    }
}

/// Where the relay stands for each registry on the loopback of the run's own
/// network: its name, the address of that name, and its port.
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
/// to run is fixed text.
fn relay_arguments(
    server_id: &str,
    name: &str,
    request: &RunContainerRequest,
    way: WayOut<'_>,
    registries: &[RelayedRegistry],
) -> Option<Vec<String>> {
    let (image, network, doors) = match way {
        WayOut::Engine => return None,
        WayOut::Proxy(image) => (
            image,
            [
                "--network",
                &network_name(name),
                "--network-alias",
                RELAY_HOST,
            ]
            .map(str::to_owned)
            .to_vec(),
            (RELAY_PORT_FIRST..)
                .take(registries.len())
                .map(|port| format!("0.0.0.0:{port}"))
                .collect::<Vec<_>>(),
        ),
        WayOut::Direct(image) => (
            image,
            vec![
                "--network".into(),
                format!("container:{}", holder_name(name)),
            ],
            doors(registries)
                .into_iter()
                .map(|(_, address, port)| format!("{address}:{port}"))
                .collect(),
        ),
    };
    let mut arguments = [
        "run",
        "--rm",
        "--interactive",
        "--pull=never",
        "--name",
        &relay_name(name),
    ]
    .map(str::to_owned)
    .to_vec();
    arguments.extend(labels(server_id, request));
    arguments.extend(network);
    arguments.extend(
        [
            "--user",
            &format!("{FALLBACK_USER}:{FALLBACK_USER}"),
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit",
            "16",
            "--memory",
            "256m",
            "--memory-swap",
            "256m",
            "--cpus",
            "1",
            "--read-only",
            "--no-healthcheck",
            "--entrypoint",
            "perl",
            "--",
            image,
            "-e",
            RELAY_BRIDGE,
            "--",
        ]
        .map(str::to_owned),
    );
    arguments.extend(doors);
    Some(arguments)
}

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
