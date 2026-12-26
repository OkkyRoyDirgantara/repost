//! Which variables a collection sends to which host.
//!
//! The names are found the way they are filled in when the request is sent: round by round, with
//! the variables of the file (data model section 6.2). So a name that only appears after another
//! variable is filled in is found as well, whether it is in a value, inside another name such as
//! `{{a-{{b}}}}`, or put together from two halves.
//!
//! A file can be made so that this takes for ever. All work is counted, and when a limit is
//! reached the result says that it is not complete.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use api_core::dynamic;
use api_core::json::Value;
use api_core::model::{fill_text, is_enabled};
use api_core::url::address::{Url, sent_host};
use api_core::vars::MAX_ROUNDS;

use crate::doc::{short, text};
use crate::place::Place;
use crate::preview::{Host, HostVariables, SecretNames, UsedVariable};

/// How many bytes one text may grow by. Far above anything that is meant to be sent.
const GROWTH: usize = 1024 * 1024;
/// How many bytes are written in all.
const WORK: usize = 512 * 1024 * 1024;
/// What one look into a table costs, in the same unit.
const LOOKUP: usize = 64;
/// How many different names, and how many pairs of host and name are kept. Pairs with a secret
/// are counted on their own, so that a flood of others can't hide them.
const NAMES: usize = 20_000;
/// How many bytes all names may have together. A name can be put together from long values, so a
/// small file can hold many long ones.
const NAME_TEXT: usize = 8 * 1024 * 1024;
/// The longest name or host that is kept, in characters.
const LENGTH: usize = 200;

/// The names in one request or in one authorization, each one once, and where the first text
/// with it is.
#[derive(Default)]
pub(crate) struct Names {
    list: Vec<(u32, &'static str)>,
    seen: HashSet<u32>,
}

struct Name {
    text: String,
    in_file: bool,
    secret: bool,
}

struct Pair {
    host: u32,
    name: u32,
    requests: usize,
    last_request: usize,
    first: Place,
}

pub(crate) struct Used<'a> {
    /// The variables that count: the last one that is on, for each key.
    values: HashMap<Cow<'a, str>, Cow<'a, str>>,
    /// All keys that are switched on in the file, also the ones that a secret of the active
    /// environment replaces.
    in_file: HashSet<Cow<'a, str>>,
    secrets: &'a SecretNames,
    names: Vec<Name>,
    name_ids: HashMap<String, u32>,
    name_text: usize,
    hosts: Vec<Host>,
    host_ids: HashMap<Host, u32>,
    pairs: Vec<Pair>,
    /// How many of them have a secret.
    secret_pairs: usize,
    pair_ids: HashMap<(u32, u32), usize>,
    work: usize,
    complete: bool,
}

impl<'a> Used<'a> {
    pub(crate) fn new(variables: &'a [Value], secrets: &'a SecretNames) -> Self {
        let mut values = HashMap::new();
        let mut in_file = HashSet::new();
        for row in variables.iter().filter_map(Value::as_object) {
            let Some(key) = text(row.get("key")).filter(|_| is_enabled(row)) else {
                continue;
            };
            in_file.insert(key.clone());
            // The active environment wins over the collection, so this value is not the one that
            // is sent.
            if !secrets.environment.contains(&*key) {
                let value = row.get("value").map(fill_text).unwrap_or_default();
                values.insert(key, value.into());
            }
        }
        Self {
            values,
            in_file,
            secrets,
            names: Vec::new(),
            name_ids: HashMap::new(),
            name_text: 0,
            hosts: Vec::new(),
            host_ids: HashMap::new(),
            pairs: Vec::new(),
            secret_pairs: 0,
            pair_ids: HashMap::new(),
            work: WORK,
            complete: true,
        }
    }

    /// Notes every name in a text that is not filled in by the file.
    pub(crate) fn names_in(&mut self, at: &'static str, text: &str, names: &mut Names) {
        self.fill(at, text, names);
    }

