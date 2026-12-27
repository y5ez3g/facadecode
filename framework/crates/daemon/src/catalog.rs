//! The CLIs this build knows, as the program that runs this daemon registered them.

use facade_kernel::rules::catalog::{self as installed, Catalog, Cli};

/// Every CLI. A test that comes first installs them.
pub(crate) fn catalog() -> &'static Catalog {
    #[cfg(test)]
    facade_drivers::catalog().install();
    installed::catalog()
}

/// The CLI with this rule name, as [`installed::cli`] finds it.
pub(crate) fn cli(rule: Option<&str>) -> Option<&'static Cli> {
    catalog();
    installed::cli(rule)
}

/// Whether a resume under `rule` starts a new session where the CLI saved none (LIFE-24).
pub(crate) fn renews_unsaved_session(rule: Option<&str>) -> bool {
    cli(rule).is_some_and(facade_kernel::rules::session::renews_unsaved_session)
}
