//! The CLIs this build knows, as the program that runs this daemon registered them.

use facade_kernel::interface::catalog::{Catalog, Cli};

/// Every CLI. A test that comes first installs them.
pub(crate) fn catalog() -> &'static Catalog {
    #[cfg(test)]
    facade_drivers::catalog().install();
    Catalog::installed()
}

/// The CLI with this rule name, as [`Catalog::cli_if_valid`] finds it.
pub(crate) fn cli_if_valid(rule: Option<&str>) -> Option<&'static Cli> {
    catalog().cli_if_valid(rule)
}

/// Whether a resume under `rule` starts a new session where the CLI saved none (LIFE-24).
pub(crate) fn renews_unsaved_session(rule: Option<&str>) -> bool {
    cli_if_valid(rule).is_some_and(Cli::renews_unsaved_session)
}
