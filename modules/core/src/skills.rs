//! Resolve project scope for the skills used by configuration restore.
use std::path::{Path, PathBuf};

use crate::{CoreError, CoreRuntime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogPlan {
    project_directory: Option<PathBuf>,
    project_name: Option<String>,
}

impl SkillCatalogPlan {
    pub fn project_directory(&self) -> Option<&Path> {
        self.project_directory.as_deref()
    }

    pub fn project_name(&self) -> Option<&str> {
        self.project_name.as_deref()
    }
}

impl CoreRuntime {
    pub fn plan_skill_catalog(
        &self,
        project_id: Option<&str>,
    ) -> Result<SkillCatalogPlan, CoreError> {
        let Some(project_id) = project_id else {
            return Ok(SkillCatalogPlan {
                project_directory: None,
                project_name: None,
            });
        };
        let project = self
            .store
            .projects()
            .iter()
            .find(|project| project.id == project_id)
            .ok_or(CoreError::NotFound)?;
        Ok(SkillCatalogPlan {
            project_directory: Some(PathBuf::from(&project.folder_path)),
            project_name: Some(project.name.clone()),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use termloop_store::Store;
    use termloop_terminal::TerminalService;
    use uuid::Uuid;

    fn runtime() -> (CoreRuntime, PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "termloop-core-skills-{}-{}.json",
            std::process::id(),
            Uuid::new_v4()
        ));
        let authority = termloop_store::issue_core_write_authority_for_composition();
        let store = Store::open(&path).unwrap();
        (
            CoreRuntime::new(store, authority, TerminalService::default(), 1).unwrap(),
            path,
        )
    }

    #[test]
    fn catalog_plan_binds_only_a_known_project_without_writing_state() {
        let (mut runtime, state_path) = runtime();
        let project_directory =
            std::env::temp_dir().join(format!("skill-project-{}", Uuid::new_v4()));
        std::fs::create_dir(&project_directory).unwrap();
        let project = runtime
            .create_project(json!({ "name": "Skills", "folderPath": project_directory }))
            .unwrap();
        let revision = runtime.state_revision();

        let global = runtime.plan_skill_catalog(None).unwrap();
        assert!(global.project_directory().is_none());
        let scoped = runtime.plan_skill_catalog(project["id"].as_str()).unwrap();
        assert_eq!(scoped.project_name(), Some("Skills"));
        assert_eq!(
            scoped.project_directory(),
            Some(
                termloop_platform::canonical_existing_directory_path(&project_directory)
                    .unwrap()
                    .as_path()
            )
        );
        assert_eq!(runtime.state_revision(), revision);
        assert!(matches!(
            runtime.plan_skill_catalog(Some("missing")),
            Err(CoreError::NotFound)
        ));

        drop(runtime);
        let _ = std::fs::remove_file(state_path);
        let _ = std::fs::remove_dir(project_directory);
    }
}
