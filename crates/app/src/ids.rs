//! Numbers for the ids of stored items.
//!
//! The store names items with text ids, the widgets of the kit with numbers. A number is
//! given once and stays with its id as long as the app runs.

use std::collections::HashMap;

#[derive(Debug, Default, Clone)]
pub struct Ids {
    numbers: HashMap<String, u64>,
    texts: Vec<String>,
}

impl Ids {
    /// The number of `id`. A new id gets the next number; 0 is never used.
    pub fn number(&mut self, id: &str) -> u64 {
        if let Some(number) = self.numbers.get(id) {
            return *number;
        }
        self.texts.push(id.to_owned());
        let number = self.texts.len() as u64;
        self.numbers.insert(id.to_owned(), number);
        number
    }

    /// The number of an id that was seen before.
    pub fn find(&self, id: &str) -> Option<u64> {
        self.numbers.get(id).copied()
    }

    pub fn text(&self, number: u64) -> Option<&str> {
        let index = usize::try_from(number.checked_sub(1)?).ok()?;
        self.texts.get(index).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_keeps_its_number() {
        let mut ids = Ids::default();
        let a = ids.number("a");
        let b = ids.number("b");
        assert_ne!(a, b);
        assert_eq!(ids.number("a"), a);
        assert_eq!(ids.find("b"), Some(b));
        assert_eq!(ids.find("c"), None);
        assert_eq!(ids.text(a), Some("a"));
        assert_eq!(ids.text(0), None);
        assert_eq!(ids.text(99), None);
    }
}
