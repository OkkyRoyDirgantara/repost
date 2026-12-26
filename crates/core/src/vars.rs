//! Variable lookup and `{{name}}` substitution (data model section 6).
//!
//! The rules are those of `lib/superstring` in `postman-collection` 5.3.1 (Apache-2.0), and the
//! tests compare the results with it. There is one difference: a name such as `{{toString}}` makes
//! the SDK throw an error, because it finds the function of the JavaScript object. Here it is a
//! variable that is not found.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::dynamic::{self, Dynamic, Generator};

/// How many times the whole text is filled again. A circular reference stops here.
pub const MAX_ROUNDS: usize = 19;

/// How many bytes variables may add to one field.
pub const MAX_GROWTH: usize = 10 * 1024 * 1024;

/// The longest preview, in bytes.
pub const PREVIEW_LIMIT: usize = 64 * 1024;

/// The longest name that the analysis puts together for `{{a-{{b}}}}`, in bytes.
const NAME_LIMIT: usize = 4 * 1024;

/// The most names in the chain of a circular reference.
const CHAIN_LIMIT: usize = 32;

/// How many places with a secret that refers to other variables one field may have. This only
/// limits memory: a real field has a few.
const MARK_LIMIT: usize = 1_000_000;

/// Stands for a part of a name that could show a secret.
const HIDDEN: &str = "***";

/// Scopes from the one that wins to the one that loses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Local,
    Data,
    Environment,
    Collection,
    Globals,
    Dynamic,
}

/// One row of a variable table with its effective value (local value if set, else shared value).
#[derive(Clone, PartialEq, Eq)]
pub struct Variable {
    pub key: String,
    pub value: String,
    pub enabled: bool,
    pub secret: bool,
    /// The value is stored, but cannot be read now. Nothing that uses it may be sent.
    pub locked: bool,
}

impl std::fmt::Debug for Variable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Values never reach a log (architecture section 13).
        f.debug_struct("Variable")
            .field("key", &self.key)
            .field("secret", &self.secret)
            .field("locked", &self.locked)
            .finish_non_exhaustive()
    }
}

/// The variable tables for one request. The rows are shared, so a copy is cheap.
#[derive(Debug, Clone, Default)]
pub struct Scopes {
    pub local: Arc<[Variable]>,
    pub data: Arc<[Variable]>,
    pub environment: Arc<[Variable]>,
    pub collection: Arc<[Variable]>,
    pub globals: Arc<[Variable]>,
}

impl Scopes {
    /// The rows of a scope. `Dynamic` has none.
    pub fn rows(&self, scope: Scope) -> &[Variable] {
        match scope {
            Scope::Local => &self.local,
            Scope::Data => &self.data,
            Scope::Environment => &self.environment,
            Scope::Collection => &self.collection,
            Scope::Globals => &self.globals,
            Scope::Dynamic => &[],
        }
    }
}

/// Where a name was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup<'a> {
    /// `row` is the position in the table of `scope`.
    Row {
        scope: Scope,
        row: usize,
        variable: &'a Variable,
    },
    /// The value is made when it is used, and is new each time.
    Dynamic(&'static Dynamic),
}

impl Lookup<'_> {
    pub fn scope(&self) -> Scope {
        match self {
            Self::Row { scope, .. } => *scope,
            Self::Dynamic(_) => Scope::Dynamic,
        }
    }
}

/// A text after substitution.
#[derive(Clone, PartialEq, Eq)]
pub struct Resolved {
    pub text: String,
    /// The secret values that were used, as they are in the text, for masking. If a preview is cut
    /// inside a secret, the part that is left is here too.
    pub secrets: Vec<UsedSecret>,
    /// Only a preview can be cut.
    pub truncated: bool,
}

impl std::fmt::Debug for Resolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolved")
            .field("bytes", &self.text.len())
            .field("secrets", &self.secrets.len())
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

/// A secret value that was used in a text. If the value refers to other variables, `value` has
/// them filled in, so one variable can give more than one entry.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct UsedSecret {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for UsedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsedSecret").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// This variable takes the field over `MAX_GROWTH`, or it takes the number of secrets in the
    /// field over an internal limit of a million. A part of the name that shows a secret is `***`.
    TooLarge { variable: String },
    /// The value of this variable cannot be read now.
    Locked { variable: String },
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { variable } => write!(
                f,
                "The variable \"{variable}\" adds more than {} MB to this field",
                MAX_GROWTH / (1024 * 1024)
            ),
            Self::Locked { variable } => {
                write!(
                    f,
                    "The value of the variable \"{variable}\" can't be read now"
                )
            }
        }
    }
}

impl std::error::Error for ResolveError {}

/// What a variable in a text refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Found {
        scope: Scope,
        row: usize,
        secret: bool,
    },
    Dynamic,
    /// The text is sent as it is, with its braces.
    Missing,
    /// The names from this variable to the first one that repeats, such as `a`, `b`, `a`. A very
    /// long chain is cut and ends with `…`.
    Circular {
        chain: Arc<[String]>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpanKind {
    Plain,
    /// `token` is the whole `{{name}}`. It is larger than the span if another variable is inside:
    /// `{{a-{{b}}}}` gives the spans `{{a-`, `{{b}}` and `}}`.
    Variable {
        token: Range<usize>,
        state: State,
    },
}

/// A part of a text, as a range of bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub kind: SpanKind,
}

/// A variable that a request uses, directly or through the value of another variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub name: String,
    pub state: State,
}

