//! Every conformance case in `conformance/` (copied from cute) must pass.

use cute_engine::conformance::{case_files, check_file};
use std::path::Path;

#[test]
fn conformance_cases() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let files = case_files(&dir).expect("the conformance folder");
    assert!(
        files.len() >= 15,
        "only {} cases found in {}",
        files.len(),
        dir.display()
    );
    let failures: Vec<String> = files.iter().filter_map(|f| check_file(f).err()).collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n\n{}",
        failures.len(),
        files.len(),
        failures.join("\n\n")
    );
}
