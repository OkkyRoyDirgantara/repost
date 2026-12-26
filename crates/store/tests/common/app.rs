//! A running app with a keychain in memory, for tests that go through the handle only.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use api_core::json::{self, Value};
use api_formats::import::{CollectionFile, Content, Limits, from_text};
use api_formats::variables::VariableFile;
use api_store::{
    ExportDocument, ExportSource, ItemId, Running, StoreHandle, VariableEdit, VariableOwner,
    VariableRow, VariableValue, new_id,
};

use super::{FakeKeychain, Mood, folder, start, start_unlocked};

pub struct App {
    pub dir: tempfile::TempDir,
    pub keys: Arc<FakeKeychain>,
    running: Option<Running>,
    pub workspace: String,
}

impl App {
    pub fn new() -> Self {
        let (dir, keys) = (folder(), Arc::new(FakeKeychain::default()));
        let running = start_unlocked(dir.path(), &keys);
        Self {
            workspace: running.startup.workspace_id.clone(),
            running: Some(running),
            dir,
            keys,
        }
    }

    /// The keychain refuses until [`unlock`](Self::unlock).
    pub fn locked() -> Self {
        let (dir, keys) = (folder(), Arc::new(FakeKeychain::default()));
        keys.set_mood(Mood::Refuses);
        let running = start(dir.path());
        running.store.unlock_secrets(keys.clone()).wait().unwrap();
        Self {
            workspace: running.startup.workspace_id.clone(),
            running: Some(running),
            dir,
            keys,
        }
    }

    pub fn unlock(&self) {
        self.keys.set_mood(Mood::Works);
        self.store()
            .unlock_secrets(self.keys.clone())
            .wait()
            .unwrap();
    }

    pub fn store(&self) -> &StoreHandle {
        &self.running.as_ref().unwrap().store
    }

    pub fn quit(&mut self) {
        let running = self.running.take().unwrap();
        running.store.shutdown().unwrap();
    }

    pub fn restart(&mut self) {
        self.quit();
        self.running = Some(start_unlocked(self.dir.path(), &self.keys));
    }

    pub fn run(&self, sql: &'static str) {
        let run = self.store().wait(move |s| Ok(s.conn.execute_batch(sql)?));
        run.expect(sql);
    }

    pub fn globals(&self) -> VariableOwner {
        let environments = self.store().environments(&*self.workspace).wait().unwrap();
        VariableOwner::Environment(environments.globals)
    }

    pub fn active(&self) -> Option<String> {
        let environments = self.store().environments(&*self.workspace).wait();
        environments.unwrap().active
    }

    pub fn environment(&self, name: &str) -> String {
        let row = self.store().create_environment(&*self.workspace, name);
        row.wait().unwrap().id
    }

    pub fn change(&self, owner: &VariableOwner, edit: VariableEdit) {
        let rows = self.store().change_variables(owner.clone(), vec![edit]);
        rows.wait().unwrap();
    }

    pub fn add(&self, owner: &VariableOwner, key: &str, value: &str, secret: bool) -> String {
        let id = new_id();
        let edit = VariableEdit::Add {
            id: id.clone(),
            key: key.into(),
            value: value.into(),
            secret,
        };
        self.change(owner, edit);
        id
    }

    pub fn rows(&self, owner: &VariableOwner) -> Vec<VariableRow> {
        self.store().variables(owner.clone()).wait().unwrap()
    }

    /// The only row with this key.
    pub fn row(&self, owner: &VariableOwner, key: &str) -> VariableRow {
        let mut rows = self.rows(owner);
        rows.retain(|row| row.key == key);
        assert_eq!(rows.len(), 1, "{key}");
        rows.pop().unwrap()
    }

    pub fn set(&self, owner: &VariableOwner, key: &str, value: &str) {
        let (id, value) = (self.row(owner, key).id, value.to_owned());
        self.change(owner, VariableEdit::Value { id, value });
    }

    pub fn open(&self, value: &VariableValue) -> String {
        match value {
            VariableValue::Text(text) => text.clone(),
            VariableValue::Secret(id) => {
                let secret = self.store().open_secret(&**id).wait().unwrap();
                secret.as_str().to_owned()
            }
        }
    }

    /// `key=value` for each row, with the value that counts and `*` after a secret.
    pub fn table(&self, owner: &VariableOwner) -> Vec<String> {
        let rows = self.rows(owner).into_iter();
        let line = |row: VariableRow| {
            let value = row.value().map(|value| self.open(value));
            let star = if row.secret { "*" } else { "" };
            format!("{}{star}={}", row.key, value.as_deref().unwrap_or("(none)"))
        };
        rows.map(line).collect()
    }

    pub fn export(&self, source: ExportSource) -> ExportDocument {
        self.store().export_document(source).wait().unwrap()
    }

    pub fn collection_names(&self) -> Vec<String> {
        let trees = self.store().sidebar(&*self.workspace).wait().unwrap();
        let names = trees.into_iter().map(|tree| tree.collection.name);
        names.collect()
    }

    pub fn environment_names(&self) -> Vec<String> {
        let environments = self.store().environments(&*self.workspace).wait().unwrap();
        environments.list.into_iter().map(|row| row.name).collect()
    }
}

pub fn collection_file(text: &str) -> CollectionFile {
    match from_text(text, &Limits::default()).expect("file").content {
        Content::Collection(file) => file,
        other => panic!("not a collection: {other:?}"),
    }
}

pub fn variable_file(text: &str) -> VariableFile {
    match from_text(text, &Limits::default()).expect("file").content {
        Content::Variables(file) => file,
        other => panic!("no variables: {other:?}"),
    }
}

pub fn parse(text: &str) -> Value {
    json::parse(text).unwrap()
}

/// A collection with these items and other members.
pub fn collection_text(name: &str, items: &str, more: &str) -> String {
    format!(
        r#"{{"info":{{"_postman_id":"file-id","name":"{name}","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}},"item":[{items}]{more}}}"#
    )
}

pub fn collection_id(item: Option<ItemId>) -> String {
    match item {
        Some(ItemId::Collection(id)) => id,
        other => panic!("not a collection: {other:?}"),
    }
}

pub fn environment_id(item: Option<ItemId>) -> String {
    match item {
        Some(ItemId::Environment(id)) => id,
        other => panic!("not an environment: {other:?}"),
    }
}
