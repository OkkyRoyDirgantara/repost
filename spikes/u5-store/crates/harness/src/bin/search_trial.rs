//! Compare word search (as documented) with trigram search on 20,000 requests.
use harness::generate;
use rusqlite::{Connection, params};
use std::time::Instant;
fn main() {
    let tree = json_tree::parse(&generate::collection("Big", 20_000, 0)).unwrap();
    let vault = store::secrets::Vault::new("k", &store::secrets::SecretKey::random().unwrap());
    let rows = store::collection::split(tree, &|v: &json_tree::Value| vault.seal(v)).unwrap();
    for (label, option) in [("words (documented)", ""), ("trigram", ", tokenize='trigram remove_diacritics 1'")] {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!("CREATE VIRTUAL TABLE s USING fts5(name, url_text, description, content='', contentless_delete=1{option});")).unwrap();
        let t = Instant::now();
        conn.execute_batch("BEGIN").unwrap();
        for (pk, node) in (1i64..).zip(&rows.nodes) {
            let name = node.summary.name.as_deref().map(|n| if pk == 77 { "getOrderById" } else { n });
            conn.prepare_cached("INSERT INTO s(rowid, name, url_text, description) VALUES (?1,?2,?3,?4)").unwrap().execute(params![pk, name, node.summary.url, node.summary.description]).unwrap();
        }
        conn.execute_batch("COMMIT").unwrap();
        let build = t.elapsed().as_secs_f64() * 1e3;
        let size: i64 = conn.query_row("SELECT page_count * page_size FROM pragma_page_count, pragma_page_size", [], |r| r.get(0)).unwrap();
        println!("{label}: {} rows, build {build:.0} ms, {:.1} MB", rows.nodes.len(), size as f64 / 1e6);
        for word in ["OrderById", "user", "id", "ice"] {
            let query = if option.is_empty() { format!("\"{word}\"*") } else { format!("\"{word}\"") };
            let t = Instant::now();
            let hits = conn.prepare("SELECT rowid FROM s WHERE s MATCH ?1 ORDER BY bm25(s, 10.0, 4.0, 1.0) LIMIT 50").unwrap().query_map([&query], |r| r.get::<_, i64>(0)).unwrap().count();
            println!("  {word:?}: {hits} hits, {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        }
        conn.execute("DELETE FROM s WHERE rowid = 77", []).unwrap();
        println!("  delete works, integrity: {:?}", conn.execute("INSERT INTO s(s) VALUES('integrity-check')", []).is_ok());
    }
    let t = Instant::now();
    let hits = rows.nodes.iter().filter(|n| [&n.summary.name, &n.summary.url].into_iter().flatten().any(|s| s.to_lowercase().contains("ser"))).count();
    println!("in memory, name and address: {hits} hits, {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
}