    /// Fills in the variables of the file and notes every name that stays. `None` when a limit
    /// was reached.
    fn fill<'t>(
        &mut self,
        at: &'static str,
        text: &'t str,
        names: &mut Names,
    ) -> Option<Cow<'t, str>> {
        let mut current = Cow::Borrowed(text);
        for _ in 0..MAX_ROUNDS {
            let mut next = String::new();
            let mut copied = 0;
            let mut fits = true;
            for token in tokens(&current) {
                let name = &current[token.start + 2..token.end - 2];
                let Some(value) = self.values.get(name) else {
                    self.note(at, name, names);
                    continue;
                };
                // The names in the rest of the text still count when it has become too long.
                if fits {
                    next.push_str(&current[copied..token.start]);
                    next.push_str(value);
                    fits = next.len() <= text.len() + GROWTH;
                }
                copied = token.end;
            }
            if copied == 0 {
                return Some(current);
            }
            next.push_str(&current[copied..]);
            if !fits || !self.spend(next.len()) {
                self.complete = false;
                return None;
            }
            current = Cow::Owned(next);
        }
        Some(current)
    }

    fn spend(&mut self, work: usize) -> bool {
        let left = self.work.checked_sub(work);
        self.work = left.unwrap_or_default();
        left.is_some()
    }

    fn note(&mut self, at: &'static str, name: &str, names: &mut Names) {
        let id = match self.name_ids.get(name) {
            Some(&id) => id,
            None => {
                if dynamic::find(name).is_some() {
                    return;
                }
                let in_file = self.in_file.contains(name);
                // Globals lose against the variables of the collection.
                let secret = self.secrets.environment.contains(name)
                    || (!in_file && self.secrets.globals.contains(name));
                let is_full = self.names.len() >= NAMES || self.name_text + name.len() > NAME_TEXT;
                if is_full && !secret {
                    self.complete = false;
                    return;
                }
                self.name_text += name.len();
                let id = self.names.len() as u32;
                self.names.push(Name {
                    text: short(name, LENGTH),
                    in_file,
                    secret,
                });
                self.name_ids.insert(name.to_owned(), id);
                id
            }
        };
        if names.seen.insert(id) {
            names.list.push((id, at));
        }
    }

    /// The host that an address leads to. Notes the names in the address as well.
    pub(crate) fn host(&mut self, at: &'static str, url: &str, names: &mut Names) -> u32 {
        let host = host_of(&self.fill(at, url, names).unwrap_or(Cow::Borrowed(url)));
        if let Some(&id) = self.host_ids.get(&host) {
            return id;
        }
        let id = self.hosts.len() as u32;
        self.hosts.push(host.clone());
        self.host_ids.insert(host, id);
        id
    }

    /// Notes that a request sends these names to a host. `request` is a number of its own for
    /// each request, and `place` makes the place from the part of the document.
    pub(crate) fn send(
        &mut self,
        host: u32,
        request: usize,
        names: &Names,
        place: &dyn Fn(&'static str) -> Place,
    ) {
        if !self.spend(names.list.len() * LOOKUP) {
            self.complete = false;
            return;
        }
        for &(name, at) in &names.list {
            if let Some(&index) = self.pair_ids.get(&(host, name)) {
                let pair = &mut self.pairs[index];
                pair.requests += usize::from(pair.last_request != request);
                pair.last_request = request;
                continue;
            }
            let secret = self.names[name as usize].secret;
            let kept = if secret {
                self.secret_pairs
            } else {
                self.pairs.len() - self.secret_pairs
            };
            if kept >= NAMES {
                self.complete = false;
                continue;
            }
            self.secret_pairs += usize::from(secret);
            self.pair_ids.insert((host, name), self.pairs.len());
            self.pairs.push(Pair {
                host,
                name,
                requests: 1,
                last_request: request,
                first: place(at),
            });
        }
    }

    /// The groups in the order of the file; hosts and names with a secret first. The flag tells
    /// whether everything was looked at.
    pub(crate) fn finish(self) -> (Vec<HostVariables>, bool) {
        let mut groups: Vec<HostVariables> = Vec::new();
        let mut of_host: HashMap<u32, usize> = HashMap::new();
        for pair in self.pairs {
            let index = *of_host.entry(pair.host).or_insert_with(|| {
                groups.push(HostVariables {
                    host: self.hosts[pair.host as usize].clone(),
                    variables: Vec::new(),
                });
                groups.len() - 1
            });
            let name = &self.names[pair.name as usize];
            groups[index].variables.push(UsedVariable {
                name: name.text.clone(),
                in_file: name.in_file,
                secret: name.secret,
                requests: pair.requests,
                first: pair.first,
            });
        }
        for group in &mut groups {
            group.variables.sort_by_key(|variable| !variable.secret);
        }
        groups.sort_by_key(|group| !group.variables.iter().any(|variable| variable.secret));
        (groups, self.complete)
    }
}

/// The matches of the regular expression `/{{([^{}]*?)}}/g`, which the SDK of Postman uses.
fn tokens(text: &str) -> impl Iterator<Item = Range<usize>> {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let start = at + memchr::memmem::find(&bytes[at..], b"{{")?;
            let name = start + 2;
            let end = name + memchr::memchr2(b'{', b'}', &bytes[name..])?;
            if bytes[end..].starts_with(b"}}") {
                at = end + 2;
                return Some(start..at);
            }
            // In `{{{a}}` the match starts at the second brace.
            at = if end == name { start + 1 } else { end };
        }
    })
}

