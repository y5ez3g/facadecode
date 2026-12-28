//! Access to the CLI catalog installed by the host program.

use facade_kernel::interface::catalog::{Catalog, Cli};

/// Returns the installed catalog. In tests, the first call installs it if needed.
pub(crate) fn catalog() -> &'static Catalog {
    #[cfg(test)]
    facade_drivers::catalog().install();
    Catalog::installed()
}

/// The CLI with this rule name, as [`Catalog::cli_if_valid`] finds it.
pub(crate) fn cli_if_valid(rule: Option<&str>) -> Option<&'static Cli> {
    catalog().cli_if_valid(rule)
}
