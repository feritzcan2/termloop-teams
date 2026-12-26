use super::*;
pub(super) use crate::test_support::FakeCli;
use termloop_domain::RunNetwork;
mod registry_relay;
pub(super) struct Folders(pub(super) PathBuf);

impl Folders {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "termloop-run-container-{}",
            termloop_platform::generate_opaque_id()
        ));
        std::fs::create_dir_all(root.join("source")).unwrap();
        Self(root)
    }

    pub(super) fn source(&self) -> PathBuf {
        self.0.join("source")
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn configuration(project: &str) -> ProjectRunEnvironment {
    ProjectRunEnvironment {
        enabled: true,
        image: "node:22".into(),
        network: RunNetwork::Open,
        total_seconds: 3_600,
        setup_commands: vec!["npm ci".into()],
        warm_up_network: None,
        ..ProjectRunEnvironment::unconfigured(project)
    }
}

pub(super) fn request(
    folders: &Folders,
    environment: ProjectRunEnvironment,
) -> RunContainerRequest {
    RunContainerRequest {
        run_id: "check-1".into(),
        environment,
        source: folders.source(),
        git: None,
        docker: OwnDocker::Off,
    }
}
