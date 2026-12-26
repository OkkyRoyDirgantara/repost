//! The unpatched editor on JSON in one long line, at growing sizes.

use std::time::Instant;

use harness::fixtures as fx;
use harness::headless::{App, Headless, load_font};
use harness::{input, stats::Stats};
use iced::{Element, Size, Task};
use iced_code_editor::{CodeEditor, Message};

struct Editor(CodeEditor);

impl App for Editor {
    type Message = Message;
    fn update(&mut self, message: Message) -> Task<Message> {
        self.0.update(&message)
    }
    fn view(&self) -> Element<'_, Message> {
        self.0.view()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let font = load_font();
    let mut ui = Headless::new(Size::new(900.0, 600.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    for syntax in ["json", "txt"] {
        for size in [10_000, 50_000, 100_000, 500_000, 2_000_000] {
            for wrap in [true, false] {
                let text = fx::minified(size);
                let mut editor = CodeEditor::new(&text, syntax);
                editor.set_lsp_enabled(false);
                editor.set_folding_enabled(false);
                editor.set_font(font);
                editor.set_wrap_enabled(wrap);
                editor.request_focus();
                let _ = editor.update(&Message::CanvasFocusGained);
                let mut app = Editor(editor);
                let start = Instant::now();
                ui.drive(&mut app, &[]);
                let first = start.elapsed();
                let mut stats = Stats::default();
                let _ = app.0.set_cursor(0, 100);
                let started = Instant::now();
                for _ in 0..12 {
                    stats.push(ui.drive(&mut app, &[input::character('a')]).total());
                    if started.elapsed().as_secs() > 15 {
                        break;
                    }
                }
                if app.0.content().len() < text.len() + stats.len() {
                    return Err("typing did not reach the editor".into());
                }
                println!(
                    "{syntax:4} {:5.2} MB wrap {wrap:5}: first {:8.1} ms, letters {stats}",
                    text.len() as f64 / 1e6,
                    first.as_secs_f64() * 1e3
                );
            }
        }
    }
    Ok(())
}
