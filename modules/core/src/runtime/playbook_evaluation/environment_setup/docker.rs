//! Who gets a Docker of its own: the Project's setups and jobs, by what the
//! server found, what a setup proved, and what a person decided.

use serde_json::{Value, json};
use termloop_domain::{
    AgentDocker, AgentDockerNeed, AgentDockerNeedKind as Kind, AgentDockerRule as Rule,
};

use crate::{CoreError, CoreRuntime, required_string};

fn found(need: &AgentDockerNeed) -> String {
    let what = match need.kind {
        Kind::Compose => "a Compose file",
        Kind::Testcontainers => "tests that use Testcontainers",
        Kind::Aspire => "a .NET Aspire host",
        Kind::Dockerfile => "a Dockerfile among its tests",
    };
    format!("The repository has {what} ({}).", need.file)
}

fn explanation(docker: &AgentDocker) -> String {
    let need = docker.need.as_ref().map(found);
    let text = match (docker.is_on(), docker.chosen) {
        (true, Some(_)) => "An admin turned it on.",
        (true, None) => {
            "The server turned it on, because the setup worked with it. An admin can turn it off."
        }
        (false, Some(_)) => "An admin turned it off, and it stays off.",
        (false, None) => match docker.rule() {
            Rule::AdminDecides => {
                "The repository is public, or GitHub does not say, so an admin decides."
            }
            Rule::NotNeeded => "Nothing in the repository seems to need it.",
            _ if !docker.is_tried => {
                "The server tries it while it prepares the Project, and turns it on when that works."
            }
            _ => "The setup worked without it.",
        },
    };
    let mut all = need
        .into_iter()
        .chain([text.to_owned()])
        .collect::<Vec<_>>();
    if docker.did_not_start && docker.chosen != Some(false) {
        all.push("The server's container engine could not start one at the last setup.".into());
    }
    all.join(" ")
}

fn status(docker: &AgentDocker) -> Value {
    let mut status = json!({ "on": docker.is_on(), "explanation": explanation(docker) });
    if docker.chosen.is_some() {
        status["decidedBy"] = json!("person");
    } else if docker.is_on() {
        status["decidedBy"] = json!("server");
    }
    if let Some(need) = &docker.need {
        status["need"] = json!({ "kind": need.kind, "file": need.file });
    }
    if docker.rule() == Rule::AdminDecides {
        status["asks"] = json!(true);
    }
    status
}

impl CoreRuntime {
    fn docker_of(&self, project_id: &str) -> AgentDocker {
        self.automation_of(project_id).docker
    }

    pub(crate) fn gives_docker_to_jobs(&self, project_id: &str) -> bool {
        self.docker_of(project_id).is_on()
    }

    /// `None` where the server prepares nothing by itself.
    pub(crate) fn agent_docker_status(&self, project_id: &str) -> Option<Value> {
        self.run_containers()
            .filter(|runtime| runtime.manages(project_id))
            .map(|_| status(&self.docker_of(project_id)))
    }
    pub fn set_agent_docker(&mut self, params: &Value) -> Result<Value, CoreError> {
        let project_id = required_string(params, "projectId")?;
        let on = params["on"]
            .as_bool()
            .ok_or_else(|| CoreError::InvalidParams("on".into()))?;
        if !self.project_exists(&project_id) {
            return Err(CoreError::NotFound);
        }
        let mut automation = self.automation_of(&project_id);
        automation.docker.choose(on);
        let shown = status(&automation.docker);
        self.keep_automation(automation)?;
        Ok(json!({"agentDocker":shown}))
    }
}
