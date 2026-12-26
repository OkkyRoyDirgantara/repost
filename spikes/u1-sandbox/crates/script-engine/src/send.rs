//! One request with all its scripts, and a run over a whole collection.
//! Follows `item.command.js` and `event.command.js` of postman-runtime 7.57.0.

use crate::{
    collection::Item,
    host::{Host, HostError},
    http,
    run::{Job, Runner, ScriptResult, response_json},
    scopes::Scopes,
};
use serde_json::{Value, json};

/// Parts of a request that a Pre-request script may change.
const MUTABLE: [&str; 5] = ["url", "method", "header", "body", "auth"];

pub struct SendResult {
    pub skipped: bool,
    pub next_request: Option<Value>,
    pub visualizer: Option<Value>,
}

impl Runner {
    /// `new_host` starts a process; it is asked again when one was lost.
    pub fn send(
        &mut self,
        item: &Item,
        scopes: &mut Scopes,
        host: &mut Option<Host>,
        new_host: &dyn Fn() -> Result<Host, HostError>,
    ) -> Result<SendResult, HostError> {
        self.log.push(json!({ "t": "beforeItem", "item": item.name }));
        // The cookie rule uses the host as it is before any script runs.
        let url = item.request.get("url").map(|u| scopes.resolve(&http::url_text(u))).unwrap_or_default();
        self.rules.main_host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(Into::into)).unwrap_or_default();

        let mut request = item.request.clone();
        let mut out = SendResult { skipped: false, next_request: None, visualizer: None };
        let mut context = Value::Null;
        for r in self.phase("prerequest", item, scopes, &mut request, &mut context, None, host, new_host)? {
            out.skipped |= r.skipped;
            out.next_request = r.next_request.or(out.next_request);
            out.visualizer = r.visualizer.or(out.visualizer);
        }
        if out.skipped {
            self.log.push(json!({ "t": "item", "item": item.name, "skipped": true, "visualizer": null }));
            return Ok(out);
        }

        let jar = self.jar.clone();
        let sent = http::send(&request, scopes, &jar, &mut |_| true);
        let method = sent.request.get("method").cloned().unwrap_or_default();
        let mut body = None;
        context = json!({});
        match sent.response {
            Ok(r) => {
                self.log.push(json!({ "t": "request", "item": item.name, "error": null, "method": method, "code": r.code }));
                context["cookies"] = jar.lock().map(|j| j.list(&sent.host, &sent.path)).unwrap_or_default();
                let (response, bytes) = response_json(r);
                context["response"] = response;
                body = Some(bytes);
            }
            Err(e) => self.log.push(json!({ "t": "request", "item": item.name, "error": e, "method": method })),
        }
        request = sent.request;
        let mut tests_visualizer = None;
        for r in self.phase("test", item, scopes, &mut request, &mut context, body.as_deref(), host, new_host)? {
            out.next_request = r.next_request.or(out.next_request);
            tests_visualizer = r.visualizer.or(tests_visualizer);
        }
        out.visualizer = tests_visualizer.or(out.visualizer);
        self.log.push(json!({ "t": "item", "item": item.name, "skipped": false, "visualizer": out.visualizer }));
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn phase(
        &mut self,
        listen: &str,
        item: &Item,
        scopes: &mut Scopes,
        request: &mut Value,
        extra: &mut Value,
        body: Option<&[u8]>,
        host: &mut Option<Host>,
        new_host: &dyn Fn() -> Result<Host, HostError>,
    ) -> Result<Vec<ScriptResult>, HostError> {
        let mut results = Vec::new();
        for event in item.events.iter().filter(|e| e.listen == listen && !e.empty) {
            let mut context = json!({
                "_variables": scopes.local.to_json(),
                "environment": scopes.environment.to_json(),
                "globals": scopes.globals.to_json(),
                "collectionVariables": scopes.collection.to_json(),
                "data": {},
                "request": request,
            });
            for (k, v) in extra.as_object().into_iter().flatten() {
                context[k] = v.clone();
            }
            let job = Job {
                event: &event.raw,
                label: event.script_id.as_deref(),
                context,
                legacy: json!({ "_itemId": item.id, "_itemName": item.name, "_itemPath": item.path, "_eventItemName": event.owner }),
                cursor: json!({ "iteration": 0, "cycles": 1 }),
                body,
            };
            let live = match host {
                Some(h) => h,
                None => host.insert(new_host()?),
            };
            let r = self.run(live, job);
            if r.host_lost {
                *host = None;
            }
            // Changes made before an error count as well.
            r.local.apply(&mut scopes.local);
            r.environment.apply(&mut scopes.environment);
            r.collection.apply(&mut scopes.collection);
            r.globals.apply(&mut scopes.globals);
            if let Some(new) = &r.request
                && listen == "prerequest"
            {
                keep_changes(request, new);
            }
            let stop = r.skipped;
            results.push(r);
            if stop {
                break;
            }
        }
        Ok(results)
    }

    /// Runs all items like the Collection Runner, with `setNextRequest`.
    pub fn run_all(
        &mut self,
        items: &[Item],
        scopes: &mut Scopes,
        new_host: &dyn Fn() -> Result<Host, HostError>,
    ) -> Result<(), HostError> {
        let mut at = 0;
        while let Some(item) = items.get(at) {
            // One process per send, so items never share an engine.
            let mut host = None;
            let r = self.send(item, scopes, &mut host, new_host)?;
            at = match r.next_request {
                None => at + 1,
                Some(name) => {
                    let name = name.as_str().unwrap_or_default();
                    let by = |f: &dyn Fn(&Item) -> bool| items.iter().rposition(f);
                    match by(&|i| i.id == name).or_else(|| by(&|i| i.name == name)) {
                        Some(i) => i,
                        None => return Ok(()),
                    }
                }
            };
        }
        Ok(())
    }
}

/// Takes over the allowed parts. File locations that were not in the request
/// before are refused, or a script could make the engine send any file.
fn keep_changes(request: &mut Value, new: &Value) {
    let known = files(request);
    for key in MUTABLE {
        match new.get(key) {
            Some(v) => request[key] = v.clone(),
            None => {
                if let Some(o) = request.as_object_mut() {
                    o.shift_remove(key);
                }
            }
        }
    }
    let added = files(request).into_iter().any(|f| !known.contains(&f));
    if added && let Some(body) = request.get_mut("body") {
        body["file"] = Value::Null;
        if let Some(rows) = body.get_mut("formdata").and_then(Value::as_array_mut) {
            rows.retain(|r| r.get("type").and_then(Value::as_str) != Some("file"));
        }
    }
}

fn files(request: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |v: Option<&Value>| match v {
        Some(Value::String(s)) => out.push(s.clone()),
        Some(Value::Array(a)) => out.extend(a.iter().filter_map(Value::as_str).map(Into::into)),
        _ => {}
    };
    add(request.pointer("/body/file/src"));
    for r in request.pointer("/body/formdata").and_then(Value::as_array).into_iter().flatten() {
        add(r.get("src"));
    }
    out
}
