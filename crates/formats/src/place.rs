//! Where something is in a Postman file, for lists of warnings and secrets.

use std::fmt;
use std::sync::Arc;

use api_core::json::Object;

use crate::doc::{UNTITLED, short, text};

/// The longest name of a folder, request or example that is kept, in characters.
const NAME_LIMIT: usize = 120;
/// How many names a line shows at the start and at the end. The parser allows hundreds.
const SHOWN: (usize, usize) = (3, 5);

/// A folder or request, and the way to it from the top.
#[derive(PartialEq, Eq)]
pub(crate) struct Level {
    parent: Option<Arc<Level>>,
    index: usize,
    name: Option<Box<str>>,
    is_folder: bool,
}

impl Level {
    pub(crate) fn new(parent: Option<&Arc<Level>>, index: usize, item: &Object) -> Arc<Self> {
        Arc::new(Self {
            parent: parent.cloned(),
            index,
            name: text(item.get("name")).map(|name| short(&name, NAME_LIMIT).into()),
            is_folder: item.contains_key("item"),
        })
    }

    /// From the top down.
    fn way(self: &Arc<Self>) -> Vec<&Level> {
        let mut way = vec![&**self];
        while let Some(parent) = way.last().and_then(|level| level.parent.as_ref()) {
            way.push(parent);
        }
        way.reverse();
        way
    }
}

/// What a [`Place`] belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Holder {
    /// The collection itself, the environment or the globals.
    File,
    Folder,
    Request,
    /// A saved response of a request.
    Example,
}

/// The folders and the item from the top down, and the member inside.
///
/// `Display` writes it for a person: `Users / Get user`, or `Users / Get user / 200 OK` for an
/// example. It is empty for the file itself. All names come from the file. They are cut, have no
/// line breaks, and `…` stands for the ones in the middle of a very long way.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    item: Option<Arc<Level>>,
    example: Option<(usize, Option<Box<str>>)>,
    inside: Box<str>,
}

impl Place {
    /// `inside` is the path from the file or the item, such as `request.auth`.
    pub(crate) fn new(item: Option<&Arc<Level>>, inside: impl Into<Box<str>>) -> Self {
        Self {
            item: item.cloned(),
            example: None,
            inside: inside.into(),
        }
    }

    pub(crate) fn in_example(
        item: Option<&Arc<Level>>,
        index: usize,
        name: Option<&str>,
        inside: impl Into<Box<str>>,
    ) -> Self {
        Self {
            item: item.cloned(),
            example: Some((index, name.map(|name| short(name, NAME_LIMIT).into()))),
            inside: inside.into(),
        }
    }

    pub fn holder(&self) -> Holder {
        match (&self.example, &self.item) {
            (Some(_), _) => Holder::Example,
            (None, Some(item)) if item.is_folder => Holder::Folder,
            (None, Some(_)) => Holder::Request,
            (None, None) => Holder::File,
        }
    }

    /// The names of the folders and of the item, from the top down. `None` for one without a name.
    pub fn names(&self) -> Vec<Option<&str>> {
        let way = self.item.iter().flat_map(Level::way);
        way.map(|level| level.name.as_deref()).collect()
    }

    /// The name of the saved response, when the place is in one.
    pub fn example(&self) -> Option<&str> {
        self.example.as_ref()?.1.as_deref()
    }

    /// The path in the JSON of the file: `item[0].item[2].request.auth`.
    pub fn path(&self) -> String {
        let mut path = String::new();
        for level in self.item.iter().flat_map(Level::way) {
            path.push_str(&format!("item[{}].", level.index));
        }
        if let Some((index, _)) = &self.example {
            path.push_str(&format!("response[{index}]."));
        }
        path.push_str(&self.inside);
        path.truncate(path.trim_end_matches('.').len());
        path
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let example = self.example.as_ref().map(|(_, name)| name.as_deref());
        let names: Vec<Option<&str>> = self.names().into_iter().chain(example).collect();
        let (start, end) = SHOWN;
        let hidden = start..names.len().saturating_sub(end);
        for (index, name) in names.into_iter().enumerate() {
            if hidden.contains(&index) && index > hidden.start {
                continue;
            }
            if index > 0 {
                f.write_str(" / ")?;
            }
            let name = name.filter(|name| !name.trim().is_empty());
            f.write_str(match name {
                _ if index == hidden.start && !hidden.is_empty() => "…",
                name => name.unwrap_or(UNTITLED),
            })?;
        }
        Ok(())
    }
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Place({:?}, {})", self.to_string(), self.path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api_core::json::Value;

    fn item(name: Option<&str>, folder: bool) -> Object {
        let mut item = Object::new();
        if let Some(name) = name {
            item.set("name", Value::string(name));
        }
        if folder {
            item.set("item", Value::Array(Vec::new()));
        }
        item
    }

    #[test]
    fn a_place_has_a_path_and_a_text_for_a_person() {
        let users = Level::new(None, 3, &item(Some("Users"), true));
        let request = Level::new(Some(&users), 0, &item(None, false));

        let place = Place::new(Some(&request), "request.auth");
        assert_eq!(place.path(), "item[3].item[0].request.auth");
        assert_eq!(place.to_string(), "Users / Untitled");
        assert_eq!(place.names(), [Some("Users"), None]);
        assert_eq!(place.holder(), Holder::Request);

        let place = Place::in_example(Some(&request), 1, Some("200\nOK"), "header[2]");
        assert_eq!(place.path(), "item[3].item[0].response[1].header[2]");
        assert_eq!(place.to_string(), "Users / Untitled / 200 OK");
        assert_eq!(
            (place.example(), place.holder()),
            (Some("200 OK"), Holder::Example)
        );

        let place = Place::new(Some(&users), "");
        assert_eq!(
            (place.path().as_str(), place.holder()),
            ("item[3]", Holder::Folder)
        );
        let place = Place::new(None, "variable[1]");
        assert_eq!(
            (place.path().as_str(), place.to_string().as_str()),
            ("variable[1]", "")
        );
        assert_eq!(place.holder(), Holder::File);
    }

    #[test]
    fn a_long_way_is_cut_in_the_middle() {
        let place = |levels: usize| {
            let mut level = None;
            for index in 0..levels {
                level = Some(Level::new(
                    level.as_ref(),
                    index,
                    &item(Some(&format!("F{index}")), true),
                ));
            }
            Place::new(level.as_ref(), "").to_string()
        };
        assert_eq!(place(8), "F0 / F1 / F2 / F3 / F4 / F5 / F6 / F7");
        assert_eq!(place(9), "F0 / F1 / F2 / … / F4 / F5 / F6 / F7 / F8");
        assert_eq!(
            place(400),
            "F0 / F1 / F2 / … / F395 / F396 / F397 / F398 / F399"
        );
    }
}
