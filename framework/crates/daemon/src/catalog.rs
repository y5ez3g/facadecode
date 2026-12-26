//! The CLIs this build knows, as the program that runs this daemon registered them.

use facade_kernel::catalog::{Catalog, Cli};

/// Every CLI.
pub(crate) fn catalog() -> &'static Catalog {
    #[cfg(test)]
    facade_drivers::catalog().install();
    Catalog::installed()
}

/// The CLI with this rule name. None for a program without a rule, and for a rule this build does
/// not have. A rule that cannot be read counts as none here too, which only a broken build has.
pub(crate) fn cli(rule: Option<&str>) -> Option<&'static Cli> {
    catalog().get(rule?).ok().flatten()
}
