use termloop_core::SkillCatalogPlan;

pub(in crate::app::control) fn platform_scope(
    plan: &SkillCatalogPlan,
) -> termloop_platform::SkillCatalogScope {
    match (plan.project_directory(), plan.project_name()) {
        (Some(directory), Some(name)) => {
            termloop_platform::SkillCatalogScope::project(directory, name)
        }
        _ => termloop_platform::SkillCatalogScope::global(),
    }
}