/// Finds variables and fills them in. Make a new one when a table changes.
pub struct Resolver {
    scopes: Scopes,
    /// From a name to a position in `slots`.
    index: HashMap<String, usize>,
    /// The scope and row of each name that can be found.
    slots: Vec<(Scope, usize)>,
    /// Only the analysis needs this, so it is made at the first use.
    graph: OnceLock<Graph>,
}

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolver")
            .field("variables", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl Resolver {
    pub fn new(scopes: Scopes) -> Self {
        let (mut index, mut slots) = (HashMap::new(), Vec::new());
        for scope in [
            Scope::Local,
            Scope::Data,
            Scope::Environment,
            Scope::Collection,
            Scope::Globals,
        ] {
            // The last enabled row wins inside a scope, and the first scope wins over the others.
            for (row, variable) in scopes.rows(scope).iter().enumerate().rev() {
                if variable.enabled && !index.contains_key(&variable.key) {
                    index.insert(variable.key.clone(), slots.len());
                    slots.push((scope, row));
                }
            }
        }
        Self {
            scopes,
            index,
            slots,
            graph: OnceLock::new(),
        }
    }

    pub fn scopes(&self) -> &Scopes {
        &self.scopes
    }

    /// Finds a name. It is used exactly as written, with its spaces.
    pub fn lookup(&self, name: &str) -> Option<Lookup<'_>> {
        match self.find(name)? {
            Target::Slot(slot) => {
                let (scope, row, variable) = self.slot(slot)?;
                Some(Lookup::Row {
                    scope,
                    row,
                    variable,
                })
            }
            Target::Dynamic(variable) => Some(Lookup::Dynamic(variable)),
            Target::Missing(_) => None,
        }
    }

    /// What `{{name}}` refers to, also when it leads back to itself.
    pub fn state_of(&self, name: &str) -> State {
        match self.find(name) {
            Some(target) => self.state(&target),
            None => State::Missing,
        }
    }

    /// The rows that a name can reach, by scope and row, for autocomplete. The dynamic variables
    /// are in `dynamic::VARIABLES`.
    pub fn visible(&self) -> Vec<Lookup<'_>> {
        let mut slots = self.slots.clone();
        slots.sort_unstable();
        slots
            .into_iter()
            .filter_map(|(scope, row)| {
                let variable = self.scopes.rows(scope).get(row)?;
                Some(Lookup::Row {
                    scope,
                    row,
                    variable,
                })
            })
            .collect()
    }

    /// Fills in the variables of one field. Unknown names stay as text.
    pub fn resolve(&self, text: &str, dynamic: &mut Generator) -> Result<Resolved, ResolveError> {
        let max = text.len().saturating_add(MAX_GROWTH);
        let mut expansion = Expansion::new(self, max, OnLimit::Fail, Some(dynamic));
        let text = expansion.run(text)?;
        Ok(expansion.finish(text))
    }

    /// The same as `resolve`, but stops at `PREVIEW_LIMIT`. The dynamic values are only examples:
    /// the request gets new ones.
    pub fn preview(&self, text: &str, dynamic: &mut Generator) -> Resolved {
        let mut expansion = Expansion::new(self, PREVIEW_LIMIT, OnLimit::Cut, Some(dynamic));
        // `Cut` never fails.
        let text = expansion.run(text).unwrap_or_default();
        expansion.finish(text)
    }

    /// Splits a text into plain parts and variables. The spans cover the whole text, in order.
    pub fn analyze(&self, text: &str) -> Vec<Span> {
        let mut places = self.places(text, &mut Names::default());
        places.sort_unstable_by_key(|place| place.range.start);

        let mut spans = Spans {
            list: Vec::new(),
            at: 0,
        };
        // The variables around the current position, from the outside to the inside.
        let mut around: Vec<(Range<usize>, State)> = Vec::new();
        for place in places {
            while let Some((token, state)) =
                around.pop_if(|(token, _)| token.end <= place.range.start)
            {
                spans.until(token.end, Some((&token, &state)));
            }
            let outside = around.last().map(|(token, state)| (token, state));
            spans.until(place.range.start, outside);
            around.push((place.range, self.state(&place.target)));
        }
        while let Some((token, state)) = around.pop() {
            spans.until(token.end, Some((&token, &state)));
        }
        spans.until(text.len(), None);
        spans.list
    }

    /// Lists the variables that these texts use, each one once. Variables that are only used in
    /// the value of another variable come after the others.
    pub fn used_in<T: AsRef<str>>(&self, texts: impl IntoIterator<Item = T>) -> Vec<Usage> {
        let mut names = Names::default();
        let mut found = Unique::default();
        for text in texts {
            for place in self.places(text.as_ref(), &mut names) {
                found.add(&place.target);
            }
        }
        let mut usages = Vec::new();
        while let Some(target) = found.queue.pop_front() {
            if let Target::Slot(slot) = target {
                for next in self.graph().uses.get(slot).into_iter().flatten() {
                    found.add(next);
                }
            }
            usages.push(Usage {
                state: self.state(&target),
                name: self.name(target),
            });
        }
        usages
    }

    fn find(&self, name: &str) -> Option<Target> {
        match self.index.get(name) {
            Some(&slot) => Some(Target::Slot(slot)),
            None => dynamic::find(name).map(Target::Dynamic),
        }
    }

    fn slot(&self, slot: usize) -> Option<(Scope, usize, &Variable)> {
        let &(scope, row) = self.slots.get(slot)?;
        Some((scope, row, self.scopes.rows(scope).get(row)?))
    }

    fn name(&self, target: Target) -> String {
        match target {
            Target::Slot(slot) => self
                .slot(slot)
                .map(|(_, _, variable)| variable.key.clone())
                .unwrap_or_default(),
            Target::Dynamic(variable) => variable.name().to_owned(),
            Target::Missing(name) => name,
        }
    }

    fn state(&self, target: &Target) -> State {
        match target {
            Target::Slot(slot) => {
                if let Some(chain) = self.graph().chains.get(slot) {
                    return State::Circular {
                        chain: Arc::clone(chain),
                    };
                }
                match self.slot(*slot) {
                    Some((scope, row, variable)) => State::Found {
                        scope,
                        row,
                        secret: variable.secret,
                    },
                    None => State::Missing,
                }
            }
            Target::Dynamic(_) => State::Dynamic,
            Target::Missing(_) => State::Missing,
        }
    }

    fn graph(&self) -> &Graph {
        self.graph.get_or_init(|| Graph::new(self))
    }

    /// Finds the variables in a text, also those with another variable in their name. A variable
    /// comes after the ones inside it.
    ///
    /// An outer variable is left out if its name can't be known before the request is sent: a
    /// variable inside it is missing, circular or dynamic.
    fn places(&self, text: &str, names: &mut Names) -> Vec<Place> {
        let bytes = text.as_bytes();
        let mut places: Vec<Place> = Vec::new();
        // Braces that are still open, and finished variables that can be part of a longer name.
        let mut open: Vec<usize> = Vec::new();
        let mut inner: Vec<(Range<usize>, Option<Target>)> = Vec::new();
        let mut at = 0;
        while let Some(step) = bytes[at..]
            .iter()
            .position(|byte| matches!(byte, b'{' | b'}'))
        {
            at += step;
            if bytes[at] == b'{' {
                open.push(at);
                at += 1;
                continue;
            }
            if bytes.get(at + 1) != Some(&b'}') {
                // A single brace can't be in a name, so everything before it is plain text.
                open.clear();
                at += 1;
                continue;
            }
            at += 2;
            let start = match open[..] {
                [.., first, second] if second == first + 1 => first,
                _ => {
                    open.clear();
                    continue;
                }
            };
            open.truncate(open.len() - 2);
            let first_inside = inner.partition_point(|(range, _)| range.start < start);
            let inside = inner.split_off(first_inside);
            let target = if inside.is_empty() {
                let name = &text[start + 2..at - 2];
                Some(
                    self.find(name)
                        .unwrap_or_else(|| Target::Missing(name.to_owned())),
                )
            } else {
                self.nested_name(text, start + 2..at - 2, &inside, names)
            };
            inner.push((start..at, target.clone()));
            if let Some(target) = target {
                places.push(Place {
                    range: start..at,
                    target,
                });
            }
        }
        places
    }

    /// Finds the target of a name with variables inside it.
    fn nested_name(
        &self,
        text: &str,
        content: Range<usize>,
        inside: &[(Range<usize>, Option<Target>)],
        names: &mut Names,
    ) -> Option<Target> {
        let mut name = String::new();
        let mut at = content.start;
        let mut show = true;
        for (range, target) in inside {
            let Some(Target::Slot(slot)) = target else {
                return None;
            };
            let part = names.get(self, *slot)?;
            show &= !part.secret;
            if name.len() <= NAME_LIMIT {
                name.push_str(&text[at..range.start]);
                name.push_str(&part.text);
            }
            at = range.end;
        }
        name.push_str(&text[at..content.end]);
        let found = if name.len() <= NAME_LIMIT {
            self.find(&name)
        } else {
            None
        };
        Some(found.unwrap_or_else(|| {
            // The full name could show a secret or be very long.
            let show = show && name.len() <= NAME_LIMIT;
            Target::Missing(if show { name } else { text[content].to_owned() })
        }))
    }
}

