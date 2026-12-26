//! The section "Scripts" of a request, a folder or a collection: the script that runs before a
//! request and the one that runs after its response (ui-spec section 6.2).
//!
//! The document is the truth, as everywhere on a page: every change of an editor is written
//! into it at once. An editor exists from the first look at it and keeps its undo history.

use api_core::json::Value;
use api_core::model::{Item, ScriptWhen};
use api_editor::code::{Editor, Language, Look, Message as EditorMessage};
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, outlined, row, spring};
use api_ui_kit::tokens::{DARK, LIGHT, metric, radius};
use api_ui_kit::widget::banner::{BannerKind, banner};
use api_ui_kit::widget::button::{dot, line, secondary};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::field::EditCommand;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action};
use api_ui_kit::widget::popover::Placement;
use api_ui_kit::widget::pressable::{Look as Paint, pressable};
use api_ui_kit::{focus, font, icon as icons};
use iced::Task;
use iced::advanced::widget::Id;
use iced::widget::Column as Rows;

/// "Pre-request" and "Post-response" are `page-script-0` and `page-script-1`.
const KINDS: &str = "page-script";
pub const EXAMPLES: &str = "page-script-examples";
pub const REVIEW: &str = "page-script-review";
/// What the strip above the editor says while the scripts do not run.
pub const OFF: &str = "Scripts in this imported collection are off.";
pub const OFF_UNTIL_SAVED: &str = "Scripts in this request are off.";

/// Whether the scripts on a page run, and what turns them on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Runs {
    #[default]
    Yes,
    /// The item, or something above it, came from elsewhere and was not reviewed yet.
    AfterReview,
    /// The content came from such an item, and stands nowhere in the tree.
    AfterSave,
}

pub fn kind_id(when: ScriptWhen) -> Id {
    Id::from(format!("{KINDS}-{}", at(when)))
}

#[derive(Debug, Clone)]
pub enum Msg {
    Pick(ScriptWhen),
    Editor(ScriptWhen, EditorMessage),
    /// Writes the example with this number at the cursor.
    Example(usize),
    /// Asks for the dialog in which scripts are turned on.
    Review,
}

/// The scripts as they were when the section was opened.
struct First {
    texts: [String; 2],
    events: Option<Value>,
}

pub struct State {
    when: ScriptWhen,
    editors: [Option<Editor>; 2],
    first: Option<First>,
    dark: bool,
    look: Look,
}

impl Default for State {
    fn default() -> Self {
        Self {
            when: ScriptWhen::PreRequest,
            editors: [None, None],
            first: None,
            dark: false,
            look: Look::new(&LIGHT),
        }
    }
}

fn at(when: ScriptWhen) -> usize {
    match when {
        ScriptWhen::PreRequest => 0,
        ScriptWhen::PostResponse => 1,
    }
}

pub fn name_of(when: ScriptWhen) -> &'static str {
    match when {
        ScriptWhen::PreRequest => "Pre-request",
        ScriptWhen::PostResponse => "Post-response",
    }
}

/// True if the document has a script of its own.
pub fn has_any(doc: &Item) -> bool {
    ScriptWhen::ALL.into_iter().any(|when| doc.has_script(when))
}

impl State {
    /// The section comes to the screen. The first time it shows the script that is there.
    pub fn open(&mut self, doc: &Item) {
        if self.editors.iter().all(Option::is_none)
            && !doc.has_script(ScriptWhen::PreRequest)
            && doc.has_script(ScriptWhen::PostResponse)
        {
            self.when = ScriptWhen::PostResponse;
        }
        self.first.get_or_insert_with(|| First {
            texts: ScriptWhen::ALL.map(|when| doc.script(when)),
            events: doc.members().get("event").cloned(),
        });
        self.need(doc);
    }

    /// The editor of the script on the screen exists.
    fn need(&mut self, doc: &Item) {
        let text = || doc.script(self.when);
        self.editors[at(self.when)]
            .get_or_insert_with(|| Editor::new(&text(), Language::JavaScript, &self.look));
    }

    /// The document came from elsewhere: the texts are read again when they are shown.
    pub fn forget(&mut self) {
        self.editors = [None, None];
        self.first = None;
    }

    /// The script on the screen.
    pub fn shown(&self) -> ScriptWhen {
        self.when
    }

