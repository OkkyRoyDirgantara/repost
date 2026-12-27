//! Every recording of postman-runtime, with the small client of these tests: it writes requests
//! like the runtime, so what arrives at the server is compared to the byte.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use script_common::golden::{self, Client};
use script_common::server::EchoServer;
use std::sync::Arc;

macro_rules! recordings {
    ($($name:ident)*) => {
        $(#[tokio::test(flavor = "multi_thread")]
        async fn $name() {
            compare(&stringify!($name).replace('_', "-")).await;
        })*

        #[test]
        fn every_recording_is_compared() {
            let mut names = vec![$(stringify!($name).replace('_', "-")),*];
            names.sort();
            assert_eq!(names, golden::recordings());
        }
    };
}

recordings! {
    levels errors error_values skip scopes changes requests cookies legacy forms visualizer api services
}

async fn compare(name: &str) {
    let client = Client::Small(Arc::default());
    golden::compare(name, &client, &EchoServer::start()).await;
}
