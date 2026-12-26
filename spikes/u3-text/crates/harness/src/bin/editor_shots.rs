//! Pictures of the editor in both themes, to check it by eye.

use std::path::Path;

use code_editor::{Editor, Language, Look, Message, PlaceholderStyle};
use harness::headless::{App, Headless, load_font};
use iced::{Element, Event, Size, Task, color, mouse};

struct Page(Editor);

impl App for Page {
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
  "raw": {{baseUrl}},
  "active": true, "none": null
}"#;

const SCRIPT: &str = r#"// Runs after the response
const data = pm.response.json();
pm.test("has a name", function () {
  if (data.count > 10 && !data.done) {
    pm.environment.set("token", `Bearer ${data.token}`);
  }
  return new Date(2025, 1, 2);
});"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shots = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shots");
    let font = load_font();
    let mut ui = Headless::new(Size::new(620.0, 190.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    for (name, look, danger, warning) in [
        (
            "light",
            Look::light(font),
            (0xb3261e, 0xfbe9e7),
            (0x855000, 0xfaefd9),
        ),
        (
            "dark",
            Look::dark(font),
            (0xf39189, 0x3d2422),
            (0xe3b261, 0x3a3221),
        ),
    ] {
        let hex = |v: u32| iced::Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let soft = if name == "light" {
            color!(0xe3ecfa)
        } else {
            color!(0x26354c)
        };
        for (kind, text, language) in [
            ("json", JSON, Language::Json),
            ("script", SCRIPT, Language::JavaScript),
        ] {
            let mut editor = Editor::new(text, language, &look);
            editor.set_variables(move |name| {
                let (color, background) = match name {
                    "baseUrl" => (look.key, soft),
                    "loop" => (hex(warning.0), hex(warning.1)),
                    _ => (hex(danger.0), hex(danger.1)),
                };
                Some(PlaceholderStyle { color, background })
            });
            let mut page = Page(editor);
            ui.background = look.background;
            ui.drive(&mut page, &[]);
            if kind == "json" {
                // Select from inside one variable to inside the next.
                ui.point(150.0, 32.0);
                ui.drive(
                    &mut page,
                    &[Event::Mouse(mouse::Event::ButtonPressed(
                        mouse::Button::Left,
                    ))],
                );
                ui.point(290.0, 32.0);
                let position = iced::Point::new(290.0, 32.0);
                ui.drive(
                    &mut page,
                    &[Event::Mouse(mouse::Event::CursorMoved { position })],
                );
                ui.drive(
                    &mut page,
                    &[Event::Mouse(mouse::Event::ButtonReleased(
                        mouse::Button::Left,
                    ))],
                );
            }
            ui.drive(&mut page, &[]);
            ui.save(&shots.join(format!("editor-{kind}-{name}.png")))?;
        }
    }
    Ok(())
}