    pub fn editor(&self, when: ScriptWhen) -> Option<&Editor> {
        self.editors[at(when)].as_ref()
    }

    pub fn set_dark(&mut self, dark: bool) {
        if dark == self.dark {
            return;
        }
        self.dark = dark;
        self.look = Look::new(if dark { &DARK } else { &LIGHT });
        for editor in self.editors.iter_mut().flatten() {
            editor.set_look(&self.look);
        }
    }

    /// True for a widget of this section that can get the focus back.
    pub fn owns(&self, id: &Id) -> bool {
        let own = [Id::from(EXAMPLES), Id::from(REVIEW)];
        own.contains(id)
            || ScriptWhen::ALL.into_iter().any(|when| kind_id(when) == *id)
            || self.editors.iter().flatten().any(|e| e.id() == *id)
    }

    /// A command of the Edit menu, if one of the editors has the keyboard, and whether the
    /// document is another one now.
    pub fn perform(&mut self, doc: &mut Item, command: EditCommand) -> Option<(Task<Msg>, bool)> {
        let when = ScriptWhen::ALL
            .into_iter()
            .find(|when| self.editor(*when).is_some_and(Editor::is_focused))?;
        let editor = self.editors[at(when)].as_mut()?;
        let (task, changed) = editor.perform(command.into());
        let changed = changed && self.take_text(doc, when);
        Some((task.map(move |msg| Msg::Editor(when, msg)), changed))
    }

    fn take_text(&self, doc: &mut Item, when: ScriptWhen) -> bool {
        let Some(editor) = self.editor(when) else {
            return false;
        };
        doc.set_script(when, &editor.text());
        // A change that was taken back leaves the document as it was, however it was written.
        if let Some(first) = &self.first
            && ScriptWhen::ALL.map(|when| doc.script(when)) == first.texts
        {
            match &first.events {
                Some(events) => doc.members_mut().set("event", events.clone()),
                None => {
                    doc.members_mut().remove("event");
                }
            }
        }
        true
    }

    /// Writes an example below the line of the cursor, or on it if nothing stands there.
    fn insert(&mut self, doc: &mut Item, index: usize) -> (Task<Msg>, bool) {
        let when = self.when;
        let example = examples(when).get(index);
        let (Some(example), Some(editor)) = (example, self.editors[at(when)].as_mut()) else {
            return (Task::none(), false);
        };
        let text = editor.text();
        let (row, _) = editor.cursor();
        let current = text.split('\n').nth(row).unwrap_or_default();
        let end = editor.set_cursor(row, current.chars().count());
        let before = if current.trim().is_empty() { "" } else { "\n" };
        let (insert, changed) = editor.insert(&format!("{before}{}\n", example.text));
        let tasks = Task::batch([end, insert, editor.focus()]);
        let changed = changed && self.take_text(doc, when);
        (tasks.map(move |msg| Msg::Editor(when, msg)), changed)
    }
}

/// Changes the document. The second part of the answer says whether it did. [`Msg::Review`] is
/// for the page: only it knows which item it shows.
pub fn update(state: &mut State, doc: &mut Item, msg: Msg) -> (Task<Msg>, bool) {
    match msg {
        Msg::Pick(when) => {
            // `open` must not choose for the user.
            state.when = when;
            state.need(doc);
            (Task::none(), false)
        }
        Msg::Editor(when, msg) => {
            let Some(editor) = state.editors[at(when)].as_mut() else {
                return (Task::none(), false);
            };
            let (task, changed) = editor.update(msg);
            let changed = changed && state.take_text(doc, when);
            (task.map(move |msg| Msg::Editor(when, msg)), changed)
        }
        Msg::Example(index) => state.insert(doc, index),
        Msg::Review => (Task::none(), false),
    }
}

pub struct Example {
    pub name: &'static str,
    pub text: &'static str,
}

const GET_VARIABLE: Example = Example {
    name: "Read a variable",
    text: "const value = pm.variables.get(\"name\");",
};
const SET_ENVIRONMENT: Example = Example {
    name: "Set an environment variable",
    text: "pm.environment.set(\"name\", \"value\");",
};
const SET_COLLECTION: Example = Example {
    name: "Set a collection variable",
    text: "pm.collectionVariables.set(\"name\", \"value\");",
};
const UNSET_ENVIRONMENT: Example = Example {
    name: "Remove an environment variable",
    text: "pm.environment.unset(\"name\");",
};
const SEND_REQUEST: Example = Example {
    name: "Send another request",
    text: "\
pm.sendRequest(\"https://example.com/token\", (error, response) => {
  if (error) {
    console.error(error);
    return;
  }
  console.log(response.json());
});",
};

