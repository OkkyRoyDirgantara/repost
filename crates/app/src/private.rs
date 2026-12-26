//! Keeps what the user typed out of debug output.
//!
//! Messages are printed by test tools and may end up in logs. Names, addresses and whole
//! documents travel in messages, so they are wrapped in [`Hidden`].

use std::fmt;
use std::ops::{Deref, DerefMut};

/// A value whose debug output says nothing about it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Hidden<T>(pub T);

impl<T> Hidden<T> {
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> fmt::Debug for Hidden<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

impl<T> Deref for Hidden<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for Hidden<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T> From<T> for Hidden<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_shows_nothing_of_the_value() {
        let secret = Hidden("token-123".to_owned());
        assert_eq!(format!("{secret:?}"), "<hidden>");
        assert_eq!(format!("{:?}", Some(&secret)), "Some(<hidden>)");
        assert_eq!(secret.len(), 9);
        assert_eq!(secret.into_inner(), "token-123");
    }
}
