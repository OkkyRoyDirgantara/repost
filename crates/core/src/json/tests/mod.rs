//! The tests of the spike `json-tree`, plus JSONTestSuite and recorded answers of Node.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod edge_cases;
mod properties;
mod suite;

use std::path::PathBuf;

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/json/testdata")
}
