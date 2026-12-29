#[path = "support/mod.rs"]
mod support;

use std::path::PathBuf;

use support::golden::{outside_repository, repository};

#[test]
fn output_guard_rejects_repository_paths_and_dot_dot_tails() {
    let repo = repository();
    for inside in [
        repo.clone(),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        repo.join("not-created/report"),
        repo.join("hwp-core/../not-created/report"),
    ] {
        assert!(outside_repository(&inside).is_err(), "{inside:?}");
    }
    for outside in [
        repo.join("../private-report"),
        std::env::temp_dir().join("hwp-private-output"),
    ] {
        assert!(outside_repository(&outside).is_ok(), "{outside:?}");
    }
}
