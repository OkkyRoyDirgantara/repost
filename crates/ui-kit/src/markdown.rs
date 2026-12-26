//! Descriptions in Markdown, as blocks that [`crate::widget::markdown`] draws.
//!
//! The text comes from imported files, so nothing in it can do anything: HTML is shown as text,
//! a picture is a link to its address and is not loaded, and what lies inside each other very
//! deeply or goes on for very long is cut.

use std::sync::Arc;

use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd, TextMergeStream,
};

/// Longer texts are cut here, in bytes.
pub const MAX_TEXT: usize = 200_000;
/// So many paragraphs, items and rows are kept.
const MAX_BLOCKS: usize = 2_000;
/// Quotes and lists inside each other. What is deeper goes to the last level.
const MAX_DEPTH: usize = 12;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Markdown {
    pub blocks: Vec<Block>,
    /// The end of the text is missing.
    pub is_cut: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// From 1, the largest, to 6.
    Heading(u8, Line),
    Text(Line),
    Code(String),
    Quote(Vec<Block>),
    /// The number of the first item, if they have numbers.
    List(Option<u64>, Vec<Item>),
    Rule,
    Table(Table),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    /// The box of a task.
    pub done: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<Side>,
    /// The first one is the head.
    pub rows: Vec<Vec<Line>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Left,
    Center,
    Right,
}

/// Text that goes on in the next line where the place is narrow.
pub type Line = Vec<Piece>;

/// A part of a text that looks the same everywhere.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piece {
    pub text: String,
    pub look: Look,
    pub link: Option<Arc<str>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub strong: bool,
    pub emphasis: bool,
    pub struck: bool,
    pub code: bool,
}

/// What is being read, from the outside to the inside.
enum Open {
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Item(Item),
    /// Too deep: its content goes to the one around it.
    Flat,
}

#[derive(Default)]
struct Reader {
    root: Vec<Block>,
    open: Vec<Open>,
    line: Line,
    table: Option<Table>,
    code: Option<String>,
    html: Option<String>,
    strong: usize,
    emphasis: usize,
    struck: usize,
    links: Vec<Option<Arc<str>>>,
    blocks: usize,
}

impl Markdown {
    pub fn parse(text: &str) -> Self {
        let end = text.floor_char_boundary(MAX_TEXT);
        let options =
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        let mut reader = Reader::default();
        let mut is_cut = end < text.len();
        // The parser cuts a text at every sign that could mean something, also in an address.
        for event in TextMergeStream::new(Parser::new_ext(&text[..end], options)) {
            if reader.blocks > MAX_BLOCKS {
                is_cut = true;
                break;
            }
            reader.event(event);
        }
        Self {
            blocks: reader.finish(),
            is_cut,
        }
    }
}