const BEFORE: [Example; 7] = [
    GET_VARIABLE,
    SET_ENVIRONMENT,
    SET_COLLECTION,
    UNSET_ENVIRONMENT,
    Example {
        name: "Set a variable for this request only",
        text: "pm.variables.set(\"requestTime\", new Date().toISOString());",
    },
    Example {
        name: "Add a header",
        text: "pm.request.headers.upsert({ key: \"X-Request-Id\", value: pm.variables.replaceIn(\"{{$guid}}\") });",
    },
    SEND_REQUEST,
];

const AFTER: [Example; 11] = [
    Example {
        name: "Test: status code is 200",
        text: "\
pm.test(\"Status is 200\", () => {
  pm.response.to.have.status(200);
});",
    },
    Example {
        name: "Test: status code is one of several",
        text: "\
pm.test(\"Status is 200 or 201\", () => {
  pm.expect(pm.response.code).to.be.oneOf([200, 201]);
});",
    },
    Example {
        name: "Test: response time is below 500 ms",
        text: "\
pm.test(\"Answers within 500 ms\", () => {
  pm.expect(pm.response.responseTime).to.be.below(500);
});",
    },
    Example {
        name: "Test: a value in the JSON body",
        text: "\
pm.test(\"Has the right name\", () => {
  const body = pm.response.json();
  pm.expect(body.name).to.eql(\"value\");
});",
    },
    Example {
        name: "Test: the body contains a text",
        text: "\
pm.test(\"Body has the text\", () => {
  pm.expect(pm.response.text()).to.include(\"text\");
});",
    },
    Example {
        name: "Test: a header is there",
        text: "\
pm.test(\"Has a Content-Type\", () => {
  pm.response.to.have.header(\"Content-Type\");
});",
    },
    Example {
        name: "Test: the JSON body follows a schema",
        text: "\
pm.test(\"Follows the schema\", () => {
  pm.response.to.have.jsonSchema({
    type: \"object\",
    required: [\"id\"],
    properties: { id: { type: \"number\" } },
  });
});",
    },
    Example {
        name: "Save a value for the next request",
        text: "\
const body = pm.response.json();
pm.environment.set(\"token\", body.token);",
    },
    GET_VARIABLE,
    UNSET_ENVIRONMENT,
    SEND_REQUEST,
];

/// What the menu "Script examples" offers for a script of this kind.
pub fn examples(when: ScriptWhen) -> &'static [Example] {
    match when {
        ScriptWhen::PreRequest => &BEFORE,
        ScriptWhen::PostResponse => &AFTER,
    }
}