/// The host that the engine connects to, cut out and written by the same functions. After filling
/// in, a name in braces that is still there gets no special treatment. So
/// `https://{{a@evil.test/}}@good.test` goes to `evil.test`.
fn host_of(url: &str) -> Host {
    let host = Url::parse(url).host;
    if host.is_empty() {
        Host::Missing
    } else if host.contains("{{") {
        Host::Open(short(&host, LENGTH))
    } else {
        Host::Name(short(&sent_host(&host), LENGTH))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use api_core::dynamic::Generator;
    use api_core::json;
    use api_core::vars::{Resolver, Scopes, State, Variable};
    use api_engine::http::url::Target;
    use proptest::prelude::*;

    fn rows(pairs: &[(String, String)]) -> Vec<Value> {
        let row = |(key, value): &(String, String)| {
            let mut row = json::Object::new();
            row.set("key", Value::string(key.as_str()));
            row.set("value", Value::string(value.as_str()));
            Value::Object(row)
        };
        pairs.iter().map(row).collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(3_000))]

        /// The result and the names that stay are the ones of the substitution that sends.
        #[test]
        fn fills_in_like_the_resolver(
            pairs in proptest::collection::vec(("[abc]", r"([abc]|\{\{?|\}\}?|\{\{[abc]\}\}){0,5}"), 0..5),
            text in r"([abcd]|\{\{?|\}\}?|\{\{[abcd]\}\}){0,8}",
        ) {
            let rows = rows(&pairs);
            let secrets = SecretNames::default();
            let mut used = Used::new(&rows, &secrets);
            let filled = used.fill("", &text, &mut Names::default());

            let variable = |(key, value): &(String, String)| Variable {
                key: key.clone(), value: value.clone(), enabled: true, locked: false,
                secret: false,
            };
            let collection: Vec<Variable> = pairs.iter().map(variable).collect();
            let resolver = Resolver::new(Scopes { collection: collection.into(), ..Scopes::default() });
            match resolver.resolve(&text, &mut Generator::system()) {
                Ok(resolved) => {
                    // This check stops earlier than the real thing, and says so.
                    if let Some(filled) = filled {
                        prop_assert_eq!(&filled, &resolved.text);
                    } else {
                        prop_assert!(!used.complete);
                    }
                }
                Err(_) => prop_assert!(filled.is_none()),
            }
            // Every name that the static analysis calls missing is found here too.
            for usage in resolver.used_in([&text]) {
                if usage.state == State::Missing {
                    prop_assert!(used.name_ids.contains_key(&usage.name), "{}", usage.name);
                }
            }
        }

        /// The screen must never name another host than the one that gets the request.
        #[test]
        fn the_host_is_the_one_that_the_engine_connects_to(
            url in r"( |https?|ftp|://|:|/|\\|@|\?|#|\.|\[|\]|\{\{|\}\}|%65|%2e|%2F|%|a|B|\u{430}|ü|1|0x7f|127|:80){0,12}",
        ) {
            assert_host(&url)?;
        }
    }

    fn assert_host(url: &str) -> Result<(), TestCaseError> {
        // The engine refuses other hosts, so nothing is sent.
        if let Ok(target) = Target::new(&Url::parse(url), true) {
            match host_of(url) {
                Host::Name(host) => prop_assert_eq!(host, target.host, "{}", url),
                Host::Open(_) => prop_assert!(target.host.contains("{{"), "{}", url),
                Host::Missing => prop_assert!(false, "{} goes to {}", url, target.host),
            }
        }
        Ok(())
    }

    #[test]
    fn hosts_are_compared_in_one_form() {
        let name = |host: &str| Host::Name(host.to_owned());
        let open = |host: &str| Host::Open(host.to_owned());
        for (url, host) in [
            ("https://API.Example.com/x", name("api.example.com")),
            (
                "https://user:pw@a.test:8443/x?y=https://b.test",
                name("a.test"),
            ),
            ("a.test/x", name("a.test")),
            ("https://good.test\\@evil.test/", name("good.test")),
            ("https://good.test?@evil.test/", name("good.test")),
            ("https://good.test@evil.test/", name("evil.test")),
            ("http://[::1]:80/", name("[::1]")),
            ("https://127.0.0.1", name("127.0.0.1")),
            ("https://2130706433/", name("127.0.0.1")),
            ("https://%65vil.test", name("evil.test")),
            // The first letter is Cyrillic.
            ("https://\u{430}pple.com", name("xn--pple-43d.com")),
            ("https://b\u{fc}cher.test", name("xn--bcher-kva.test")),
            ("https://{{host}}/x", open("{{host}}")),
            ("{{baseUrl}}/x", open("{{baseUrl}}")),
            ("https://{{sub}}.a.test/x", open("{{sub}}.a.test")),
            ("https://a.test:{{port}}/x", name("a.test")),
            ("{{scheme}}://a.test/x", name("a.test")),
            ("https://{{u@evil.test/}}@good.test/", name("evil.test")),
            ("/only/a/path", Host::Missing),
            ("", Host::Missing),
        ] {
            assert_eq!(host_of(url), host, "{url}");
            assert_host(url).unwrap();
        }
    }
}