impl Reader {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some(code) = &mut self.code {
                    code.push_str(&text);
                } else {
                    self.text(&text);
                }
            }
            Event::Code(text) => self.push(&text, true),
            Event::Html(text) => {
                if let Some(html) = &mut self.html {
                    html.push_str(&text);
                }
            }
            Event::InlineHtml(tag) => {
                if is_line_break(&tag) {
                    self.push("\n", false);
                } else if !is_comment(&tag) {
                    self.push(&tag, true);
                }
            }
            Event::SoftBreak => self.push(" ", false),
            Event::HardBreak => self.push("\n", false),
            Event::Rule => self.block(Block::Rule),
            Event::TaskListMarker(done) => {
                let item = self.open.iter_mut().rev().find_map(|open| match open {
                    Open::Item(item) => Some(item),
                    _ => None,
                });
                if let Some(item) = item {
                    item.done = Some(done);
                }
            }
            // These are switched off.
            Event::InlineMath(text) | Event::DisplayMath(text) => self.push(&text, true),
            Event::FootnoteReference(_) => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::BlockQuote(_) => self.enter(Open::Quote(Vec::new())),
            Tag::List(first) => self.enter(Open::List(first, Vec::new())),
            Tag::Item => {
                // An item always lies in its list, so both are there or both are not.
                let is_flat = matches!(self.open.last(), Some(Open::Flat));
                self.open.push(if is_flat {
                    Open::Flat
                } else {
                    Open::Item(Item::default())
                });
            }
            Tag::CodeBlock(CodeBlockKind::Fenced(_) | CodeBlockKind::Indented) => {
                self.end_line();
                self.code = Some(String::new());
            }
            Tag::HtmlBlock => {
                self.end_line();
                self.html = Some(String::new());
            }
            Tag::Table(columns) => {
                self.end_line();
                let columns = columns.into_iter().map(|side| match side {
                    Alignment::Center => Side::Center,
                    Alignment::Right => Side::Right,
                    Alignment::None | Alignment::Left => Side::Left,
                });
                self.table = Some(Table {
                    columns: columns.collect(),
                    rows: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                self.blocks += 1;
                if let Some(table) = &mut self.table {
                    table.rows.push(Vec::new());
                }
            }
            Tag::Strong => self.strong += 1,
            Tag::Emphasis => self.emphasis += 1,
            Tag::Strikethrough => self.struck += 1,
            Tag::Link { dest_url, .. } => self.links.push(Some(dest_url.as_ref().into())),
            Tag::Image { dest_url, .. } => {
                // A picture that is a link leads where the link leads.
                let around = self.links.last().cloned().flatten();
                self.links
                    .push(around.or_else(|| Some(dest_url.as_ref().into())));
                self.push("Image: ", false);
            }
            Tag::Paragraph | Tag::Heading { .. } => self.end_line(),
            // The last ones are switched off.
            Tag::TableCell
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item => {
                self.end_line();
                self.leave();
            }
            TagEnd::Heading(level) => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                let line = std::mem::take(&mut self.line);
                self.block(Block::Heading(level, line));
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    self.block(Block::Code(code.trim_end_matches('\n').to_owned()));
                }
            }
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html.take()
                    && !is_comment(&html)
                {
                    self.block(Block::Code(html.trim_end_matches('\n').to_owned()));
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.block(Block::Table(table));
                }
            }
            TagEnd::TableCell => {
                let line = std::mem::take(&mut self.line);
                if let Some(row) = self.table.as_mut().and_then(|table| table.rows.last_mut()) {
                    row.push(line);
                }
            }
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
            TagEnd::Strikethrough => self.struck = self.struck.saturating_sub(1),
            TagEnd::Link | TagEnd::Image => {
                self.links.pop();
            }
            TagEnd::Paragraph => self.end_line(),
            TagEnd::TableHead
            | TagEnd::TableRow
            | TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => {}
        }
    }

    fn enter(&mut self, open: Open) {
        self.end_line();
        let depth = self
            .open
            .iter()
            .filter(|open| matches!(open, Open::Quote(_) | Open::List(..)))
            .count();
        self.open
            .push(if depth < MAX_DEPTH { open } else { Open::Flat });
    }

    fn leave(&mut self) {
        match self.open.pop() {
            Some(Open::Quote(blocks)) => self.block(Block::Quote(blocks)),
            Some(Open::List(first, items)) => self.block(Block::List(first, items)),
            Some(Open::Item(item)) => {
                self.blocks += 1;
                if let Some(Open::List(_, items)) = self.open.last_mut() {
                    items.push(item);
                }
            }
            Some(Open::Flat) | None => {}
        }
    }

    /// Puts a block into the innermost one that can hold it.
    fn block(&mut self, block: Block) {
        self.blocks += 1;
        let place = self.open.iter_mut().rev().find_map(|open| match open {
            Open::Quote(blocks) | Open::Item(Item { blocks, .. }) => Some(blocks),
            Open::List(..) | Open::Flat => None,
        });
        place.unwrap_or(&mut self.root).push(block);
    }

    /// Text of an item without a paragraph around it ends where the next block begins.
    fn end_line(&mut self) {
        if self.table.is_none() && !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.block(Block::Text(line));
        }
    }

    /// Addresses in the text are links too.
    fn text(&mut self, text: &str) {
        if self.links.last().is_some_and(Option::is_some) {
            return self.push(text, false);
        }
        let mut rest = text;
        while let Some(range) = address(rest) {
            self.push(&rest[..range.start], false);
            let found = &rest[range.clone()];
            self.links.push(Some(found.into()));
            self.push(found, false);
            self.links.pop();
            rest = &rest[range.end..];
        }
        self.push(rest, false);
    }

    fn push(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let look = Look {
            strong: self.strong > 0,
            emphasis: self.emphasis > 0,
            struck: self.struck > 0,
            code,
        };
        let link = self.links.last().cloned().flatten();
        match self.line.last_mut() {
            Some(last) if last.look == look && last.link == link => last.text.push_str(text),
            _ => self.line.push(Piece {
                text: text.to_owned(),
                look,
                link,
            }),
        }
    }

    /// All that was read, also when the text was cut in the middle.
    fn finish(mut self) -> Vec<Block> {
        if let Some(code) = self.code.take() {
            self.block(Block::Code(code));
        }
        if let Some(table) = self.table.take() {
            self.block(Block::Table(table));
        }
        self.end_line();
        while !self.open.is_empty() {
            self.leave();
        }
        self.root
    }
}