/// What a name refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Target {
    /// A position in `Resolver::slots`.
    Slot(usize),
    Dynamic(&'static Dynamic),
    Missing(String),
}

/// A variable in a text, with its braces.
struct Place {
    range: Range<usize>,
    target: Target,
}

/// Builds the result of `Resolver::analyze`.
struct Spans {
    list: Vec<Span>,
    at: usize,
}

impl Spans {
    fn until(&mut self, end: usize, variable: Option<(&Range<usize>, &State)>) {
        if self.at < end {
            let kind = match variable {
                Some((token, state)) => SpanKind::Variable {
                    token: token.clone(),
                    state: state.clone(),
                },
                None => SpanKind::Plain,
            };
            self.list.push(Span {
                range: self.at..end,
                kind,
            });
            self.at = end;
        }
    }
}

/// A queue that takes each target once.
#[derive(Default)]
struct Unique {
    seen: HashSet<Target>,
    queue: VecDeque<Target>,
}

impl Unique {
    fn add(&mut self, target: &Target) {
        if !self.seen.contains(target) {
            self.seen.insert(target.clone());
            self.queue.push_back(target.clone());
        }
    }
}

/// The full values of variables that are part of a name, such as `b` in `{{a-{{b}}}}`.
#[derive(Default)]
struct Names(HashMap<usize, Option<NamePart>>);

struct NamePart {
    text: String,
    secret: bool,
}

impl Names {
    /// Nothing if the value can't be part of a name.
    fn get(&mut self, resolver: &Resolver, slot: usize) -> Option<&NamePart> {
        let make = || {
            let (_, _, variable) = resolver.slot(slot)?;
            let mut expansion = Expansion::new(resolver, NAME_LIMIT, OnLimit::Cut, None);
            let text = expansion.run(&variable.value).ok()?;
            let known = !expansion.truncated && !expansion.unknown && !text.contains(['{', '}']);
            let secret =
                variable.secret || !expansion.secrets.is_empty() || !expansion.marks.is_empty();
            known.then_some(NamePart { text, secret })
        };
        self.0.entry(slot).or_insert_with(make).as_ref()
    }
}

/// Which variables use which other variables.
struct Graph {
    /// For each slot, what its value refers to.
    uses: Vec<Vec<Target>>,
    /// The slots that lead to a circular reference.
    chains: HashMap<usize, Arc<[String]>>,
}

impl Graph {
    fn new(resolver: &Resolver) -> Self {
        let mut names = Names::default();
        let uses: Vec<Vec<Target>> = (0..resolver.slots.len())
            .map(|slot| {
                let Some((_, _, variable)) = resolver.slot(slot) else {
                    return Vec::new();
                };
                let mut found = Unique::default();
                for place in resolver.places(&variable.value, &mut names) {
                    found.add(&place.target);
                }
                found.queue.into()
            })
            .collect();
        let next = circular_steps(&uses);
        let chains = (0..uses.len())
            .filter(|&slot| next[slot].is_some())
            .map(|slot| (slot, chain(resolver, &next, slot)))
            .collect();
        Self { uses, chains }
    }
}

/// For each slot that leads to a circular reference, the next slot on the way to it.
fn circular_steps(uses: &[Vec<Target>]) -> Vec<Option<usize>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Visit {
        New,
        Open,
        Done,
    }
    let mut visits = vec![Visit::New; uses.len()];
    let mut next: Vec<Option<usize>> = vec![None; uses.len()];
    // A depth-first search with its own stack: the slot and the position in its list.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for root in 0..uses.len() {
        if visits[root] != Visit::New {
            continue;
        }
        visits[root] = Visit::Open;
        stack.push((root, 0));
        while let Some((slot, position)) = stack.last_mut() {
            let slot = *slot;
            let target = uses[slot].get(*position);
            *position += 1;
            match target {
                Some(&Target::Slot(child)) => match visits[child] {
                    Visit::New => {
                        visits[child] = Visit::Open;
                        stack.push((child, 0));
                    }
                    Visit::Open => next[slot] = next[slot].or(Some(child)),
                    Visit::Done if next[child].is_some() => {
                        next[slot] = next[slot].or(Some(child));
                    }
                    Visit::Done => {}
                },
                Some(_) => {}
                None => {
                    visits[slot] = Visit::Done;
                    stack.pop();
                    if let Some(&(parent, _)) = stack.last()
                        && next[slot].is_some()
                    {
                        next[parent] = next[parent].or(Some(slot));
                    }
                }
            }
        }
    }
    next
}

fn chain(resolver: &Resolver, next: &[Option<usize>], start: usize) -> Arc<[String]> {
    let mut slots = vec![start];
    let mut names = vec![resolver.name(Target::Slot(start))];
    let mut slot = start;
    while let Some(following) = next[slot] {
        names.push(resolver.name(Target::Slot(following)));
        if slots.contains(&following) {
            break;
        }
        if names.len() == CHAIN_LIMIT {
            names.push("…".to_owned());
            break;
        }
        slots.push(following);
        slot = following;
    }
    names.into()
}

#[derive(Clone, Copy, PartialEq)]
enum OnLimit {
    Fail,
    Cut,
}

/// One run of the substitution.
struct Expansion<'a> {
    resolver: &'a Resolver,
    /// The longest text, in bytes.
    max: usize,
    on_limit: OnLimit,
    /// Without it, a dynamic variable stops the run and sets `unknown`.
    dynamic: Option<&'a mut Generator>,
    truncated: bool,
    unknown: bool,
    /// The slots of secrets without braces. Their text can't change in later rounds.
    secrets: BTreeSet<usize>,
    /// The places of secrets with braces, because later rounds can change their text. A preview
    /// has the places of all secrets here, because each of them can be cut.
    marks: Vec<Mark>,
}

struct Mark {
    slot: usize,
    range: Range<usize>,
}

/// A variable that was replaced: its range before and after.
struct Edit {
    from: Range<usize>,
    to: Range<usize>,
}

impl<'a> Expansion<'a> {
    fn new(
        resolver: &'a Resolver,
        max: usize,
        on_limit: OnLimit,
        dynamic: Option<&'a mut Generator>,
    ) -> Self {
        Self {
            resolver,
            max,
            on_limit,
            dynamic,
            truncated: false,
            unknown: false,
            secrets: BTreeSet::new(),
            marks: Vec::new(),
        }
    }

