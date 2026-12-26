//! The scripts of a request and of its parents, and whether they may run (architecture 7.4).

use api_core::json::Value;
use api_core::model::{ScriptWhen, script_of};
use std::fmt;
use std::sync::Arc;

/// When a script runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    PreRequest,
    PostResponse,
}

impl Phase {
    /// The name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::PreRequest => "Pre-request",
            Self::PostResponse => "Post-response",
        }
    }

    /// The name in a collection file.
    pub fn listen(self) -> &'static str {
        match self {
            Self::PreRequest => "prerequest",
            Self::PostResponse => "test",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OwnerKind {
    Collection,
    Folder,
    Request,
}

/// The collection, folder or request that holds a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub kind: OwnerKind,
    pub id: String,
    pub name: String,
}

/// The mark of one collection, folder or request, as the Store keeps it. A folder or request
/// without a mark of its own is `Trusted`: the marks above it decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    Untrusted,
}

/// One step on the way from a collection to a request.
#[derive(Clone, Copy)]
pub struct PathElement<'a> {
    pub kind: OwnerKind,
    pub id: &'a str,
    pub name: &'a str,
    /// Only `event` is read: `{"event": [{"listen": "test", "script": {"exec": [..]}}]}`.
    pub doc: &'a Value,
    pub trust: Trust,
}

/// A script that is switched on and not empty.
#[derive(Clone)]
pub struct Script {
    pub owner: Arc<Owner>,
    pub phase: Phase,
    pub source: Arc<str>,
    /// `script.id` of the file.
    pub(crate) id: Option<Arc<str>>,
}

/// Without the source, which can hold a token.
impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Script")
            .field("owner", &self.owner)
            .field("phase", &self.phase)
            .field("bytes", &self.source.len())
            .finish_non_exhaustive()
    }
}

/// The scripts of one collection, folder or request, in the order of the file. This is also what
/// the Trust dialog lists.
pub fn scripts_of(element: &PathElement<'_>) -> Vec<Script> {
    let owner = Arc::new(Owner {
        kind: element.kind,
        id: element.id.to_owned(),
        name: element.name.to_owned(),
    });
    let events = element.doc.get("event").and_then(Value::as_array);
    let script = |event: &Value| {
        // A review of scripts reads them with the same function.
        let script = script_of(event)?;
        let id = event.get("script").and_then(|script| script.get("id"));
        Some(Script {
            owner: owner.clone(),
            phase: match script.when {
                ScriptWhen::PreRequest => Phase::PreRequest,
                ScriptWhen::PostResponse => Phase::PostResponse,
            },
            source: script.text.into(),
            id: id.and_then(Value::as_str).map(Into::into),
        })
    };
    events.into_iter().flatten().filter_map(script).collect()
}

/// The scripts that a send of one request would run. They cannot run in this form: see
/// [`ScriptSet::approve`].
#[derive(Clone, Debug, Default)]
pub struct ScriptSet {
    path: Vec<Arc<Owner>>,
    scripts: Vec<Script>,
    untrusted: Vec<Arc<Owner>>,
}

impl ScriptSet {
    /// `path` starts at the collection, goes through every folder from outside to inside, and
    /// ends at the request. A draft without a collection is a path of one.
    pub fn of_path(path: &[PathElement<'_>]) -> Self {
        let mut set = Self::default();
        for element in path {
            let owner = Arc::new(Owner {
                kind: element.kind,
                id: element.id.to_owned(),
                name: element.name.to_owned(),
            });
            set.scripts.extend(scripts_of(element));
            if element.trust == Trust::Untrusted {
                set.untrusted.push(owner.clone());
            }
            set.path.push(owner);
        }
        set
    }

    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    /// In the order in which they run, for each phase.
    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }

    /// Whether both sets run the same code. A tab from History needs this: when its scripts
    /// differ from those of the item now, the mark of the history entry counts.
    pub fn same_code(&self, other: &Self) -> bool {
        let code = |s: &Self| -> Vec<(Phase, Arc<str>)> {
            let of = |script: &Script| (script.phase, script.source.clone());
            s.scripts.iter().map(of).collect()
        };
        code(self) == code(other)
    }

    /// The only way to a [`TrustedScripts`]. Every element of the path must be trusted. A set
    /// without scripts is always approved, because there is nothing to run.
    pub fn approve(self) -> Result<TrustedScripts, UntrustedScripts> {
        if self.untrusted.is_empty() || self.scripts.is_empty() {
            Ok(TrustedScripts {
                path: self.path.into(),
                scripts: self.scripts.into(),
            })
        } else {
            Err(UntrustedScripts(self))
        }
    }
}

/// Scripts that may run. There is no other way to get one than [`ScriptSet::approve`], so a
/// caller cannot forget to ask.
#[derive(Clone, Debug)]
pub struct TrustedScripts {
    path: Arc<[Arc<Owner>]>,
    scripts: Arc<[Script]>,
}

