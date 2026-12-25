use termloop_core::{DAEMON_PRODUCT_VARIABLE, DaemonProduct};

pub(super) fn from_environment() -> Result<DaemonProduct, String> {
    let value = std::env::var_os(DAEMON_PRODUCT_VARIABLE);
    DaemonProduct::from_setting(
        value
            .as_deref()
            .map(|value| value.to_string_lossy())
            .as_deref(),
    )
}

#[cfg(test)]
mod tests;
