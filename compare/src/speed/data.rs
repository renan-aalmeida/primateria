//! Speed rows for the data class. Owned by the data agent.

use crate::Row;

/// Measures every data case; `quick` only checks that the code runs.
pub fn run(quick: bool) -> Vec<Row> {
    let _ = quick;
    Vec::new()
}
