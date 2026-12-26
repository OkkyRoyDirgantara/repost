//! Sentences that repeat what the user typed or named, for more than one screen.

use api_core::app::APP_NAME;
use api_ui_kit::widget::label::one_line;

/// The longest piece of a typed text that a sentence repeats, and of a name in a menu.
const TYPED: usize = 40;
/// The longest piece of a name that a question repeats. A longer one would push the answers
/// out of the window.
const NAME: usize = 80;

fn shortened(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A name as one short line for what macOS draws itself: whatever an import put into it, it
/// is no line break there, no change of direction and no megabyte.
fn outside(name: &str, most: usize) -> String {
    let line = one_line(name.into());
    let words: Vec<&str> = line.split_whitespace().collect();
    shortened(&words.join(" "), most)
}

/// The title of the window while the item with this name is on the screen.
pub fn window_title(name: &str) -> String {
    match outside(name, NAME) {
        name if name.is_empty() => APP_NAME.to_owned(),
        name => format!("{name} - {APP_NAME}"),
    }
}

/// A name for a question or a warning.
pub fn name(name: &str) -> String {
    shortened(name, NAME)
}

/// How the entry Undo begins while it would bring a deleted item back. The palette finds the
/// entry by these words and not by the name behind them: what is typed there is a command.
pub const UNDO_DELETE: &str = "Undo Delete";

/// The title of Undo in the Edit menu and in the palette while it would bring `name` back.
pub fn undo_delete(name: &str) -> String {
    format!("{UNDO_DELETE} \"{}\"", outside(name, TYPED))
}

/// A span of time in the largest unit that fits.
pub fn time_span(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..=119 => (seconds, "second"),
        120..=7_199 => (seconds / 60, "minute"),
        7_200..=172_799 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s}")
}

/// `1234567` as `1,234,567`.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "1 message", "1,234 messages".
pub fn plural(number: u64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        grouped(number),
        if number == 1 { one } else { many }
    )
}

/// What a search that found nothing says (ui-spec section 10).
pub fn nothing_matches(typed: &str) -> String {
    format!("Nothing matches \"{}\"", shortened(typed.trim(), TYPED))
}

/// The same for a list of commands.
pub fn no_command_matches(typed: &str) -> String {
    format!("No command matches \"{}\"", shortened(typed.trim(), TYPED))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_between_two_letters() {
        assert_eq!(nothing_matches(" zebra "), "Nothing matches \"zebra\"");
        let long = "é".repeat(TYPED + 1);
        let cut = format!("No command matches \"{}…\"", "é".repeat(TYPED));
        assert_eq!(no_command_matches(&long), cut);
        assert_eq!(name(&"n".repeat(NAME)), "n".repeat(NAME));
        assert_eq!(name(&"n".repeat(NAME + 1)).chars().count(), NAME + 1);
        assert_eq!(undo_delete("Orders"), "Undo Delete \"Orders\"");
        assert_eq!(undo_delete("a\n b"), "Undo Delete \"a b\"");
        let cut = format!("Undo Delete \"{}…\"", "é".repeat(TYPED));
        assert_eq!(undo_delete(&long), cut);
    }

    #[test]
    fn a_span_of_time_is_told_in_one_unit() {
        assert_eq!(time_span(1), "1 second");
        assert_eq!(time_span(3_600), "60 minutes");
        assert_eq!(time_span(7_200), "2 hours");
        assert_eq!(time_span(2_592_000), "30 days");
    }

    #[test]
    fn a_name_is_harmless_where_macos_draws_it() {
        assert_eq!(window_title("Orders"), format!("Orders - {APP_NAME}"));
        assert_eq!(window_title("a\r\n\0b"), format!("a b - {APP_NAME}"));
        assert_eq!(window_title(" \n"), APP_NAME);
        for title in [window_title("\u{202e}exe"), undo_delete("\u{2066}exe")] {
            assert!(!title.contains(['\u{202e}', '\u{2066}']), "{title:?}");
            assert!(title.contains("exe"));
        }
        assert!(window_title(&"n".repeat(1_000_000)).chars().count() < 120);
    }
}
