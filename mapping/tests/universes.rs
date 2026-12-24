//! The sheet of every universe loads (rule 2).

use std::path::Path;

use worldsim_mapping::{ActionSheet, LoadError};

#[test]
fn both_universes_load() -> Result<(), LoadError> {
    let universes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../universes");
    for universe in ["urban", "medieval"] {
        ActionSheet::load(&universes.join(universe).join("mapping/actions.toml"))?;
    }
    Ok(())
}