    fn run(&mut self, text: &str) -> Result<String, ResolveError> {
        let end = if self.on_limit == OnLimit::Cut {
            text.floor_char_boundary(self.max)
        } else {
            text.len()
        };
        self.truncated = end < text.len();
        let mut current = Cow::Borrowed(&text[..end]);
        for _ in 0..MAX_ROUNDS {
            match self.round(&current)? {
                Some(next) => current = Cow::Owned(next),
                // Names that are not found now are not found later either.
                None => break,
            }
        }
        Ok(current.into_owned())
    }

    /// Replaces every variable in the text once. Nothing if there was no variable to replace.
    fn round(&mut self, input: &str) -> Result<Option<String>, ResolveError> {
        let resolver = self.resolver;
        let mut out = String::new();
        // The end of the last replaced variable, so 0 means none yet.
        let mut copied = 0;
        let mut full = false;
        let mut edits: Vec<Edit> = Vec::new();
        let mut marks: Vec<Mark> = Vec::new();
        for token in tokens(input) {
            let name = &input[token.start + 2..token.end - 2];
            let (value, secret) = match resolver.find(name) {
                Some(Target::Slot(slot)) => {
                    let Some((_, _, variable)) = resolver.slot(slot) else {
                        continue;
                    };
                    if variable.locked && self.on_limit == OnLimit::Fail {
                        return Err(ResolveError::Locked {
                            variable: variable.key.clone(),
                        });
                    }
                    (
                        Cow::Borrowed(variable.value.as_str()),
                        variable.secret.then_some(slot),
                    )
                }
                Some(Target::Dynamic(variable)) => {
                    let Some(generator) = self.dynamic.as_mut() else {
                        self.unknown = true;
                        return Ok(None);
                    };
                    (Cow::Owned(generator.value(variable)), None)
                }
                Some(Target::Missing(_)) | None => continue,
            };
            if self.on_limit == OnLimit::Fail {
                // Before any memory is used, and as if the rest of the text stays the same.
                let rest = input.len() - token.end;
                let length = out.len() + (token.start - copied) + value.len() + rest;
                if length > self.max {
                    return Err(self.too_large(&token, input));
                }
            }
            if copied == 0 {
                out.reserve(input.len());
            }
            full = !self.push(&mut out, &input[copied..token.start]);
            let start = out.len();
            full = full || !self.push(&mut out, &value);
            copied = token.end;
            if let Some(slot) = secret
                && !value.is_empty()
            {
                let fixed = !value.contains(['{', '}']);
                if fixed {
                    self.secrets.insert(slot);
                }
                if !fixed || self.on_limit == OnLimit::Cut {
                    if self.marks.len() + marks.len() >= MARK_LIMIT {
                        return Err(self.too_large(&token, input));
                    }
                    marks.push(Mark {
                        slot,
                        range: start..out.len(),
                    });
                }
            }
            if !self.marks.is_empty() {
                edits.push(Edit {
                    from: token,
                    to: start..out.len(),
                });
            }
            if full {
                break;
            }
        }
        if copied == 0 {
            return Ok(None);
        }
        if !full {
            self.push(&mut out, &input[copied..]);
        }
        self.marks.retain_mut(|mark| {
            mark.range = moved(&edits, &mark.range, out.len());
            !mark.range.is_empty()
        });
        marks.retain(|mark| !mark.range.is_empty());
        self.marks.append(&mut marks);
        Ok(Some(out))
    }

    /// Adds text up to the limit. False if it did not fit.
    fn push(&mut self, out: &mut String, text: &str) -> bool {
        let room = self.max.saturating_sub(out.len());
        let fits = text.len() <= room;
        out.push_str(if fits {
            text
        } else {
            &text[..text.floor_char_boundary(room)]
        });
        self.truncated |= !fits;
        fits
    }

    fn finish(self, text: String) -> Resolved {
        let secrets = self.used_secrets(&text);
        Resolved {
            text,
            secrets,
            truncated: self.truncated,
        }
    }

    /// The secrets used so far. `text` is the text that the marks belong to.
    fn used_secrets(&self, text: &str) -> Vec<UsedSecret> {
        let fixed = self.secrets.iter().filter_map(|&slot| {
            let (_, _, variable) = self.resolver.slot(slot)?;
            Some((slot, variable.value.as_str()))
        });
        let marked = self
            .marks
            .iter()
            .filter_map(|mark| Some((mark.slot, text.get(mark.range.clone())?)));
        let mut seen = HashSet::new();
        fixed
            .chain(marked)
            .filter(|secret| seen.insert(*secret))
            .map(|(slot, value)| UsedSecret {
                name: self.resolver.name(Target::Slot(slot)),
                value: value.to_owned(),
            })
            .collect()
    }

    /// The error for the variable at `token`. A name can contain the value of a secret, as in
    /// `{{a-{{b}}}}`, and that part is not shown.
    fn too_large(&self, token: &Range<usize>, input: &str) -> ResolveError {
        let content = token.start + 2..token.end - 2;
        let name = &input[content.clone()];
        // A name that is written as a variable in some value, such as `user` in the secret
        // `{{user}}:x`, is not secret text.
        let written = || {
            let reference = &input[token.clone()];
            let mut slots = 0..self.resolver.slots.len();
            slots.any(|slot| {
                let row = self.resolver.slot(slot);
                row.is_some_and(|(_, _, variable)| variable.value.contains(reference))
            })
        };
        if (self.secrets.is_empty() && self.marks.is_empty()) || written() {
            return ResolveError::TooLarge {
                variable: name.to_owned(),
            };
        }
        if name.len() > NAME_LIMIT {
            return ResolveError::TooLarge {
                variable: HIDDEN.to_owned(),
            };
        }
        let mut hidden = vec![false; name.len()];
        for &slot in &self.secrets {
            let value = self
                .resolver
                .slot(slot)
                .map_or("", |(_, _, row)| &row.value);
            let Some(first) = value.chars().next() else {
                continue;
            };
            let mut at = 0;
            while let Some(found) = name[at..].find(value) {
                let start = at + found;
                hidden[start..start + value.len()].fill(true);
                at = start + first.len_utf8();
            }
        }
        for Mark { range, .. } in &self.marks {
            let start = range.start.max(content.start);
            let end = range.end.min(content.end);
            if start < end {
                hidden[start - content.start..end - content.start].fill(true);
            }
        }
        let mut variable = String::new();
        let mut before = false;
        for (at, c) in name.char_indices() {
            match (hidden[at], before) {
                (false, _) => variable.push(c),
                (true, false) => variable.push_str(HIDDEN),
                (true, true) => {}
            }
            before = hidden[at];
        }
        ResolveError::TooLarge { variable }
    }
}

/// Where a range is after the edits. A part that was inside a replaced variable is gone. If the
/// variable was inside the range, its value is part of the range.
fn moved(edits: &[Edit], range: &Range<usize>, length: usize) -> Range<usize> {
    let place = |at: usize, is_end: bool| {
        let before = edits.partition_point(|edit| edit.from.start < at);
        let at = match before.checked_sub(1).map(|index| &edits[index]) {
            Some(edit) if at >= edit.from.end => edit.to.end + (at - edit.from.end),
            Some(edit) if is_end => edit.to.start,
            Some(edit) => edit.to.end,
            None => at,
        };
        at.min(length)
    };
    place(range.start, false)..place(range.end, true)
}

