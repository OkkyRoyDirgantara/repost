//! Items of a collection and the order of their scripts.

use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Event {
    pub listen: String,
    pub script_id: Option<String>,
    /// Name of the collection, folder or request that holds the script.
    pub owner: String,
    pub raw: Value,
    pub empty: bool,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// Names from the collection down to the item.
    pub path: Vec<String>,
    pub request: Value,
    /// Scripts of the collection, then each folder from outer to inner, then the item.
    pub events: Vec<Event>,
}

fn own_events(node: &Value, owner: &str) -> Vec<Event> {
    let list = node.get("event").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    list.iter()
        .filter(|e| e.get("disabled").and_then(Value::as_bool) != Some(true))
        .filter_map(|e| {
            let script = e.get("script")?;
            let empty = match script.get("exec") {
                Some(Value::Array(a)) => a.iter().all(|l| l.as_str().is_none_or(|l| l.trim().is_empty())),
                Some(Value::String(s)) => s.trim().is_empty(),
                _ => true,
            };
            Some(Event {
                listen: e.get("listen")?.as_str()?.to_owned(),
                script_id: script.get("id").and_then(Value::as_str).map(Into::into),
                owner: owner.to_owned(),
                raw: e.clone(),
                empty,
            })
        })
        .collect()
}

/// All requests in order, each with the scripts it inherits.
pub fn items(collection: &Value) -> Vec<Item> {
    fn walk(node: &Value, path: &[String], events: &[Event], out: &mut Vec<Item>) {
        for child in node.get("item").and_then(Value::as_array).into_iter().flatten() {
            let name = child.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
            let mut path = path.to_vec();
            path.push(name.clone());
            let mut events = events.to_vec();
            events.extend(own_events(child, &name));
            if child.get("item").is_some() {
                walk(child, &path, &events, out);
            } else if let Some(request) = child.get("request") {
                let id = child.get("id").and_then(Value::as_str).map_or_else(crate::uuid, Into::into);
                out.push(Item { id, name, path, request: request.clone(), events });
            }
        }
    }
    let name = collection.pointer("/info/name").and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut out = Vec::new();
    walk(collection, std::slice::from_ref(&name), &own_events(collection, &name), &mut out);
    out
}
