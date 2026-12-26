//! Shared by the tests of the snippets.
#![allow(dead_code)]

pub mod wire;

use std::fs::File;
use std::path::{Path, PathBuf};

use api_script_proto::{Kind, msg, read_frame, write_frame};
use api_scripts::process::{self, Helper};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_script-host"))
}

pub fn data(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snippets_data");
    folder.join(name)
}

/// The process in tool mode without the service around it, to give the generators requests that
/// the application would refuse.
pub struct Tool {
    pub helper: Helper,
    input: File,
    output: File,
}

impl Tool {
    pub fn start() -> Self {
        Self::with_memory(512 << 20)
    }

    pub fn with_memory(memory_limit: usize) -> Self {
        let mut helper = process::start(program()).unwrap();
        let mut input = helper.stdin.take().unwrap();
        let mut output = helper.stdout.take().unwrap();
        let init = msg::Init {
            mode: msg::Mode::Codegen,
            memory_limit,
            stack_limit: 8 << 20,
            initialize: None,
            native: true,
        };
        write_frame(&mut input, Kind::Init, &serde_json::to_vec(&init).unwrap()).unwrap();
        while read_frame(&mut output, |_| 1 << 20).unwrap().kind != Kind::Ready {}
        Self {
            helper,
            input,
            output,
        }
    }

    pub fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let question = json!({ "id": 1, "name": name, "args": args }).to_string();
        write_frame(&mut self.input, Kind::Tool, question.as_bytes()).unwrap();
        loop {
            let frame = read_frame(&mut self.output, |_| 64 << 20).unwrap();
            match frame.kind {
                Kind::ToolResult => {
                    let mut answer: Value = serde_json::from_slice(&frame.payload).unwrap();
                    return match answer.get_mut("value") {
                        Some(value) => Ok(value.take()),
                        None => Err(answer["error"].as_str().unwrap().to_owned()),
                    };
                }
                Kind::Fault => panic!("{}", String::from_utf8_lossy(&frame.payload)),
                _ => {}
            }
        }
    }

    pub fn convert(
        &mut self,
        id: &str,
        request: &Value,
        options: &Value,
    ) -> Result<String, String> {
        let snippet = self.call("convert", json!([id, request, options]))?;
        Ok(snippet.as_str().unwrap().to_owned())
    }
}

/// The start of the hash, as in the files of `tools/script-assets/reference.mjs`.
pub fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