/// The same matches as the regular expression `/{{([^{}]*?)}}/g` of the SDK, in linear time.
fn tokens(text: &str) -> impl Iterator<Item = Range<usize>> {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let start = at + text[at..].find("{{")?;
            let name = start + 2;
            let end = name
                + bytes[name..]
                    .iter()
                    .position(|byte| matches!(byte, b'{' | b'}'))?;
            if bytes[end..].starts_with(b"}}") {
                at = end + 2;
                return Some(start..at);
            }
            // In `{{{a}}` the match starts at the second brace.
            at = if end == name { start + 1 } else { end };
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use proptest::prelude::*;
    use serde_json::Value;

    use super::*;
    use crate::dynamic::testing::seeded;

    fn row(key: &str, value: &str) -> Variable {
        Variable {
            key: key.into(),
            value: value.into(),
            enabled: true,
            secret: false,
            locked: false,
        }
    }

    fn secret(key: &str, value: &str) -> Variable {
        Variable {
            secret: true,
            ..row(key, value)
        }
    }

    fn rows(pairs: &[(&str, &str)]) -> Arc<[Variable]> {
        pairs.iter().map(|(key, value)| row(key, value)).collect()
    }

    fn environment(rows: impl Into<Arc<[Variable]>>) -> Resolver {
        Resolver::new(Scopes {
            environment: rows.into(),
            ..Scopes::default()
        })
    }

    fn resolve(resolver: &Resolver, text: &str) -> String {
        resolver.resolve(text, &mut seeded(1)).unwrap().text
    }

    /// Spans in a short form: the text and a letter for the state.
    fn spans<'a>(resolver: &Resolver, text: &'a str) -> Vec<(&'a str, char)> {
        let letter = |kind: SpanKind| match kind {
            SpanKind::Plain => '-',
            SpanKind::Variable {
                state: State::Found { .. },
                ..
            } => 'f',
            SpanKind::Variable {
                state: State::Dynamic,
                ..
            } => 'd',
            SpanKind::Variable {
                state: State::Missing,
                ..
            } => 'm',
            SpanKind::Variable {
                state: State::Circular { .. },
                ..
            } => 'c',
        };
        let spans = resolver.analyze(text).into_iter();
        spans
            .map(|span| (&text[span.range], letter(span.kind)))
            .collect()
    }

    fn used(resolver: &Resolver, texts: &[&str]) -> Vec<(String, State)> {
        resolver
            .used_in(texts)
            .into_iter()
            .map(|usage| (usage.name, usage.state))
            .collect()
    }

    fn found(scope: Scope, row: usize) -> State {
        State::Found {
            scope,
            row,
            secret: false,
        }
    }

    #[test]
    fn gives_the_same_text_as_the_sdk() {
        let mut cases: Vec<Value> = Vec::new();
        for text in [
            include_str!("../tests/fixtures/vars.json"),
            // Values here have several variables.
            include_str!("../tests/fixtures/vars_generated.json"),
        ] {
            let file: Value = serde_json::from_str(text).unwrap();
            cases.extend_from_slice(file["cases"].as_array().unwrap());
        }
        assert!(cases.len() > 800);
        for case in &cases {
            let scope = |name: &str| -> Arc<[Variable]> {
                let rows = case[name].as_array().into_iter().flatten();
                rows.map(|row| Variable {
                    enabled: row[2] != false,
                    ..self::row(row[0].as_str().unwrap(), row[1].as_str().unwrap())
                })
                .collect()
            };
            let resolver = Resolver::new(Scopes {
                local: scope("local"),
                data: scope("data"),
                environment: scope("environment"),
                collection: scope("collection"),
                globals: scope("globals"),
            });
            assert_eq!(
                resolve(&resolver, case["text"].as_str().unwrap()),
                case["result"],
                "{case}"
            );
        }
    }

    #[test]
    fn every_combination_of_scopes_uses_the_narrowest_one() {
        let order = [
            Scope::Local,
            Scope::Data,
            Scope::Environment,
            Scope::Collection,
            Scope::Globals,
        ];
        // Each scope has the name enabled, disabled or not at all. A dynamic name comes last.
        for combination in 0..3_usize.pow(5) {
            let table = |place: usize| -> Arc<[Variable]> {
                let enabled = match combination / 3_usize.pow(place as u32) % 3 {
                    0 => return Arc::default(),
                    choice => choice == 1,
                };
                [Variable {
                    enabled,
                    ..row("$guid", &format!("{:?}", order[place]))
                }]
                .into()
            };
            let resolver = Resolver::new(Scopes {
                local: table(0),
                data: table(1),
                environment: table(2),
                collection: table(3),
                globals: table(4),
            });
            let expected = order
                .into_iter()
                .enumerate()
                .find(|(place, _)| combination / 3_usize.pow(*place as u32) % 3 == 1)
                .map_or(Scope::Dynamic, |(_, scope)| scope);
            assert_eq!(resolver.lookup("$guid").unwrap().scope(), expected);
            let text = resolve(&resolver, "{{$guid}}");
            if expected == Scope::Dynamic {
                assert_eq!(text.len(), 36);
            } else {
                assert_eq!(text, format!("{expected:?}"));
            }
        }
    }

    #[test]
    fn a_value_that_cannot_be_read_stops_only_what_uses_it() {
        let locked = |key: &str| Variable {
            locked: true,
            ..secret(key, "")
        };
        let table = [locked("token"), row("header", "Bearer {{token}}")];
        let resolver = environment(table);
        for text in ["{{token}}", "a {{header}}"] {
            assert_eq!(
                resolver.resolve(text, &mut seeded(1)),
                Err(ResolveError::Locked {
                    variable: "token".into()
                })
            );
            // A preview goes on without it.
            resolver.preview(text, &mut seeded(1));
        }
        assert_eq!(resolve(&resolver, "a {{other}}"), "a {{other}}");
        // Another scope has a value that wins.
        let scopes = Scopes {
            environment: rows(&[("token", "1")]),
            globals: Arc::from([locked("token")]),
            ..Scopes::default()
        };
        assert_eq!(resolve(&Resolver::new(scopes), "{{token}}"), "1");
    }

    #[test]
    fn lookup_gives_the_last_enabled_row() {
        let off = Variable {
            enabled: false,
            ..row("a", "off")
        };
        let resolver = environment([
            row("a", "1"),
            row("a", "2"),
            off,
            row("b", "3"),
            row(" a", "4"),
        ]);
        let Some(Lookup::Row {
            scope,
            row,
            variable,
        }) = resolver.lookup("a")
        else {
            unreachable!()
        };
        assert_eq!(
            (scope, row, variable.value.as_str()),
            (Scope::Environment, 1, "2")
        );
        assert!(resolver.lookup("a ").is_none());
        assert!(resolver.lookup("A").is_none());
        let visible: Vec<_> = resolver
            .visible()
            .iter()
            .map(|found| match found {
                Lookup::Row { row, variable, .. } => (*row, variable.key.as_str()),
                Lookup::Dynamic(_) => unreachable!(),
            })
            .collect();
        assert_eq!(visible, [(1, "a"), (3, "b"), (4, " a")]);
    }

    #[test]
    fn a_dynamic_variable_is_new_each_time() {
        let resolver = environment([row("id", "{{$guid}}")]);
        let text = resolve(&resolver, "{{$guid}} {{$guid}} {{id}} {{id}}");
        let values: HashSet<&str> = text.split(' ').collect();
        assert_eq!(values.len(), 4);
        assert!(values.iter().all(|value| value.len() == 36));
    }

    #[test]
    fn stops_before_a_field_grows_too_much() {
        // Ten times more with every step: 10 GB without the limit.
        let names: Vec<String> = (0..10).map(|step| format!("step{step}")).collect();
        let mut table: Vec<Variable> = names
            .windows(2)
            .map(|pair| row(&pair[0], &format!("{{{{{}}}}}", pair[1]).repeat(10)))
            .collect();
        table.push(row("step9", "0123456789"));
        let error = environment(table)
            .resolve("{{step0}}", &mut seeded(1))
            .unwrap_err();
        let ResolveError::TooLarge { variable } = &error else {
            panic!("{error:?}");
        };
        assert!(variable.starts_with("step"), "{variable}");
        assert_eq!(
            error.to_string(),
            format!("The variable \"{variable}\" adds more than 10 MB to this field")
        );

        // The text of the field itself does not count.
        let resolver = environment([
            row("half", &"x".repeat(MAX_GROWTH / 2)),
            row("one", "x"),
            row("e", ""),
        ]);
        let long = "y".repeat(MAX_GROWTH);
        assert!(
            resolver
                .resolve(&format!("{long}{{{{half}}}}"), &mut seeded(1))
                .is_ok()
        );
        // The braces and the name are gone, so there is room for as many bytes more.
        let full = "{{half}}{{half}}";
        assert_eq!(resolve(&resolver, full).len(), MAX_GROWTH);
        let more = format!("{full}{}", "{{one}}".repeat(16));
        assert_eq!(resolve(&resolver, &more).len(), MAX_GROWTH + 16);
        let error = resolver
            .resolve("{{half}}{{half}}{{half}}", &mut seeded(1))
            .unwrap_err();
        assert_eq!(
            error,
            ResolveError::TooLarge {
                variable: "half".into()
            }
        );
    }

    #[test]
    fn errors_and_debug_output_do_not_show_secrets() {
        let resolver = environment([
            secret("which", "hunter2"),
            row("big-hunter2", &"x".repeat(MAX_GROWTH + 100)),
        ]);
        let error = resolver
            .resolve("{{big-{{which}}}}", &mut seeded(1))
            .unwrap_err();
        assert_eq!(
            error,
            ResolveError::TooLarge {
                variable: "big-***".into()
            }
        );

        // Only a part of the secret is in the name, because its braces end the variable.
        let huge = "x".repeat(MAX_GROWTH + 100);
        let error = |table: &[Variable], text: &str| {
            let error = environment(table).resolve(text, &mut seeded(1));
            let Err(ResolveError::TooLarge { variable }) = error else {
                panic!("not too large");
            };
            variable
        };
        let table = [secret("s", "hunter2}}rest"), row("x-hunter2", &huge)];
        assert_eq!(error(&table, "{{x-{{s}}"), "x-***");
        let table = [secret("s", "rest{{hunter2"), row("hunter2-x", &huge)];
        assert_eq!(error(&table, "{{s}}-x}}"), "***-x");
        // One secret is a part of the other one.
        let table = [
            secret("n", "unter"),
            secret("s", "hunter2"),
            row("x-hunter2", &huge),
        ];
        assert_eq!(error(&table, "{{n}}{{x-{{s}}}}"), "x-***");
        let table = [secret("s", "77"), row("777", &huge)];
        assert_eq!(error(&table, "{{7{{s}}}}"), "***");
        // A name that is written in the value of a secret is still a name.
        let table = [secret("login", "{{user}}:hunter2"), row("user", &huge)];
        assert_eq!(error(&table, "{{login}}"), "user");
        // Here the text of the secret only becomes a name because another value has the braces.
        let table = [
            secret("s", "{{open}}hunter2}}"),
            row("open", "{{"),
            row("hunter2", &huge),
        ];
        assert_eq!(error(&table, "{{s}}"), "***");

        let resolver = environment([secret("password", "hunter2")]);
        let resolved = resolver.resolve("{{password}}", &mut seeded(1)).unwrap();
        assert_eq!(resolved.text, "hunter2");
        let debug = format!(
            "{resolver:?} {:?} {resolved:?} {:?} {:?} {:?} {:?}",
            resolver.scopes(),
            resolved.secrets,
            resolver.lookup("password"),
            resolver.analyze("{{password}} {{x-{{password}}}}"),
            resolver.used_in(["{{password}} {{x-{{password}}}}"]),
        );
        assert!(!debug.contains("hunter2"), "{debug}");
    }

    #[test]
    fn preview_stops_at_64_kb() {
        let resolver = environment([row("a", "{{a}}{{a}}{{a}}"), row("n", &"é".repeat(40_000))]);
        for text in [
            "{{a}}",
            "{{n}}",
            "x{{n}}",
            &"é".repeat(40_000),
            &"{{n}}".repeat(40_000),
        ] {
            let preview = resolver.preview(text, &mut seeded(1));
            assert!(preview.truncated);
            assert!((PREVIEW_LIMIT - 1..=PREVIEW_LIMIT).contains(&preview.text.len()));
        }
        let exact = "x".repeat(PREVIEW_LIMIT);
        assert!(!resolver.preview(&exact, &mut seeded(1)).truncated);
        let resolver = environment([row("a", &exact)]);
        assert!(!resolver.preview("{{a}}", &mut seeded(1)).truncated);
        let preview = resolver.preview("{{a}}!", &mut seeded(1));
        assert!(preview.truncated);
        assert_eq!(preview.text, exact);
    }

    #[test]
    fn a_preview_reports_the_part_of_a_secret_that_is_shown() {
        let pad = |length: usize| "x".repeat(length);
        let resolver = environment([
            secret("password", "hunter2"),
            row("pad", &pad(PREVIEW_LIMIT - 4)),
            row("late", "{{twenty}}"),
            row("twenty", &pad(20)),
        ]);
        // In the second text the secret fits at first. Then a longer value before it moves it.
        let moved = format!("{}{{{{late}}}}{{{{password}}}}", pad(PREVIEW_LIMIT - 24));
        for text in ["{{pad}}{{password}}", &moved] {
            let preview = resolver.preview(text, &mut seeded(1));
            assert!(preview.truncated && preview.text.ends_with("xhunt"));
            assert!(preview.secrets.iter().any(|secret| secret.value == "hunt"));
        }
    }

    #[test]
    fn reports_the_secrets_that_were_used() {
        let resolver = environment([
            secret("token", "t0k"),
            secret("login", "{{user}}:{{token}}"),
            row("user", "ann"),
            row("header", "Bearer {{token}}"),
            secret("unused", "nope"),
            secret("empty", ""),
            secret("session", "s-{{$randomInt}}"),
            secret("which", "x"),
            row("a-x", "plain"),
            secret("open", "p}q{{us"),
            secret("loop", "<{{loop}}"),
        ]);
        let secrets = |text: &str| {
            let resolved = resolver.resolve(text, &mut seeded(1)).unwrap();
            for secret in &resolved.secrets {
                assert!(secret.name == "which" || resolved.text.contains(&secret.value));
            }
            let mut secrets: Vec<(String, String)> = resolved
                .secrets
                .into_iter()
                .map(|secret| (secret.name, secret.value))
                .collect();
            secrets.sort();
            secrets
        };
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(secrets("{{user}} {{empty}} {{nothing}}"), []);
        assert_eq!(secrets("{{header}} {{token}}"), [pair("token", "t0k")]);
        assert_eq!(
            secrets("é{{login}}é"),
            [pair("login", "ann:t0k"), pair("token", "t0k")]
        );
        // A new value each time, and both are secret.
        let sessions = secrets("{{user}}{{session}} {{session}}{{user}}");
        assert_eq!(sessions.len(), 2);
        assert!(sessions.iter().all(|(_, value)| value.starts_with("s-")));
        // A secret that only selects a name.
        assert_eq!(secrets("{{a-{{which}}}}"), [pair("which", "x")]);
        // The end of the secret became part of another variable.
        assert_eq!(resolve(&resolver, "{{open}}er}}!"), "p}qann!");
        assert_eq!(secrets("{{open}}er}}!"), [pair("open", "p}q")]);
        let whole = format!("{}{{{{loop}}}}", "<".repeat(MAX_ROUNDS));
        assert!(secrets("{{loop}}").contains(&("loop".into(), whole)));
        let preview = resolver.preview("{{login}}", &mut seeded(1));
        assert_eq!(preview.secrets.len(), 2);
    }

    #[test]
    fn analysis_shows_the_state_of_each_variable() {
        let resolver = Resolver::new(Scopes {
            environment: [row("a", "1"), secret("s", "2"), row("x-1", "3")].into(),
            globals: rows(&[("a", "4"), ("g", "{{nothing}}")]),
            ..Scopes::default()
        });
        assert_eq!(spans(&resolver, ""), []);
        assert_eq!(spans(&resolver, "a}} {{a} {a}"), [("a}} {{a} {a}", '-')]);
        assert_eq!(
            spans(&resolver, "é{{a}}{{ a }}/{{$guid}}{{$nope}}{{g}}"),
            [
                ("é", '-'),
                ("{{a}}", 'f'),
                ("{{ a }}", 'm'),
                ("/", '-'),
                ("{{$guid}}", 'd'),
                ("{{$nope}}", 'm'),
                ("{{g}}", 'f'),
            ]
        );
        assert_eq!(
            spans(&resolver, "{{{a}}}"),
            [("{", '-'), ("{{a}}", 'f'), ("}", '-')]
        );
        assert_eq!(
            resolver.analyze("{{s}}"),
            [Span {
                range: 0..5,
                kind: SpanKind::Variable {
                    token: 0..5,
                    state: State::Found {
                        scope: Scope::Environment,
                        row: 1,
                        secret: true
                    },
                },
            }]
        );
    }

    #[test]
    fn analysis_knows_names_inside_names() {
        let resolver = environment([
            row("b", "1"),
            row("x-1", "2"),
            row("c", "{{b}}"),
            secret("s", "hunter2"),
            row("loop", "{{loop}}"),
        ]);
        let text = "{{x-{{b}}}}";
        assert_eq!(resolve(&resolver, text), "2");
        assert_eq!(
            spans(&resolver, text),
            [("{{x-", 'f'), ("{{b}}", 'f'), ("}}", 'f')]
        );
        let tokens: Vec<Range<usize>> = resolver
            .analyze(text)
            .into_iter()
            .filter_map(|span| match span.kind {
                SpanKind::Variable { token, .. } => Some(token),
                SpanKind::Plain => None,
            })
            .collect();
        assert_eq!(tokens, [0..11, 4..9, 0..11]);
        assert_eq!(
            spans(&resolver, "{{x-{{c}}}}"),
            [("{{x-", 'f'), ("{{c}}", 'f'), ("}}", 'f')]
        );
        assert_eq!(
            spans(&resolver, "{{y-{{b}}}}"),
            [("{{y-", 'm'), ("{{b}}", 'f'), ("}}", 'm')]
        );
        // The outer name can't be known, so its braces are plain text.
        for (inner, state) in [("{{no}}", 'm'), ("{{$guid}}", 'd'), ("{{loop}}", 'c')] {
            assert_eq!(
                spans(&resolver, &format!("{{{{x-{inner}}}}}")),
                [("{{x-", '-'), (inner, state), ("}}", '-')]
            );
        }
        let names: Vec<String> = resolver
            .used_in(["{{y-{{b}}}}{{z-{{s}}}}"])
            .into_iter()
            .map(|usage| usage.name)
            .collect();
        // The name with a secret in it is shown as it was typed.
        assert_eq!(names, ["b", "y-1", "s", "z-{{s}}"]);
    }

    #[test]
    fn analysis_shows_the_chain_of_a_circular_reference() {
        let resolver = environment(rows(&[
            ("a", "1{{b}}"),
            ("b", "{{ok}}{{a}}"),
            ("start", "{{ok}}{{b}}"),
            ("self", "{{self}}"),
            ("ok", "{{missing}}{{$guid}}"),
            ("n-1", "{{n-{{one}}}}"),
            ("one", "1"),
        ]));
        let chain = |name: &str| match used(&resolver, &[&format!("{{{{{name}}}}}")]).remove(0).1 {
            State::Circular { chain } => chain.join(" -> "),
            _ => String::new(),
        };
        assert_eq!(chain("a"), "a -> b -> a");
        assert_eq!(chain("b"), "b -> a -> b");
        assert_eq!(chain("start"), "start -> b -> a -> b");
        assert_eq!(chain("self"), "self -> self");
        assert_eq!(chain("n-1"), "n-1 -> n-1");
        assert_eq!(chain("ok"), "");
        assert_eq!(chain("one"), "");
    }

    #[test]
    fn can_move_to_other_threads() {
        fn check<T: Send + Sync>() {}
        check::<Resolver>();
        fn check_send<T: Send>() {}
        check_send::<Generator>();
    }

    #[test]
    fn long_chains_do_not_use_the_call_stack() {
        let count = 100_000;
        let mut table: Vec<Variable> = (0..count)
            .map(|n| row(&n.to_string(), &format!("{{{{{}}}}}", n + 1)))
            .collect();
        assert_eq!(
            environment(table.clone()).used_in(["{{0}}"]).len(),
            count + 1
        );
        table.push(row(&count.to_string(), "{{0}}"));
        let State::Circular { chain } = used(&environment(table), &["{{0}}"]).remove(0).1 else {
            unreachable!()
        };
        assert_eq!(chain.len(), CHAIN_LIMIT + 1);
        assert_eq!(chain.last().unwrap(), "…");
    }

    #[test]
    fn lists_the_variables_of_all_texts_once() {
        let resolver = Resolver::new(Scopes {
            environment: rows(&[("host", "{{proto}}://{{domain}}"), ("proto", "https")]),
            collection: rows(&[("unused", "")]),
            ..Scopes::default()
        });
        assert_eq!(
            used(
                &resolver,
                &["{{host}}/{{id}}", "{{$guid}} {{id}} {{proto}}", "plain"]
            ),
            [
                ("host".into(), found(Scope::Environment, 0)),
                ("id".into(), State::Missing),
                ("$guid".into(), State::Dynamic),
                ("proto".into(), found(Scope::Environment, 1)),
                ("domain".into(), State::Missing),
            ]
        );
    }

    #[test]
    fn large_and_hostile_texts_are_fast() {
        let resolver = environment(rows(&[
            ("a", "1"),
            ("loop", "{{loop}}"),
            ("wide", &"{{a}}".repeat(1000)),
        ]));
        let size = 100_000;
        let texts = [
            "{".repeat(size),
            "}".repeat(size),
            "{{a".repeat(size),
            "{{a}}".repeat(size),
            "{{loop}}".repeat(size),
            "{{{a}}}".repeat(size),
            "{{x{{a}}}}".repeat(size),
            "{{x{{wide}}}}".repeat(size),
            "{\"a\":{\"b\":[]}}".repeat(size),
            format!("{}a{}", "{{".repeat(size), "}}".repeat(size)),
            format!("{}a{}", "{{x".repeat(size), "}}".repeat(size)),
        ];
        let start = std::time::Instant::now();
        for text in &texts {
            resolver.analyze(text);
            resolver.used_in([text]);
            resolver.preview(text, &mut seeded(1));
            let _ = resolver.resolve(text, &mut seeded(1));
        }
        // About a second in a debug build. A quadratic step would take minutes.
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }

    /// Texts with many braces and short names.
    fn braces(parts: usize) -> impl Strategy<Value = String> {
        prop::collection::vec(
            prop::sample::select(vec!["{", "}", "{{", "}}", "a", "b", "é", "{{a}}", "{{b}}"]),
            0..parts,
        )
        .prop_map(|parts| parts.concat())
    }

    fn secret_text() -> impl Strategy<Value = String> {
        let part = prop::sample::select(vec!["{{", "}}", "{", "}", "K", "L", "a", "{{b}}"]);
        prop::collection::vec(part, 0..5).prop_map(|parts| parts.concat())
    }

    /// The position of a capital letter that no reported secret covers.
    fn unreported(text: &str, secrets: &[UsedSecret]) -> Option<usize> {
        let mut covered = vec![false; text.len()];
        for UsedSecret { value, .. } in secrets {
            for start in (0..text.len()).filter(|start| text.is_char_boundary(*start)) {
                if !value.is_empty() && text[start..].starts_with(value.as_str()) {
                    covered[start..start + value.len()].fill(true);
                }
            }
        }
        text.bytes()
            .zip(covered)
            .position(|(byte, covered)| byte.is_ascii_uppercase() && !covered)
    }

    proptest! {
        #[test]
        fn finds_the_same_matches_as_a_simple_search(text in braces(24)) {
            // The shortest matches, found the slow way.
            let mut expected = Vec::new();
            let mut at = 0;
            while at < text.len() {
                let name = text.get(at..).and_then(|rest| rest.strip_prefix("{{"));
                let end = name.and_then(|name| Some((name, name.find(['{', '}'])?)));
                match end {
                    Some((name, end)) if name[end..].starts_with("}}") => {
                        expected.push(at..at + end + 4);
                        at += end + 4;
                    }
                    _ => at += 1,
                }
            }
            prop_assert_eq!(tokens(&text).collect::<Vec<_>>(), expected.clone());
            // Without any variables, the analysis shows the same matches as missing.
            let missing: Vec<Range<usize>> = environment([])
                .analyze(&text)
                .into_iter()
                .filter(|span| span.kind != SpanKind::Plain)
                .map(|span| span.range)
                .collect();
            prop_assert_eq!(missing, expected);
        }

        #[test]
        fn spans_cover_the_text(text in braces(24), a in braces(3), b in braces(3)) {
            let resolver = environment(rows(&[("a", &a), ("b", &b)]));
            let mut at = 0;
            for span in resolver.analyze(&text) {
                prop_assert_eq!(span.range.start, at);
                prop_assert!(span.range.end > at);
                at = span.range.end;
                prop_assert!(text.is_char_boundary(at));
                if let SpanKind::Variable { token, .. } = span.kind {
                    prop_assert!(token.start <= span.range.start && span.range.end <= token.end);
                    prop_assert!(text[token.clone()].starts_with("{{"));
                    prop_assert!(text[token].ends_with("}}"));
                }
            }
            prop_assert_eq!(at, text.len());
        }

        #[test]
        fn analysis_agrees_with_the_result(text in braces(24)) {
            // No value is empty or has braces, so each span tells what happens to its text.
            let table = [("a", "b"), ("b", "a"), ("ab", "x"), ("é", "ab"), ("aa", "é")];
            let resolver = environment(rows(&table));
            let mut expected = String::new();
            // The end of the variable that was replaced last. Everything inside it is gone.
            let mut replaced = 0;
            for span in resolver.analyze(&text) {
                match span.kind {
                    _ if span.range.start < replaced => {}
                    SpanKind::Variable { token, state: State::Found { row, .. } } => {
                        expected.push_str(table[row].1);
                        replaced = token.end;
                    }
                    _ => expected.push_str(&text[span.range]),
                }
            }
            prop_assert_eq!(resolve(&resolver, &text), expected);
        }

        #[test]
        fn secrets_do_not_change_the_text(text in braces(24), a in braces(3), b in braces(3)) {
            let plain = environment(rows(&[("a", &a), ("b", &b)]));
            let hidden = environment([secret("a", &a), secret("b", &b)]);
            let expected = plain.preview(&text, &mut seeded(1));
            let resolved = hidden.preview(&text, &mut seeded(1));
            prop_assert_eq!(&resolved.text, &expected.text);
        }

        #[test]
        fn every_part_of_a_secret_in_the_text_is_reported(
            text in braces(10), a in secret_text(), b in secret_text(), plain in braces(4),
            room in 0..24_usize,
        ) {
            // Only secrets have capital letters, and only the padding has an `x`.
            let resolver = environment([
                secret("a", &a),
                secret("b", &b),
                row("é", &plain),
                row("pad", &"x".repeat(PREVIEW_LIMIT - room)),
            ]);
            let padded = "{{pad}}".to_owned() + &text;
            for text in [&text, &padded] {
                let preview = resolver.preview(text, &mut seeded(1));
                let shown = preview.text.trim_start_matches('x');
                // A circular reference can grow a lot, and the check is slow.
                if shown.len() < 2000 {
                    prop_assert_eq!(unreported(shown, &preview.secrets), None);
                }
            }
        }
    }
}
