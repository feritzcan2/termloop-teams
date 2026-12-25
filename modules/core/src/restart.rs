use crate::{CoreError, store_error};
use termloop_store::{CoreWriteAuthority, Store};

/// Settles what an earlier Teams daemon was in the middle of.
pub(crate) fn prepare_store(
    store: &mut Store,
    write_authority: &CoreWriteAuthority,
) -> Result<(), CoreError> {
    let now = termloop_platform::current_epoch_ms();
    store
        .interrupt_playbook_fixer_runs_on_restart(write_authority, now)
        .map_err(store_error)?;
    store
        .settle_agent_work_on_restart(write_authority, now)
        .map_err(store_error)?;
    store
        .settle_workflow_assistant_on_restart(write_authority)
        .map_err(store_error)?;
    store
        .settle_requests_on_restart(write_authority)
        .map_err(store_error)?;
    store
        .settle_outside_actions_on_restart(write_authority, now)
        .map_err(store_error)?;
    store
        .interrupt_environment_setups_on_restart(write_authority, now)
        .map_err(store_error)?;
    store
        .interrupt_step_helps_on_restart(write_authority, now)
        .map_err(store_error)?;
    crate::runtime::outside_action::sweep_leftover_directories(store.state_directory());
    Ok(())
}

#[cfg(test)]
mod tests;
