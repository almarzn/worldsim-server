//! The real workspace follows the rules.

use std::path::Path;

use worldsim_harness::{LoadError, check, load};

#[test]
fn workspace_follows_the_rules() -> Result<(), LoadError> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let violations: Vec<String> = check(&load(&root)?)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(violations.is_empty(), "\n{}\n", violations.join("\n"));
    Ok(())
}
