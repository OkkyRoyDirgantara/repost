//! Sample data.

use api_ui_kit::model::kv::KvTable;
use api_ui_kit::model::text::Field;
use api_ui_kit::model::tree::{Node, NodeId, NodeKind};

use crate::Page;

pub const GET_PRODUCT: NodeId = 32;

fn request(id: NodeId, method: &str, name: &str) -> Node {
    Node {
        id,
        name: name.into(),
        kind: NodeKind::Request {
            method: method.into(),
        },
        scripts_off: false,
        children: vec![],
    }
}

fn folder(id: NodeId, name: &str, children: Vec<Node>) -> Node {
    Node {
        id,
        name: name.into(),
        kind: NodeKind::Folder,
        scripts_off: false,
        children,
    }
}

pub fn mockup_tree() -> Vec<Node> {
    let collection = |id, name: &str, scripts_off, children| Node {
        id,
        name: name.into(),
        kind: NodeKind::Collection,
        scripts_off,
        children,
    };
    vec![
        collection(
            1,
            "Toko API",
            false,
            vec![
                folder(
                    2,
                    "Auth",
                    vec![
                        request(11, "POST", "Login"),
                        request(12, "POST", "Refresh token"),
                    ],
                ),
                folder(
                    3,
                    "Products",
                    vec![
                        request(31, "GET", "List products"),
                        request(GET_PRODUCT, "GET", "Get product"),
                        request(33, "POST", "Create product"),
                        request(34, "PATCH", "Update stock"),
                        request(35, "DELETE", "Delete product"),
                    ],
                ),
                folder(4, "Orders", vec![request(41, "GET", "List orders")]),
            ],
        ),
        collection(
            20,
            "Payment Gateway",
            true,
            vec![
                folder(
                    21,
                    "Payments",
                    vec![
                        request(51, "POST", "Create payment"),
                        request(52, "GET", "Payment status"),
                    ],
                ),
                folder(22, "Refunds", vec![request(53, "POST", "Create refund")]),
                folder(23, "Receipts", vec![request(54, "GET", "Get receipt")]),
            ],
        ),
    ]
}

/// A tree whose visible rows number about `count` when everything is open.
pub fn large_tree(count: usize) -> Vec<Node> {
    const METHODS: [&str; 8] = [
        "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "PROPFIND",
    ];
    let folders = count.div_ceil(20);
    let mut ids = 1_001..;
    let mut next = move || ids.next().unwrap_or_default();
    let mut left = count;
    let mut nodes = Vec::new();
    for f in 0..folders {
        let folder_id = next();
        left = left.saturating_sub(1);
        let size = left.min(19);
        left -= size;
        let children = (0..size)
            .map(|r| {
                let id = next();
                let name = match r % 5 {
                    0 => format!("Get invoice {id} with a name that does not fit in the sidebar"),
                    1 => format!("Perbarui stok {id}"),
                    2 => format!("Daftar pesanan {id}"),
                    3 => format!("查询订单 {id}"),
                    _ => format!("Item {id}"),
                };
                request(id, METHODS[r % METHODS.len()], &name)
            })
            .collect();
        nodes.push(folder(folder_id, &format!("Folder {f}"), children));
    }
    nodes
}

fn table(
    rows: &[(bool, &str, &str, &str)],
) -> impl Iterator<Item = (bool, String, String, String)> {
    rows.iter()
        .map(|(on, k, v, d)| (*on, k.to_string(), v.to_string(), d.to_string()))
}

pub fn product_page() -> Page {
    Page {
        url: Field::new("{{baseUrl}}/products/:id?include=stock&currency=IDR"),
        params: KvTable::new(table(&[
            (true, "include", "stock", "Add stock per variant"),
            (true, "currency", "IDR", ""),
            (false, "fields", "id,name,price", "Only these fields"),
        ])),
        path: KvTable::fixed(table(&[(true, "id", "1042", "Product ID")])),
        section: 1,
    }
}

pub fn empty_page(url: &str) -> Page {
    Page {
        url: Field::new(url),
        params: KvTable::default(),
        path: KvTable::fixed([]),
        section: 1,
    }
}

/// A page with many parameters. Every third value has a variable.
pub fn large_page(rows: usize) -> Page {
    let rows = (0..rows).map(|i| {
        let value = match i % 3 {
            0 => format!("{{{{baseUrl}}}}/items/{i}"),
            1 => format!("value {i}"),
            _ => format!("Bearer {{{{missing{i}}}}}"),
        };
        (
            i % 7 != 0,
            format!("parameter_{i}"),
            value,
            format!("Description {i}"),
        )
    });
    Page {
        params: KvTable::new(rows),
        ..empty_page("{{baseUrl}}/large")
    }
}

/// Lines of the response in the mockup, as pieces with a colour group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Plain,
    Key,
    Text,
    Number,
}

pub const RESPONSE: &str = r#"{
  "id": 1042,
  "sku": "KOPI-GAYO-250",
  "name": "Kopi Gayo 250 g",
  "price": {
    "amount": 68000,
    "currency": "IDR"
  },
  "stock": 37,
  "tags": ["kopi", "arabika"],
  "variants": [
    {
      "id": "v1",
      "name": "Biji"
    }
  ]
}"#;

/// A very small highlighter for the sample above.
pub fn color_line(line: &str) -> Vec<(&str, Code)> {
    let mut pieces = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let first = rest.as_bytes()[0];
        let (length, code) = if first == b'"' {
            let end = rest[1..].find('"').map_or(rest.len(), |n| n + 2);
            (
                end,
                if rest[end..].starts_with(':') {
                    Code::Key
                } else {
                    Code::Text
                },
            )
        } else if first.is_ascii_digit() {
            (
                rest.find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len()),
                Code::Number,
            )
        } else {
            (
                rest.find(|c: char| c == '"' || c.is_ascii_digit())
                    .unwrap_or(rest.len()),
                Code::Plain,
            )
        };
        let (piece, after) = rest.split_at(length);
        pieces.push((piece, code));
        rest = after;
    }
    pieces
}
