//! Undo and redo message handlers.

use iced::Task;

use crate::canvas_editor::{CodeEditor, Message};

impl CodeEditor {
    /// Handles undo operations.
    ///
    /// # Returns
    ///
    /// A `Task<Message>` that scrolls to cursor if undo succeeded
    pub(crate) fn handle_undo_msg(&mut self) -> Task<Message> {
        // End any current grouping before undoing
        self.end_grouping_if_active();

        self.apply_history_step(false)
    }

    /// Handles redo operations.
    ///
    /// # Returns
    ///
    /// A `Task<Message>` that scrolls to cursor if redo succeeded
    pub(crate) fn handle_redo_msg(&mut self) -> Task<Message> {
        self.apply_history_step(true)
    }

    /// Undoes (`redo == false`) or redoes the last history step.
    ///
    /// On success the primary cursor lands where the command left it, the
    /// selection is cleared, and the edit is finished as if typed. Returns a
    /// task that scrolls to the cursor, or `Task::none()` when there was
    /// nothing to undo or redo.
    fn apply_history_step(&mut self, redo: bool) -> Task<Message> {
        let mut cursor_pos = self.cursors.primary_position();
        let applied = if redo {
            self.history.redo(&mut self.buffer, &mut cursor_pos)
        } else {
            self.history.undo(&mut self.buffer, &mut cursor_pos)
        };
        if !applied {
            return Task::none();
        }
        self.cursors.primary_mut().position = cursor_pos;
        self.clear_selection();
        // The command knows where its changes start. A composite such as
        // "Replace All" reports the first of its parts, so the colors before
        // that line stay instead of flashing.
        self.pre_edit_line = self.history.first_line_of_last_step(redo);
        self.pre_edit_last_line = usize::MAX;
        self.finish_edit_operation();
        self.scroll_to_cursor()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Colors and wrapping kept across an undo must match a fresh editor.
    #[test]
    fn caches_stay_correct_through_random_edits_undo_and_redo() {
        let state = |editor: &CodeEditor| {
            let (set, syntax, theme) = editor.resolve_syntax();
            let (Some(syntax), Some(theme)) = (syntax, theme) else {
                return Vec::new();
            };
            (0..editor.buffer.line_count())
                .map(|line| {
                    let spans = editor
                        .highlighted_line_cached(line, syntax, theme, set);
                    spans.as_ref().clone()
                })
                .collect::<Vec<_>>()
        };
        let mut seed = 7u64;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) % n
        };
        let start = "let a = 1;\n/* b */\nconst c = `d`;\n".repeat(6);
        let mut editor = CodeEditor::new(&start, "js");
        editor.request_focus();
        let _ = editor.update(&Message::CanvasFocusGained);
        editor.set_wrap_enabled(true);
        for step in 0..600 {
            let line = next(editor.buffer.line_count() as u64) as usize;
            let col = next(editor.buffer.line_len(line) as u64 + 1) as usize;
            let message = match next(14) {
                0 => Message::CharacterInput('`'),
                1 => Message::CharacterInput('x'),
                2 => Message::Paste("/*\n1".to_owned()),
                3 => Message::Paste("*/ 'q'".to_owned()),
                4 => Message::Enter,
                5 => Message::Backspace,
                6 => Message::Delete,
                7 => Message::MoveLineDown,
                8 => Message::DuplicateLineUp,
                9 => Message::ToggleComment,
                10 => Message::Redo,
                _ => Message::Undo,
            };
            let moves = !matches!(message, Message::Undo | Message::Redo);
            if moves {
                let _ = editor.set_cursor(line, col);
                if next(3) == 0 {
                    let _ = editor.update(&Message::ArrowKey(
                        crate::ArrowDirection::Down,
                        true,
                    ));
                }
            }
            let _ = editor.update(&message);
            let mut fresh = CodeEditor::new(&editor.content(), "js");
            fresh.set_wrap_enabled(true);
            assert_eq!(state(&editor), state(&fresh), "{step}: {message:?}");
            assert_eq!(
                editor.visual_lines_cached(300.0),
                fresh.visual_lines_cached(300.0),
                "{step}: {message:?}"
            );
            // The new editor may have taken the focus.
            editor.request_focus();
        }
    }

    #[test]
    fn test_apply_history_step_round_trips_and_reports_empty_history() {
        let mut editor = CodeEditor::new("ab", "rs");
        editor.request_focus();
        editor.has_canvas_focus = true;
        editor.focus_locked = false;
        editor.cursors.primary_mut().position = (0, 2);
        let _ = editor.update(&Message::CharacterInput('c'));
        editor.end_grouping_if_active();

        let _ = editor.apply_history_step(false);
        assert_eq!(editor.buffer.line(0), "ab");
        assert_eq!(editor.cursors.primary_position(), (0, 2));

        let _ = editor.apply_history_step(true);
        assert_eq!(editor.buffer.line(0), "abc");

        // Nothing left to redo: the buffer is untouched.
        let revision = editor.buffer_revision;
        let _ = editor.apply_history_step(true);
        assert_eq!(editor.buffer_revision, revision);
    }

    #[test]
    fn test_undo_char_insert() {
        let mut editor = CodeEditor::new("hello", "py");
        // Ensure editor has focus for character input
        editor.request_focus();
        editor.has_canvas_focus = true;
        editor.focus_locked = false;

        editor.cursors.primary_mut().position = (0, 5);

        // Type a character
        let _ = editor.update(&Message::CharacterInput('!'));
        assert_eq!(editor.buffer.line(0), "hello!");
        assert_eq!(editor.cursors.primary_position(), (0, 6));

        // Undo should remove it (but first end the grouping)
        editor.history.end_group();
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "hello");
        assert_eq!(editor.cursors.primary_position(), (0, 5));
    }

    #[test]
    fn test_undo_redo_char_insert() {
        let mut editor = CodeEditor::new("hello", "py");
        // Ensure editor has focus for character input
        editor.request_focus();
        editor.has_canvas_focus = true;
        editor.focus_locked = false;

        editor.cursors.primary_mut().position = (0, 5);

        // Type a character
        let _ = editor.update(&Message::CharacterInput('!'));
        editor.history.end_group();

        // Undo
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "hello");

        // Redo
        let _ = editor.update(&Message::Redo);
        assert_eq!(editor.buffer.line(0), "hello!");
        assert_eq!(editor.cursors.primary_position(), (0, 6));
    }

    #[test]
    fn test_undo_backspace() {
        let mut editor = CodeEditor::new("hello", "py");
        editor.focus_for_test();
        editor.cursors.primary_mut().position = (0, 5);

        // Backspace
        let _ = editor.update(&Message::Backspace);
        assert_eq!(editor.buffer.line(0), "hell");
        assert_eq!(editor.cursors.primary_position(), (0, 4));

        // Undo
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "hello");
        assert_eq!(editor.cursors.primary_position(), (0, 5));
    }

    #[test]
    fn test_undo_backspace_line_merge() {
        // Backspace at column 0 merges two lines; undo must restore both
        // without duplicating the merged line.
        let mut editor = CodeEditor::new("hello\nworld", "py");
        editor.focus_for_test();
        editor.cursors.set_single((1, 0));

        let _ = editor.update(&Message::Backspace);
        assert_eq!(editor.content(), "helloworld");
        assert_eq!(editor.cursors.primary_position(), (0, 5));

        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.content(), "hello\nworld");
        assert_eq!(editor.cursors.primary_position(), (1, 0));
    }

    #[test]
    fn test_undo_newline() {
        let mut editor = CodeEditor::new("hello world", "py");
        editor.cursors.primary_mut().position = (0, 5);

        // Insert newline
        let _ = editor.update(&Message::Enter);
        assert_eq!(editor.buffer.line(0), "hello");
        assert_eq!(editor.buffer.line(1), " world");
        assert_eq!(editor.cursors.primary_position(), (1, 0));

        // Undo
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "hello world");
        assert_eq!(editor.cursors.primary_position(), (0, 5));
    }

    #[test]
    fn test_undo_grouped_typing() {
        let mut editor = CodeEditor::new("hello", "py");
        // Ensure editor has focus for character input
        editor.request_focus();
        editor.has_canvas_focus = true;
        editor.focus_locked = false;

        editor.cursors.primary_mut().position = (0, 5);

        // Type multiple characters (they should be grouped)
        let _ = editor.update(&Message::CharacterInput(' '));
        let _ = editor.update(&Message::CharacterInput('w'));
        let _ = editor.update(&Message::CharacterInput('o'));
        let _ = editor.update(&Message::CharacterInput('r'));
        let _ = editor.update(&Message::CharacterInput('l'));
        let _ = editor.update(&Message::CharacterInput('d'));

        assert_eq!(editor.buffer.line(0), "hello world");

        // End the group
        editor.history.end_group();

        // Single undo should remove all grouped characters
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "hello");
        assert_eq!(editor.cursors.primary_position(), (0, 5));
    }

    #[test]
    fn test_multiple_undo_redo() {
        let mut editor = CodeEditor::new("a", "py");
        // Ensure editor has focus for character input
        editor.request_focus();
        editor.has_canvas_focus = true;
        editor.focus_locked = false;

        editor.cursors.primary_mut().position = (0, 1);

        // Make several changes
        let _ = editor.update(&Message::CharacterInput('b'));
        editor.history.end_group();

        let _ = editor.update(&Message::CharacterInput('c'));
        editor.history.end_group();

        let _ = editor.update(&Message::CharacterInput('d'));
        editor.history.end_group();

        assert_eq!(editor.buffer.line(0), "abcd");

        // Undo all
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "abc");

        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "ab");

        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.buffer.line(0), "a");

        // Redo all
        let _ = editor.update(&Message::Redo);
        assert_eq!(editor.buffer.line(0), "ab");

        let _ = editor.update(&Message::Redo);
        assert_eq!(editor.buffer.line(0), "abc");

        let _ = editor.update(&Message::Redo);
        assert_eq!(editor.buffer.line(0), "abcd");
    }
}
