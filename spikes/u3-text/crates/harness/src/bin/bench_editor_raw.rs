//! Typing cost of iced-code-editor 0.8.0 exactly as published, before any
//! patch, with its default options and with everything optional turned off.

use std::time::Instant;

use harness::fixtures as fx;
use harness::headless::{App, Driven, Headless, load_font};
use harness::{input, stats::Stats};
use iced::keyboard::key::Named;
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

fn plain(editor: &mut CodeEditor) {
    editor.set_lsp_enabled(false);
    editor.set_show_whitespace(false);
    editor.set_show_indent_guides(false);
    editor.set_show_color_previews(false);
    editor.set_diagnostics_enabled(false);
    editor.set_virtual_text_enabled(false);
    editor.set_sticky_scroll_enabled(false);
    editor.set_minimap_enabled(false);
    editor.set_bracket_pair_colorization_enabled(false);
    editor.set_folding_enabled(false);
    editor.set_auto_close_brackets(false);
    editor.set_search_replace_enabled(false);
    editor.set_command_palette_enabled(false);
    editor.set_default_context_menu_enabled(false);
}

fn report(label: &str, runs: &[Driven]) {
    let mut total = Stats::default();
    let (mut update, mut draw, mut layout) = (0.0, 0.0, 0.0);
    for run in runs {
        total.push(run.total());
        update += run.update.as_secs_f64() * 1e3;
        layout += run.layout.as_secs_f64() * 1e3;
        draw += run.draw.as_secs_f64() * 1e3;
    }
    let n = runs.len() as f64;
    println!(
        "  {label:<26} {total}   mean update {:.2} layout {:.2} draw {:.2}",
        update / n,
        layout / n,
        draw / n
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let font = load_font();
    let mut ui = Headless::new(Size::new(900.0, 600.0), 2.0, "wgpu", font).ok_or("no renderer")?;
    let sizes = [500_000, 2_000_000, 5_000_000];
    for (options, simple) in [("defaults", false), ("options off", true)] {
        for size in sizes {
            for wrap in [true, false] {
                let text = fx::formatted(size);
                let lines = text.lines().count();
                let start = Instant::now();
                let mut editor = CodeEditor::new(&text, "json");
                let new = start.elapsed();
                if simple {
                    plain(&mut editor);
                }
                editor.set_font(font);
                editor.set_wrap_enabled(wrap);
                // Both are needed. The first alone leaves the keyboard dead.
                editor.request_focus();
                let _ = editor.update(&Message::CanvasFocusGained);
                let mut app = Editor(editor);
                let first = ui.drive(&mut app, &[]);
                println!(
                    "\n{:.1} MB, {lines} lines, {options}, wrap {wrap}: new {:.0} ms, first frame {:.0} ms",
                    text.len() as f64 / 1e6,
                    new.as_secs_f64() * 1e3,
                    first.total().as_secs_f64() * 1e3
                );
                for (place, line) in [("top", 5), ("middle", lines / 2), ("end", lines - 5)] {
                    let _ = app.0.set_cursor(line, 3);
                    for _ in 0..5 {
                        ui.drive(&mut app, &[]);
                    }
                    let before = app.0.content();
                    let runs: Vec<Driven> = (0..60)
                        .map(|i| {
                            let c = ['a', 'b', '"', ' ', '1'][i % 5];
                            ui.drive(&mut app, &[input::character(c)])
                        })
                        .collect();
                    // Without this, a deaf editor looks infinitely fast.
                    let typed = app.0.content();
                    if typed.len() < before.len() + 60 {
                        return Err("typing did not reach the editor".into());
                    }
                    report(&format!("{place}: letters"), &runs);
                    let runs: Vec<Driven> = (0..20)
                        .map(|_| ui.drive(&mut app, &[input::named(Named::Enter)]))
                        .collect();
                    if app.0.content().lines().count() < typed.lines().count() + 20 {
                        return Err("Enter did not reach the editor".into());
                    }
                    report(&format!("{place}: Enter"), &runs);
                    let after = app.0.content();
                    let runs: Vec<Driven> = (0..10)
                        .map(|_| ui.drive(&mut app, &[input::command('z')]))
                        .collect();
                    if app.0.content() == after {
                        return Err("undo did nothing".into());
                    }
                    report(&format!("{place}: undo"), &runs);
                }
            }
        }
    }
    Ok(())
}
