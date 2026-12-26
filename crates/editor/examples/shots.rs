//! Pictures of the viewer and the editor in both themes, to check them by
//! eye: `shots [folder] [wgpu|tiny-skia]`. Nothing is shown on screen.

#[path = "../tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};

use api_editor::code::{Editor, Language, Look, Message};
use api_editor::find::FindMessage;
use api_editor::text::{Body, BodyFormat, Query, Source, ViewOptions};
use api_editor::viewer::{Viewer, ViewerMessage};
use api_ui_kit::model::text::Action;
use api_ui_kit::{theme, tokens};
use iced::{Element, Size, Task, Theme};
use support::fixtures as fx;
use support::headless::{App, Headless, load_font};

type Any = Box<dyn std::error::Error>;

struct ViewerPage {
    viewer: Viewer,
    theme: Theme,
}

impl App for ViewerPage {
    type Message = ViewerMessage;

    fn update(&mut self, message: ViewerMessage) -> Task<ViewerMessage> {
        self.viewer.update(message).0
    }

    fn view(&self) -> Element<'_, ViewerMessage> {
        self.viewer.view(&self.theme)
    }
}

struct EditorPage(Editor);

impl App for EditorPage {
    type Message = Message;

    fn update(&mut self, message: Message) -> Task<Message> {
        self.0.update(message).0
    }

    fn view(&self) -> Element<'_, Message> {
        self.0.view()
    }
}

const JSON: &str = r#"{
  "url": "{{baseUrl}}/users/{{missing}}?from={{loop}}",
  "note": "东京 🙂 café {{baseUrl}}",
  "count": 12.5,
  "active": true, "none": null
}"#;

const SCRIPT: &str = r#"// Runs after the response
const data = pm.response.json();
pm.test("has a name", function () {
  if (data.count > 10 && !data.done) {
    pm.environment.set("token", `Bearer ${data.token}`);
  }
});"#;

fn viewer_shots(ui: &mut Headless, shots: &Path, name: &str, theme: &Theme) -> Result<(), Any> {
    let options = ViewOptions {
        indent: 2,
        ..ViewOptions::new(fx::temp_dir())
    };
    let source = Source::from_bytes(fx::minified(40_000).as_bytes());
    let body = Body::new(source, Some("application/json"));
    let (viewer, task) = Viewer::new(body, options);
    let mut page = ViewerPage {
        viewer,
        theme: theme.clone(),
    };
    ui.resize(Size::new(900.0, 460.0));
    ui.wait(&mut page, task);
    ui.drive(&mut page, &[]);
    let find = |ui: &mut Headless, page: &mut ViewerPage, message: FindMessage| {
        let task = page.update(ViewerMessage::Find(message));
        ui.wait(page, task);
    };
    let task = page.viewer.open_find();
    ui.wait(&mut page, task);
    find(
        ui,
        &mut page,
        FindMessage::Edit(Action::Insert("harbor".into())),
    );
    find(ui, &mut page, FindMessage::ToggleCase);
    find(ui, &mut page, FindMessage::Next);
    page.viewer.text_mut().toggle_fold(3);
    ui.drive(&mut page, &[]);
    ui.save(&shots.join(format!("viewer-pretty-{name}.png")))?;
    for (format, file) in [
        (BodyFormat::Raw, "raw"),
        (BodyFormat::Hex, "hex"),
        (BodyFormat::Base64, "base64"),
    ] {
        let task = page.viewer.set_format(format);
        ui.wait(&mut page, task);
        page.viewer.set_wrap(format == BodyFormat::Raw);
        ui.drive(&mut page, &[]);
        ui.save(&shots.join(format!("viewer-{file}-{name}.png")))?;
    }
    // A regular expression that is not valid, and a note above the text.
    let task = page.viewer.set_format(BodyFormat::Xml);
    ui.wait(&mut page, task);
    find(ui, &mut page, FindMessage::ToggleRegex);
    find(ui, &mut page, FindMessage::Edit(Action::Insert("(".into())));
    ui.drive(&mut page, &[]);
    ui.save(&shots.join(format!("viewer-note-{name}.png")))?;
    Ok(())
}

fn editor_shots(ui: &mut Headless, shots: &Path, name: &str, look: &Look) -> Result<(), Any> {
    ui.resize(Size::new(620.0, 170.0));
    for (kind, text, language) in [
        ("json", JSON, Language::Json),
        ("script", SCRIPT, Language::JavaScript),
    ] {
        let mut editor = Editor::new(text, language, look);
        let _ = editor.find(&Query {
            text: "data".into(),
            ..Query::default()
        });
        let mut page = EditorPage(editor);
        ui.drive(&mut page, &[]);
        ui.drive(&mut page, &[]);
        ui.save(&shots.join(format!("editor-{kind}-{name}.png")))?;
    }
    Ok(())
}

fn main() -> Result<(), Any> {
    let shots = match std::env::args().nth(1) {
        Some(folder) => PathBuf::from(folder),
        None => fx::dir().join("shots"),
    };
    std::fs::create_dir_all(&shots)?;
    let font = load_font();
    // `wgpu` is what a window uses; `tiny-skia` is the renderer without a GPU.
    let backend = std::env::args().nth(2).unwrap_or_else(|| "wgpu".to_owned());
    let mut ui =
        Headless::new(Size::new(900.0, 460.0), 2.0, &backend, font).ok_or("no renderer")?;
    for (name, theme, tokens) in [
        ("light", theme::light(), &tokens::LIGHT),
        ("dark", theme::dark(), &tokens::DARK),
    ] {
        ui.theme = theme.clone();
        ui.background = tokens.panel;
        viewer_shots(&mut ui, &shots, name, &theme)?;
        editor_shots(&mut ui, &shots, name, &Look::new(tokens))?;
    }
    let _ = std::fs::remove_dir_all(fx::temp_dir());
    println!("{}", shots.display());
    Ok(())
}