pub fn view<'a>(state: &'a State, doc: &Item, runs: Runs) -> Element<'a, Msg> {
    let kinds = ScriptWhen::ALL.map(|when| {
        let is_active = when == state.when;
        let name = label(name_of(when));
        let name = if is_active {
            name.font(font::UI_SEMIBOLD)
        } else {
            name.muted()
        };
        let mark = doc.has_script(when).then(|| dot(5.0, |t| t.text));
        pressable(row![name, spring()].push(mark).align_y(Center))
            .id(kind_id(when))
            .width(Fill)
            .height(metric::CONTROL)
            .padding([0, 10])
            .radius(radius::CONTROL)
            .on_press(Msg::Pick(when))
            .look(move |t, s| Paint {
                background: (is_active || s.hovered).then_some(t.selection),
                ..Paint::default()
            })
            .into()
    });
    let kinds = focus::group(Rows::from_iter(kinds).spacing(2)).selected(Some(at(state.when)));

    let items: Vec<MenuItem<Msg>> = examples(state.when)
        .iter()
        .enumerate()
        .map(|(index, example)| action(example.name, "", Msg::Example(index)))
        .collect();
    let button = pressable(
        row![
            label("Script examples").font(font::UI_MEDIUM),
            icon(icons::CHEVRON_DOWN, 11.0)
        ]
        .spacing(4)
        .align_y(Center),
    )
    .id(EXAMPLES)
    .padding([4, 4])
    .radius(radius::CHIP)
    .look(|t, _| Paint {
        text: Some(t.link),
        ..Paint::default()
    });
    let head = row![
        spring(),
        dropdown(button, items)
            .placement(Placement::BelowEnd)
            .menu_width(290.0)
    ]
    .height(30)
    .align_y(Center);

    let when = state.when;
    let editor: Element<'a, Msg> = match state.editor(when) {
        Some(editor) => {
            let text = editor.view().map(move |msg| Msg::Editor(when, msg));
            // Far enough from the border that the round corners stay free.
            outlined(boxed(text).padding(3).clip(true), radius::CONTROL)
                .width(Fill)
                .height(Fill)
                .into()
        }
        None => label("").into(),
    };
    let right = boxed(column![head, editor].spacing(2))
        .padding(Padding::new(16.0).top(0).left(12).right(12))
        .width(Fill)
        .height(Fill);
    let left = boxed(kinds)
        .padding(Padding::new(8.0).top(2).left(8))
        .width(146);
    let mut content = column![].height(Fill);
    let strip = match runs {
        Runs::Yes => None,
        Runs::AfterReview => {
            let review = secondary("Review scripts").id(REVIEW).on_press(Msg::Review);
            Some(banner(BannerKind::Warning, OFF).action(review))
        }
        Runs::AfterSave => Some(
            banner(BannerKind::Warning, OFF_UNTIL_SAVED)
                .detail("Save it to a collection to review them."),
        ),
    };
    if let Some(strip) = strip {
        content = content.push(boxed(strip).padding(Padding::ZERO.left(12).right(12).bottom(8)));
    }
    content
        .push(row![left, line(true), right].height(Fill))
        .into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Item {
        Item::parse(text).unwrap()
    }

    const TESTED: &str =
        r#"{"request":{},"event":[{"listen":"test","script":{"exec":["pm.test();"]}}]}"#;

    #[test]
    fn the_script_that_is_there_is_shown_first() {
        let mut state = State::default();
        let tested = doc(TESTED);
        state.open(&tested);
        assert_eq!(state.shown(), ScriptWhen::PostResponse);
        assert_eq!(
            state.editor(ScriptWhen::PostResponse).unwrap().text(),
            "pm.test();"
        );
        // Afterwards the user chooses, also when the section comes back.
        let mut tested = tested;
        let _ = update(&mut state, &mut tested, Msg::Pick(ScriptWhen::PreRequest));
        state.open(&tested);
        assert_eq!(state.shown(), ScriptWhen::PreRequest);
        let mut empty = State::default();
        empty.open(&doc(r#"{"request":{}}"#));
        assert_eq!(empty.shown(), ScriptWhen::PreRequest);
    }

    #[test]
    fn a_change_that_is_taken_back_leaves_no_trace() {
        for text in [
            r#"{"name":"A","request":{}}"#,
            r#"{"name":"A","event":[],"request":{}}"#,
            r#"{"event":[{"listen":"prerequest","script":{"type":"text/javascript","exec":[""]}}],"name":"A"}"#,
        ] {
            let mut state = State::default();
            let mut item = doc(text);
            state.open(&item);
            let (_, changed) = update(&mut state, &mut item, Msg::Example(0));
            assert!(changed);
            assert_ne!(item.to_json(), text);
            let editor = state.editors[0].as_mut().unwrap();
            while editor.can_undo() {
                let _ = editor.perform(api_editor::code::Command::Undo);
            }
            assert!(state.take_text(&mut item, ScriptWhen::PreRequest));
            assert_eq!(item.to_json(), text);
        }
    }

    #[test]
    fn an_example_goes_below_the_line_of_the_cursor() {
        let mut state = State::default();
        let mut item = doc(TESTED);
        state.open(&item);
        let (_, changed) = update(&mut state, &mut item, Msg::Example(0));
        assert!(changed);
        let text = item.script(ScriptWhen::PostResponse);
        assert_eq!(text, format!("pm.test();\n{}\n", AFTER[0].text));

        let _ = update(&mut state, &mut item, Msg::Pick(ScriptWhen::PreRequest));
        let (_, changed) = update(&mut state, &mut item, Msg::Example(1));
        assert!(changed);
        assert_eq!(
            item.script(ScriptWhen::PreRequest),
            "pm.environment.set(\"name\", \"value\");\n"
        );
        let (_, changed) = update(&mut state, &mut item, Msg::Example(99));
        assert!(!changed);
    }
}
