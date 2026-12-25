//! Project-scoped command configurations.

use crate::{CoreError, CoreRuntime, required_string, store_error};
use serde::Deserialize;
use serde_json::{Value, json};
use termloop_domain::{
    RunConfiguration, RunConfigurationEnvVar, RunConfigurationKind, RunSetupPolicy,
};
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunConfigurationInput {
    name: String,
    kind: RunConfigurationKind,
    command: String,
    working_directory: String,
    env: Vec<RunConfigurationEnvVar>,
    setup_command: Option<String>,
    setup_policy: RunSetupPolicy,
    url_auto_detect: bool,
    fallback_urls: Vec<String>,
    auto_open_first_url: bool,
    expected_revision: u64,
}

impl CoreRuntime {
    pub(crate) fn create_run_configuration(&mut self, params: Value) -> Result<Value, CoreError> {
        let project_id = required_string(&params, "projectId")?;
        if !self.project_exists(&project_id) {
            return Err(CoreError::NotFound);
        }
        let input = parse_configuration_input(params, None)?;
        let configuration = RunConfiguration {
            id: termloop_platform::generate_opaque_id(),
            project_id,
            name: input.name,
            kind: input.kind,
            command: input.command,
            working_directory: input.working_directory,
            env: input.env,
            setup_command: input.setup_command,
            setup_policy: input.setup_policy,
            url_auto_detect: input.url_auto_detect,
            fallback_urls: input.fallback_urls,
            auto_open_first_url: input.auto_open_first_url,
            generation: 1,
            updated_at_epoch_ms: termloop_platform::current_epoch_ms(),
        };
        let configuration = self
            .store
            .set_run_configuration(
                &self.write_authority,
                configuration,
                input.expected_revision,
            )
            .map_err(store_error)?;
        Ok(json!({
            "configuration": configuration,
            "stateRevision": self.store.revision(),
        }))
    }

    pub(crate) fn update_run_configuration(&mut self, params: Value) -> Result<Value, CoreError> {
        let configuration_id = required_string(&params, "configurationId")?;
        let current = self
            .store
            .run_configurations()
            .iter()
            .find(|configuration| configuration.id == configuration_id)
            .cloned();
        let input = parse_configuration_input(
            params,
            current.as_ref().map(|current| current.name.as_str()),
        )?;
        let current = current.ok_or(CoreError::NotFound)?;
        let mut configuration = RunConfiguration {
            id: current.id.clone(),
            project_id: current.project_id.clone(),
            name: input.name,
            kind: input.kind,
            command: input.command,
            working_directory: input.working_directory,
            env: input.env,
            setup_command: input.setup_command,
            setup_policy: input.setup_policy,
            url_auto_detect: input.url_auto_detect,
            fallback_urls: input.fallback_urls,
            auto_open_first_url: input.auto_open_first_url,
            generation: current.generation,
            updated_at_epoch_ms: current.updated_at_epoch_ms,
        };
        if configuration == current {
            if input.expected_revision != self.store.revision() {
                return Err(CoreError::RevisionConflict);
            }
            return Ok(json!({
                "configuration": current,
                "stateRevision": self.store.revision(),
            }));
        }
        configuration.generation = current
            .generation
            .checked_add(1)
            .ok_or_else(|| CoreError::InvalidParams("configurationId".into()))?;
        configuration.updated_at_epoch_ms = termloop_platform::current_epoch_ms();
        let configuration = self
            .store
            .set_run_configuration(
                &self.write_authority,
                configuration,
                input.expected_revision,
            )
            .map_err(store_error)?;
        Ok(json!({
            "configuration": configuration,
            "stateRevision": self.store.revision(),
        }))
    }

    pub(crate) fn project_checkout_path(&self, project_id: &str) -> Result<String, CoreError> {
        self.store
            .projects()
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| project.folder_path.clone())
            .ok_or(CoreError::NotFound)
    }
}

fn parse_configuration_input(
    mut params: Value,
    stored_name: Option<&str>,
) -> Result<RunConfigurationInput, CoreError> {
    if let Some(object) = params.as_object_mut() {
        object.remove("projectId");
        object.remove("configurationId");
    }
    let mut input: RunConfigurationInput = serde_json::from_value(params)
        .map_err(|_| CoreError::InvalidParams("runConfiguration".into()))?;
    input.name = crate::kept_or_display_name("name", &input.name, stored_name)?;
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configuration_input() -> Value {
        json!({
            "name": "Dev server",
            "kind": "devServer",
            "command": "pnpm dev",
            "workingDirectory": ".",
            "env": [],
            "setupCommand": null,
            "setupPolicy": "oncePerWorktree",
            "urlAutoDetect": true,
            "fallbackUrls": [],
            "autoOpenFirstUrl": false,
            "expectedRevision": 0
        })
    }

    #[test]
    fn configuration_input_accepts_exact_create_or_update_identity() {
        let mut create = configuration_input();
        create["projectId"] = json!("project-1");
        assert!(parse_configuration_input(create, None).is_ok());

        let mut update = configuration_input();
        update["configurationId"] = json!("run-1");
        assert!(parse_configuration_input(update, None).is_ok());

        let mut unknown = configuration_input();
        unknown["surprise"] = json!(true);
        assert!(parse_configuration_input(unknown, None).is_err());
    }
}
