//! The description of a request (FR-REQ-07): how it reads, and how it is edited.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Mutex, MutexGuard};

use api_app::commands::CommandId;
use api_app::testkit::TestApp;
use api_app::{Message, import, links, page_collection, request_parts};
use common::*;
use iced::advanced::widget::Id;

const TEXT: &str = r#"# Create an order

Sends the **cart** of the customer. See the [guide](https://example.com/guide) or
https://example.com/faq, and use `{{base}}` for the host. ~~Old text~~ and *new* text.

![Diagram](https://example.com/flow.png)

## Fields

| Name | Type | Notes |
|------|:----:|------:|
| `sku` | text | Required |
| `count` | number | From 1 to 99 |

1. Log in
2. Send the order
   - [x] with a token
   - [ ] with a coupon

> Orders above 100 items are refused.

```json
{ "sku": "A-1", "count": 2 }
```

<script>alert(1)</script>

[Not a page](file:///etc/passwd)
"#;

/// The editor and the opened pages belong to the whole process.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|error| error.into_inner())
}

fn imported(description: &str) -> TestApp {
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": [{"name": "Order", "request": {
            "method": "POST", "url": "http://127.0.0.1:1/", "description": description
        }}]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::with_size((1200.0, 1100.0));
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    open_row(&mut app, "Shop API");
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Order");
    app.click_text("Docs");
    app
}

#[test]
fn a_description_is_read_and_then_edited() {
    let _alone = alone();
    let mut app = imported("# Title\n\nSome **bold** words.");
    assert!(app.shows("Edit") && !app.shows("Describe this request. The text is Markdown."));
    app.click(request_parts::EDIT_DOCS);
    assert!(app.shows("Preview"));
    // The editor has the keyboard focus, at the start of the text.
    app.type_text("New ");
    assert_eq!(dirty(&app), ["Order"]);
    app.click(request_parts::EDIT_DOCS);
    assert!(app.shows("Edit"));
    app.send(Message::Command(CommandId::Save));
    assert!(dirty(&app).is_empty());
}

#[test]
fn a_collection_shows_how_its_description_reads() {
    let _alone = alone();
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "description": "## Orders\n\nAll about **orders**, see https://example.com/faq.\n\n- Create\n- Cancel",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": []
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::new();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    open_row(&mut app, "Shop API");
    assert!(app.shows("Edit"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "docs-collection");
    }
    app.click(page_collection::EDIT_LINES);
    app.type_text("New ");
    assert_eq!(dirty(&app), ["Shop API"]);
    app.click(page_collection::EDIT_LINES);
    assert!(app.shows("Edit"));
    app.send(Message::Command(CommandId::Save));
    assert!(dirty(&app).is_empty());
}

#[test]
fn an_empty_description_begins_in_the_editor() {
    let _alone = alone();
    let mut app = imported("");
    assert!(app.shows("Describe this request. The text is Markdown."));
    assert!(app.h.bounds(Id::from(request_parts::EDIT_DOCS)).is_none());
}

#[test]
fn nothing_in_a_description_acts_by_itself() {
    let _alone = alone();
    links::opened().clear();
    let mut app = imported(TEXT);
    if let Some(dir) = shots() {
        app.render_all(&dir, "docs");
        let rest = &TEXT[TEXT.find("1. Log").unwrap()..];
        imported(rest).render_all(&dir, "docs-rest");
    }
    app.click(request_parts::EDIT_DOCS);
    if let Some(dir) = shots() {
        app.render_all(&dir, "docs-edit");
    }
    assert!(links::opened().is_empty());
}

#[test]
fn a_click_on_a_link_opens_the_browser() {
    let _alone = alone();
    links::opened().clear();
    let mut app = imported("[A long name for the guide](https://example.com/guide)");
    let edit = app.h.bounds(Id::from(request_parts::EDIT_DOCS)).unwrap();
    let texts = app.h.texts();
    let left = texts.iter().find(|(text, _)| text == "Docs").unwrap().1.x;
    let link = iced::Point::new(left + 30.0, edit.center_y() + 28.0);
    app.h.click(link);
    app.settle();
    assert_eq!(*links::opened(), ["https://example.com/guide"]);

    // An address that is not a web page is only text.
    links::opened().clear();
    let mut app = imported("[A long name for the guide](file:///etc/passwd)");
    app.h.click(link);
    app.settle();
    assert!(links::opened().is_empty());
}

#[test]
fn a_hostile_description_does_not_stop_the_app() {
    let _alone = alone();
    for text in [
        "> ".repeat(20_000) + "end",
        "- ".repeat(20_000) + "end",
        "[".repeat(50_000),
        "*a **b ".repeat(10_000),
        "a\n\n".repeat(20_000),
        "|a".repeat(5_000) + "\n" + &"|-".repeat(5_000) + "\n" + &"|b".repeat(5_000),
        "word ".repeat(100_000),
    ] {
        let mut app = imported(&text);
        assert!(app.shows("Edit"));
        app.send(Message::Command(CommandId::Save));
    }
}