impl TrustedScripts {
    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }

    pub(crate) fn of_phase(&self, phase: Phase) -> Vec<Script> {
        let scripts = self.scripts.iter().filter(|s| s.phase == phase);
        scripts.cloned().collect()
    }

    /// The names from the collection down to the request, for `pm.execution.location`.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.path.iter().map(|owner| owner.name.as_str())
    }

    pub(crate) fn request(&self) -> Option<&Owner> {
        let last = self.path.last().map(Arc::as_ref);
        last.filter(|owner| owner.kind == OwnerKind::Request)
    }
}

/// Scripts that need a review first. The request can still be sent without them.
#[derive(Clone, Debug)]
pub struct UntrustedScripts(ScriptSet);

impl UntrustedScripts {
    /// The elements that carry a mark, from outside to inside. The Trust dialog is about the
    /// first one.
    pub fn owners(&self) -> &[Arc<Owner>] {
        &self.0.untrusted
    }

    pub fn scripts(&self) -> &[Script] {
        &self.0.scripts
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use api_core::json::parse;

    fn element<'a>(
        kind: OwnerKind,
        name: &'a str,
        doc: &'a Value,
        trust: Trust,
    ) -> PathElement<'a> {
        PathElement {
            kind,
            id: name,
            name,
            doc,
            trust,
        }
    }

    #[test]
    fn every_form_of_a_script() {
        let doc = parse(
            r#"{"event": [
                {"listen": "test", "script": {"id": "s1", "exec": ["a", "b", null, 5]}},
                {"listen": "test", "script": {"exec": "x\r\ny"}},
                {"listen": "prerequest", "script": "direct"},
                {"listen": "prerequest", "script": ["one", "two"]},
                {"listen": "test", "disabled": true, "script": {"exec": ["off"]}},
                {"listen": "test", "script": {"exec": [" ", ""]}},
                {"listen": "test", "script": {"src": "a.js", "exec": ["not run by Postman"]}},
                {"listen": "test"}, {"listen": "other", "script": "x"}, {"script": "x"}, 5, null
            ]}"#,
        )
        .unwrap();
        let found = scripts_of(&element(OwnerKind::Request, "r", &doc, Trust::Trusted));
        let found: Vec<_> = found.iter().map(|s| (s.phase, s.source.as_ref())).collect();
        assert_eq!(
            found,
            [
                (Phase::PostResponse, "a\nb\n\n5"),
                (Phase::PostResponse, "x\ny"),
                (Phase::PreRequest, "direct"),
                (Phase::PreRequest, "one\ntwo"),
            ]
        );
        let none = parse(r#"{"event": {"listen": "test"}}"#).unwrap();
        assert!(scripts_of(&element(OwnerKind::Request, "r", &none, Trust::Trusted)).is_empty());
    }

    #[test]
    fn one_mark_on_the_path_stops_all_scripts() {
        let doc = |code: &str| {
            parse(&format!(
                r#"{{"event": [{{"listen": "test", "script": "{code}"}}]}}"#
            ))
            .unwrap()
        };
        let (c, f, r, empty) = (doc("c"), doc("f"), doc("r"), parse("{}").unwrap());
        let path = |marks: [Trust; 3]| {
            ScriptSet::of_path(&[
                element(OwnerKind::Collection, "C", &c, marks[0]),
                element(OwnerKind::Folder, "F", &f, marks[1]),
                element(OwnerKind::Request, "R", &r, marks[2]),
            ])
        };
        use Trust::{Trusted as T, Untrusted as U};
        let all = path([T, T, T]).approve().unwrap();
        let order: Vec<_> = all.scripts().iter().map(|s| s.source.as_ref()).collect();
        assert_eq!(order, ["c", "f", "r"]);
        assert_eq!(all.names().collect::<Vec<_>>(), ["C", "F", "R"]);
        assert_eq!(all.request().map(|o| o.id.as_str()), Some("R"));
        for (marks, first) in [
            ([U, T, T], "C"),
            ([T, U, T], "F"),
            ([T, T, U], "R"),
            ([T, U, U], "F"),
        ] {
            let refused = path(marks).approve().unwrap_err();
            assert_eq!(refused.owners()[0].name, first);
            assert_eq!(refused.scripts().len(), 3);
        }
        // Without scripts there is nothing to approve.
        let set = ScriptSet::of_path(&[element(OwnerKind::Request, "R", &empty, U)]);
        assert!(set.approve().unwrap().is_empty());
        assert!(path([T, T, T]).same_code(&path([U, U, U])));
        assert!(!path([T, T, T]).same_code(&ScriptSet::default()));
    }

    #[test]
    fn debug_output_has_no_source() {
        let doc = parse(r#"{"event": [{"listen": "test", "script": "token-123"}]}"#).unwrap();
        let set = ScriptSet::of_path(&[element(OwnerKind::Request, "R", &doc, Trust::Trusted)]);
        assert!(!format!("{set:?}").contains("token-123"));
    }
}
