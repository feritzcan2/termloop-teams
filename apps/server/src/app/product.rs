/// Older installers set this explicitly. Reject a misconfigured service before opening state.
pub(super) fn validate_environment() -> Result<(), String> {
    if let Some(value) = std::env::var_os("TERMLOOP_PRODUCT")
        && value != "teams"
    {
        return Err(format!(
            "TERMLOOP_PRODUCT must be teams, not '{}'",
            value.to_string_lossy().escape_debug()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