fn is_line_break(tag: &str) -> bool {
    let name = tag.trim_start_matches('<').trim_end_matches('>');
    name.trim_end_matches('/').trim().eq_ignore_ascii_case("br")
}

fn is_comment(html: &str) -> bool {
    let html = html.trim();
    html.starts_with("<!--") && html.find("-->").is_some_and(|end| end + 3 == html.len())
}

/// The first web address in a text, without what ends the sentence.
fn address(text: &str) -> Option<std::ops::Range<usize>> {
    let mut from = 0;
    loop {
        let start = from + text[from..].find("http")?;
        let rest = &text[start..];
        let scheme = ["https://", "http://"]
            .into_iter()
            .find(|scheme| rest.starts_with(scheme));
        let before = text[..start].chars().next_back();
        let (Some(scheme), false) = (scheme, before.is_some_and(char::is_alphanumeric)) else {
            from = start + 4;
            continue;
        };
        let ends = |c: char| c.is_whitespace() || c.is_control() || "<>\"'`".contains(c);
        let mut found = &rest[..rest.find(ends).unwrap_or(rest.len())];
        found = found.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
        if found.ends_with(')') && !found.contains('(') {
            found = found.trim_end_matches([')', '.', ',']);
        }
        if found.len() > scheme.len() {
            return Some(start..start + found.len());
        }
        from = start + scheme.len();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn blocks(text: &str) -> Vec<Block> {
        Markdown::parse(text).blocks
    }

    /// The words of a line, with what is special about them.
    fn line(line: &Line) -> String {
        line.iter()
            .map(|piece| {
                let mut text = piece.text.clone();
                for (on, mark) in [
                    (piece.look.code, "`"),
                    (piece.look.emphasis, "_"),
                    (piece.look.strong, "*"),
                    (piece.look.struck, "~"),
                ] {
                    if on {
                        text = format!("{mark}{text}{mark}");
                    }
                }
                match &piece.link {
                    Some(link) => format!("[{text}]({link})"),
                    None => text,
                }
            })
            .collect()
    }

    fn only(text: &str) -> String {
        match &blocks(text)[..] {
            [Block::Text(found)] => line(found),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn words_keep_their_looks() {
        assert_eq!(
            only("a **b _c_** `d*` ~~e~~\nf  \ng"),
            "a *b **_c_* `d*` ~e~ f\ng"
        );
        assert_eq!(only("one<br>two<br/>three"), "one\ntwo\nthree");
        assert_eq!(only("a {{base}}/x"), "a {{base}}/x");
    }

    #[test]
    fn html_is_only_text() {
        assert_eq!(
            only("see <img src=x onerror=alert(1)> now"),
            "see `<img src=x onerror=alert(1)>` now"
        );
        assert_eq!(
            blocks("<script>\nalert(1)\n</script>\n\nafter"),
            [
                Block::Code("<script>\nalert(1)\n</script>".into()),
                Block::Text(vec![Piece {
                    text: "after".into(),
                    ..Piece::default()
                }])
            ]
        );
        assert_eq!(only("a<!-- hidden -->b"), "ab");
        assert!(blocks("<!-- hidden -->").is_empty());
        // Something behind the comment is not hidden with it.
        assert_eq!(blocks("<!-- a --><b>c</b>").len(), 1);
    }

    #[test]
    fn links_and_pictures_show_where_they_lead() {
        assert_eq!(only("[docs](https://a.b/c)"), "[docs](https://a.b/c)");
        assert_eq!(
            only("![Logo](https://a.b/l.png)"),
            "[Image: Logo](https://a.b/l.png)"
        );
        assert_eq!(
            only("[![Build](https://a.b/i.svg)](https://ci.b)"),
            "[Image: Build](https://ci.b)"
        );
        assert_eq!(
            only("Go to https://a.b/c?d=e. Or (http://f.g/h), xhttp://no http://"),
            "Go to [https://a.b/c?d=e](https://a.b/c?d=e). Or ([http://f.g/h](http://f.g/h)), \
             xhttp://no http://"
        );
        assert_eq!(
            only("https://a.b/wiki/X_(y)"),
            "[https://a.b/wiki/X_(y)](https://a.b/wiki/X_(y))"
        );
        assert_eq!(only("`https://a.b`"), "`https://a.b`");
    }

    #[test]
    fn lists_tables_and_quotes_have_their_parts() {
        let text = "3. a\n4. b\n   - [x] c\n   - [ ] d\n\n> q\n\n| A | B |\n|---|--:|\n| 1 | 2 |\n\n---\n```js\nx\n```";
        let all = blocks(text);
        let [
            Block::List(Some(3), items),
            Block::Quote(quote),
            Block::Table(table),
            Block::Rule,
            Block::Code(code),
        ] = &all[..]
        else {
            panic!("{all:?}");
        };
        let Block::List(None, tasks) = &items[1].blocks[1] else {
            panic!("{items:?}");
        };
        let done: Vec<_> = tasks.iter().map(|task| task.done).collect();
        assert_eq!(done, [Some(true), Some(false)]);
        assert_eq!(quote.len(), 1);
        assert_eq!(table.columns, [Side::Left, Side::Right]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(line(&table.rows[1][1]), "2");
        assert_eq!(code, "x");
    }

    fn depth(blocks: &[Block]) -> usize {
        let deeper = |block: &Block| match block {
            Block::Quote(blocks) => 1 + depth(blocks),
            Block::List(_, items) => {
                1 + items
                    .iter()
                    .map(|item| depth(&item.blocks))
                    .max()
                    .unwrap_or(0)
            }
            _ => 0,
        };
        blocks.iter().map(deeper).max().unwrap_or(0)
    }

    #[test]
    fn what_is_too_deep_or_too_long_is_cut() {
        let deep = format!("{}end", "> ".repeat(5_000));
        let read = blocks(&deep);
        assert_eq!(depth(&read), MAX_DEPTH);
        let shown = format!("{read:?}");
        assert!(shown.contains("end"), "nothing is lost");
        let mut lists = String::new();
        for level in 0..60 {
            lists.push_str(&format!("{}- item {level}\n", "  ".repeat(level)));
        }
        let read = blocks(&lists);
        assert!(depth(&read) <= MAX_DEPTH);
        assert!(format!("{read:?}").contains("item 59"));

        let long = Markdown::parse(&"a\n\n".repeat(5_000));
        assert!(long.is_cut && long.blocks.len() <= MAX_BLOCKS + 1);
        let long = Markdown::parse(&"é".repeat(MAX_TEXT));
        assert!(long.is_cut);
        assert!(!Markdown::parse("short").is_cut);
        // A cut in the middle of a list keeps what was read.
        let long = Markdown::parse(&format!("- a\n  > {}", "b\n\n".repeat(5_000)));
        assert!(format!("{long:?}").contains('b'));
    }
}
