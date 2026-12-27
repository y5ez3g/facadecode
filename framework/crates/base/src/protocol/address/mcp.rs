//! Earlier address spellings retained for existing references and saved formats.

use super::compact_id;

/// Selects this machine by its full ID without hyphens.
pub fn exact_machine_selector(machine_id: &str) -> String {
    format!("id:{}", compact_id(machine_id))
}
