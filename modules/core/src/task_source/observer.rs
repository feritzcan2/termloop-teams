use termloop_providers::{JiraCloudClient, JiraCredential, JiraIssueSource, JiraSearchError};

use super::{
    TaskSourceFailure, TaskSourceRefreshOutcome, TaskSourceRefreshPlan, TaskSourceRefreshRequest,
};
use crate::CoreError;

/// Executes the blocking provider observation owned by the Task Source boundary.
/// The server calls this outside the serialized Core lock.
pub trait TaskSourceRefreshObserver: Send + Sync {
    fn observe(
        &self,
        plan: &TaskSourceRefreshPlan,
        email: &str,
        api_token: &str,
    ) -> TaskSourceRefreshOutcome;
}

pub struct JiraTaskSourceRefreshObserver {
    client: JiraCloudClient,
}

#[derive(Debug, Default)]
pub struct UnavailableTaskSourceRefreshObserver;

impl TaskSourceRefreshObserver for UnavailableTaskSourceRefreshObserver {
    fn observe(
        &self,
        _plan: &TaskSourceRefreshPlan,
        _email: &str,
        _api_token: &str,
    ) -> TaskSourceRefreshOutcome {
        TaskSourceRefreshOutcome::Failure {
            reason: TaskSourceFailure::ProviderUnavailable,
            retry_after_seconds: None,
        }
    }
}

impl JiraTaskSourceRefreshObserver {
    pub fn new() -> Result<Self, CoreError> {
        JiraCloudClient::new()
            .map(|client| Self { client })
            .map_err(|_| CoreError::Store("Jira Task Source client is unavailable".into()))
    }
}

impl TaskSourceRefreshObserver for JiraTaskSourceRefreshObserver {
    fn observe(
        &self,
        plan: &TaskSourceRefreshPlan,
        email: &str,
        api_token: &str,
    ) -> TaskSourceRefreshOutcome {
        match &plan.request {
            TaskSourceRefreshRequest::Jira(request) => self
                .client
                .search(request, JiraCredential { email, api_token })
                .map(TaskSourceRefreshOutcome::Success)
                .unwrap_or_else(TaskSourceRefreshOutcome::from),
            // Pull-request sources hold no Jira credential; they never reach
            // a Jira observer.
            TaskSourceRefreshRequest::PullRequests(_) => TaskSourceRefreshOutcome::Failure {
                reason: TaskSourceFailure::ProviderUnavailable,
                retry_after_seconds: None,
            },
        }
    }
}

fn task_source_failure_from(error: JiraSearchError) -> TaskSourceFailure {
    match error {
        JiraSearchError::InvalidSite | JiraSearchError::ScopeInvalid => {
            TaskSourceFailure::ScopeInvalid
        }
        JiraSearchError::Unauthorized => TaskSourceFailure::CredentialsInvalid,
        JiraSearchError::RateLimited { .. } => TaskSourceFailure::RateLimited,
        JiraSearchError::Unavailable => TaskSourceFailure::ProviderUnavailable,
        JiraSearchError::ResponseTooLarge => TaskSourceFailure::ResponseTooLarge,
        JiraSearchError::MalformedResponse => TaskSourceFailure::MalformedResponse,
    }
}

impl From<JiraSearchError> for TaskSourceRefreshOutcome {
    fn from(error: JiraSearchError) -> Self {
        let retry_after_seconds = match &error {
            JiraSearchError::RateLimited {
                retry_after_seconds,
            } => *retry_after_seconds,
            _ => None,
        };
        let reason = task_source_failure_from(error);
        Self::Failure {
            reason,
            retry_after_seconds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_observer_keeps_daemon_fallback_typed() {
        let outcome = UnavailableTaskSourceRefreshObserver.observe(
            &TaskSourceRefreshPlan {
                source_id: "source-1".into(),
                generation: 1,
                request: TaskSourceRefreshRequest::Jira(termloop_providers::JiraSearchRequest {
                    site_base_url: "https://example.atlassian.net".into(),
                    scope: termloop_providers::JiraSearchScope::Jql(
                        "assignee = currentUser()".into(),
                    ),
                }),
            },
            "user@example.com",
            "token",
        );
        assert_eq!(
            outcome,
            TaskSourceRefreshOutcome::Failure {
                reason: TaskSourceFailure::ProviderUnavailable,
                retry_after_seconds: None,
            }
        );
    }
}
