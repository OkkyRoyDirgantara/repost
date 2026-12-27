//! The recordings of postman-runtime again, this time with the engine of the application: it runs
//! the scripts around its request, sends those of `pm.sendRequest`, and keeps the cookies.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_engine::Engine;
use script_common::engine::Folder;
use script_common::golden::{self, Client};
use script_common::server::EchoServer;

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
    api_engine::init();
    let folder = Folder::new();
    let client = Client::Engine(Engine::new(folder.0.clone()));
    golden::compare(name, &client, &EchoServer::start()).await;
}
