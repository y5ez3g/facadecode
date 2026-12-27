//! The CLIs this build knows, as the program that runs this daemon registered them.

use facade_kernel::catalog::{self as installed, Catalog, Cli};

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
