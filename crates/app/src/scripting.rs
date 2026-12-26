//! Scripts of a send: what the store knows about them in the form that the engine takes, and
//! what they changed on its way back.
//!
//! Only this file turns a mark of the store into the permission to run a script, and it asks
//! nothing but [`SendOrigin::trust`](api_store::SendOrigin), which counts every parent.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use api_core::json::Value;
use api_engine::ScriptSetup;
use api_scripts::{
    OwnerKind, PathElement, Phase, ScriptHosts, ScriptScopes, ScriptSet, ScriptVariable, Trust,
    TrustedScripts, VariableAction, VariableChange, VariableScope, VariableTable, VariableValue,
};
use api_store::{ScriptChange, ScriptTable, ScriptTables, ScriptValue, SendContext, VariableOwner};
use api_ui_kit::model::tabs::TabId;
use tokio::runtime::Handle;

/// The processes that scripts run in. Cheap to clone; all clones share the one that is ready.
#[derive(Clone, Default)]
pub struct Hosts {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    /// Made in the first task that needs it, because it belongs to the runtime of the tasks.
    hosts: OnceLock<ScriptHosts>,
    program: OnceLock<PathBuf>,
    /// The open tabs whose scripts may run.
    tabs: Mutex<HashSet<TabId>>,
}

impl Hosts {
    /// Another program than the one beside the app, for a test.
    #[cfg(any(test, feature = "testkit"))]
    pub fn use_program(&self, program: PathBuf) {
        let _ = self.inner.program.set(program);
    }

    /// Only inside a task.
    fn get(&self) -> &ScriptHosts {
        self.inner.hosts.get_or_init(|| {
            let runtime = Handle::current();
            match self.inner.program.get() {
                Some(program) => ScriptHosts::with_program(runtime, program.clone()),
                None => ScriptHosts::new(runtime),
            }
        })
    }

    fn change(&self, change: impl FnOnce(&mut HashSet<TabId>)) -> bool {
        let tabs = self.inner.tabs.lock();
        let mut tabs = tabs.unwrap_or_else(PoisonError::into_inner);
        change(&mut tabs);
        !tabs.is_empty()
    }

    /// While a tab with scripts is open, one process waits for its first script. Only inside
    /// a task.
    pub fn follow(&self, tab: TabId, runs_scripts: bool) {
        let wanted = self.change(|tabs| {
            if runs_scripts {
                tabs.insert(tab);
            } else {
                tabs.remove(&tab);
            }
        });
        if wanted || self.inner.hosts.get().is_some() {
            self.get().keep_ready(wanted);
        }
    }

    pub fn forget(&self, gone: impl Fn(TabId) -> bool) {
        let wanted = self.change(|tabs| tabs.retain(|tab| !gone(*tab)));
        if !wanted && let Some(hosts) = self.inner.hosts.get() {
            hosts.keep_ready(false);
        }
    }
}

/// The scripts of one send.
pub enum Scripts {
    None,
    /// There are some, and they may not run.
    Off,
    On(Box<Ready>),
}

pub struct Ready {
    scripts: TrustedScripts,
    scopes: ScriptScopes,
    cookie_domains: Vec<String>,
    has_tests: bool,
}

impl Scripts {
    pub fn of(context: &SendContext) -> Self {
        let trust = match context.origin.trust {
            api_store::Trust::Trusted => Trust::Trusted,
            api_store::Trust::Untrusted => Trust::Untrusted,
        };
        let name = context.item.get("name").and_then(Value::as_str);
        let parents = context.parents.iter().enumerate();
        let mut path: Vec<PathElement<'_>> = parents
            .map(|(at, parent)| PathElement {
                kind: match at {
                    0 => OwnerKind::Collection,
                    _ => OwnerKind::Folder,
                },
                id: parent.item.id(),
                name: &parent.name,
                doc: &parent.doc,
                trust,
            })
            .collect();
        path.push(PathElement {
            kind: OwnerKind::Request,
            id: context.origin.node_id.as_deref().unwrap_or_default(),
            name: name.unwrap_or_default(),
            doc: &context.item,
            trust,
        });
        let set = ScriptSet::of_path(&path);
        if set.is_empty() {
            return Self::None;
        }
        let is_test = |script: &api_scripts::Script| script.phase == Phase::PostResponse;
        let has_tests = set.scripts().iter().any(is_test);
        let Ok(scripts) = set.approve() else {
            return Self::Off;
        };
        let tables = &context.script_tables;
        Self::On(Box::new(Ready {
            scripts,
            scopes: ScriptScopes::new(
                tables.environment.as_ref().map(table),
                tables.collection.as_ref().map(table),
                table(&tables.globals),
            ),
            cookie_domains: context.script_domains.clone(),
            has_tests,
        }))
    }

    /// True if a script runs when the response is here.
    pub fn have_tests(&self) -> bool {
        matches!(self, Self::On(ready) if ready.has_tests)
    }

    /// For the engine. Only inside a task.
    pub fn setup(self, hosts: &Hosts) -> Option<ScriptSetup> {
        let Self::On(ready) = self else {
            return None;
        };
        Some(ScriptSetup {
            scripts: ready.scripts,
            scopes: ready.scopes,
            hosts: hosts.get().clone(),
            cookie_domains: ready.cookie_domains,
        })
    }
}

fn table(table: &ScriptTable) -> VariableTable {
    let rows = table.rows.iter().map(|row| ScriptVariable {
        key: row.key.clone(),
        value: VariableValue::from_json(&row.value).unwrap_or_else(|| VariableValue::string("")),
        enabled: row.enabled,
        secret: row.secret,
        locked: row.locked,
    });
    VariableTable {
        id: table.owner.id().to_owned(),
        name: table.name.clone(),
        rows: rows.collect(),
    }
}

/// The tables that the scripts of a send write to. They are those from when it began: another
/// environment that was chosen meanwhile is not changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owners {
    environment: Option<VariableOwner>,
    collection: Option<VariableOwner>,
    globals: VariableOwner,
}

impl Owners {
    pub fn of(tables: &ScriptTables) -> Self {
        let owner = |table: &ScriptTable| table.owner.clone();
        Self {
            environment: tables.environment.as_ref().map(owner),
            collection: tables.collection.as_ref().map(owner),
            globals: tables.globals.owner.clone(),
        }
    }

    /// For the store. Without an environment, what a script set in it ends with the send.
    pub fn changes(&self, changes: Vec<VariableChange>) -> Vec<ScriptChange> {
        let owned = changes.into_iter().filter_map(|change| {
            let owner = match change.scope {
                VariableScope::Environment => self.environment.clone()?,
                VariableScope::Collection => self.collection.clone()?,
                VariableScope::Globals => self.globals.clone(),
            };
            Some(ScriptChange {
                owner,
                key: change.key.to_string(),
                to: match change.action {
                    VariableAction::Set { value, secret } => ScriptValue::Set {
                        value: value.json().to_owned(),
                        secret,
                    },
                    VariableAction::Unset => ScriptValue::Unset,
                },
            })
        });
        owned.collect()
    }
}
