//! Resolve the provider and repository from project remotes without provider calls.

use super::{GitHostProjectionReason, map_git_error};
use crate::{CoreError, CoreRuntime};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use termloop_gitio::{GitRunner, RemoteFact};
use termloop_providers::{
    AzureRepository, GitHostProvider, RemoteIdentityError, parse_azure_remote, parse_github_remote,
};

const REMOTE_DEADLINE: Duration = Duration::from_millis(2_500);

pub struct ProjectRepositoryPlan {
    project_folder: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProjectRepository {
    Github(termloop_providers::GitHubRepository),
    Azure(AzureRepository),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct RepositoryIdentity {
    repository_provider: Option<GitHostProvider>,
    repository_owner: Option<String>,
    repository_project: Option<String>,
    repository_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct ProjectRepositoryResult {
    #[serde(flatten)]
    identity: RepositoryIdentity,
    reason: Option<GitHostProjectionReason>,
}

impl CoreRuntime {
    pub fn plan_project_repository(
        &self,
        project_id: &str,
    ) -> Result<ProjectRepositoryPlan, CoreError> {
        Ok(ProjectRepositoryPlan {
            project_folder: self.project_folder(project_id)?,
        })
    }

    pub(crate) fn project_folder(&self, project_id: &str) -> Result<PathBuf, CoreError> {
        self.store
            .projects()
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| PathBuf::from(&project.folder_path))
            .ok_or(CoreError::NotFound)
    }
}

impl ProjectRepositoryPlan {
    /// Blocking: reads local Git configuration. Never call under the core lock.
    pub fn observe(self) -> Value {
        let repository = observe_repository(&self.project_folder);
        let reason = repository.as_ref().err().copied();
        serde_json::to_value(ProjectRepositoryResult {
            identity: identity(repository.ok()),
            reason,
        })
        .expect("project repository serializes")
    }
}

fn observe_repository(project_folder: &Path) -> Result<ProjectRepository, GitHostProjectionReason> {
    GitRunner::discover_with_timeout(REMOTE_DEADLINE)
        .and_then(|runner| runner.observe_remotes_with_timeout(project_folder, REMOTE_DEADLINE))
        .map_err(|error| map_git_error(&error))
        .and_then(|remotes| select_repository(&remotes))
}

/// The GitHub repository a Project folder's remotes name (`origin` first).
/// Blocking: reads local Git configuration. Never call under the core lock.
pub(crate) fn observe_project_github_repository(
    project_folder: &Path,
) -> Result<termloop_providers::GitHubRepository, GitHostProjectionReason> {
    match observe_repository(project_folder)? {
        ProjectRepository::Github(repository) => Ok(repository),
        ProjectRepository::Azure(_) => Err(GitHostProjectionReason::UnsupportedHost),
    }
}

fn select_repository(remotes: &[RemoteFact]) -> Result<ProjectRepository, GitHostProjectionReason> {
    if remotes.is_empty() {
        return Err(GitHostProjectionReason::NoRemote);
    }
    let mut ordered = remotes.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|remote| remote.name != b"origin");
    let mut saw_malformed = false;
    for url in ordered.iter().flat_map(|remote| &remote.fetch_urls) {
        let github = parse_github_remote(url);
        let azure = parse_azure_remote(url);
        match (github, azure) {
            (Ok(repository), _) => return Ok(ProjectRepository::Github(repository)),
            (_, Ok(repository)) => return Ok(ProjectRepository::Azure(repository)),
            (Err(github), Err(azure)) => {
                saw_malformed |= !unsupported(github) || !unsupported(azure);
            }
        }
    }
    Err(if saw_malformed {
        GitHostProjectionReason::MalformedRemote
    } else {
        GitHostProjectionReason::UnsupportedHost
    })
}

fn unsupported(error: RemoteIdentityError) -> bool {
    matches!(
        error,
        RemoteIdentityError::UnsupportedHost | RemoteIdentityError::UnsupportedTransport
    )
}

fn identity(repository: Option<ProjectRepository>) -> RepositoryIdentity {
    let (repository_provider, repository_owner, repository_project, repository_name) =
        match repository {
            Some(ProjectRepository::Github(repository)) => (
                Some(GitHostProvider::Github),
                Some(repository.owner),
                None,
                Some(repository.name),
            ),
            Some(ProjectRepository::Azure(repository)) => (
                Some(GitHostProvider::AzureDevOps),
                Some(repository.organization),
                Some(repository.project),
                Some(repository.name),
            ),
            None => (None, None, None, None),
        };
    RepositoryIdentity {
        repository_provider,
        repository_owner,
        repository_project,
        repository_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn remote(name: &str, url: &str) -> RemoteFact {
        RemoteFact {
            name: name.as_bytes().to_vec(),
            fetch_urls: vec![url.as_bytes().to_vec()],
            push_urls: vec![],
        }
    }

    #[test]
    fn origin_is_preferred_over_other_supported_remotes() {
        let selected = select_repository(&[
            remote("fork", "https://github.com/ferit/widget.git"),
            remote(
                "origin",
                "git@ssh.dev.azure.com:v3/ValueSpaces/Nucleus/Nucleus",
            ),
        ])
        .unwrap();
        let ProjectRepository::Azure(repository) = selected else {
            panic!("origin should win");
        };
        assert_eq!(repository.project, "Nucleus");
    }

    #[test]
    fn missing_unsupported_and_malformed_remotes_are_typed_reasons() {
        assert_eq!(
            select_repository(&[]),
            Err(GitHostProjectionReason::NoRemote)
        );
        assert_eq!(
            select_repository(&[remote("origin", "https://gitlab.com/acme/widget.git")]),
            Err(GitHostProjectionReason::UnsupportedHost)
        );
        assert_eq!(
            select_repository(&[remote("origin", "https://token@github.com/acme/widget.git")]),
            Err(GitHostProjectionReason::MalformedRemote)
        );
    }

    #[test]
    fn project_repository_reports_identity_or_reason_without_pull_requests() {
        let repository = select_repository(&[remote(
            "origin",
            "git@ssh.dev.azure.com:v3/ValueSpaces/Nucleus/Nucleus",
        )]);
        let value = serde_json::to_value(ProjectRepositoryResult {
            identity: identity(repository.ok()),
            reason: None,
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "repository_provider": "azureDevOps",
                "repository_owner": "valuespaces",
                "repository_project": "Nucleus",
                "repository_name": "Nucleus",
                "reason": null,
            })
        );
        let missing = serde_json::to_value(ProjectRepositoryResult {
            identity: identity(None),
            reason: Some(GitHostProjectionReason::NoRemote),
        })
        .unwrap();
        assert_eq!(missing["repository_provider"], Value::Null);
        assert_eq!(missing["reason"], "noRemote");
    }
}
