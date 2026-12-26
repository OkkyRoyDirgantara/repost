//! Time and memory of reading and writing large files of Postman.
//!
//! ```text
//! cargo run --release -p api-formats --example transfer_measure -- make FOLDER
//! /usr/bin/time -l target/release/examples/transfer_measure read FOLDER/many.json
//! /usr/bin/time -l target/release/examples/transfer_measure all FOLDER/many.json
//! /usr/bin/time -l target/release/examples/transfer_measure folder FOLDER
//! /usr/bin/time -l target/release/examples/transfer_measure store FOLDER/many.json
//! ```
//!
//! `read` stops when the file is in memory, so that its peak is the one of reading. `store` goes
//! into a new database and out again. Each run is a process of its own, because the peak never
//! goes down again.

use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

use api_formats::export::{Choices, Export, ExportKind, write_file};
use api_formats::folder::{FolderLimits, scan};
use api_formats::import::{Content, Limits, from_file};
use api_formats::preview::SecretNames;
use api_store::collection::{create_workspace, export, insert, split};
use api_store::secrets::{SealedSecret, SecretKey, Vault};
use api_store::{Trust, db};

const MB: usize = 1024 * 1024;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["make", folder] => make(Path::new(folder)),
        ["read", file] => read(Path::new(file), false),
        ["all", file] => read(Path::new(file), true),
        ["folder", folder] => read_folder(Path::new(folder)),
        ["store", file] => store(Path::new(file)),
        _ => Err("make FOLDER, read FILE, all FILE, folder FOLDER or store FILE".into()),
    }
}

fn make(folder: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(folder)?;
    let save = |name: &str, text: String| {
        println!("{name}: {:.1} MB", text.len() as f64 / MB as f64);
        fs::write(folder.join(name), text)
    };
    // As in NFR-03: 40 folders with 50 requests each.
    save("requests-2000.json", collection(2_000, 300))?;
    // 50 MB of ordinary requests, and 50 MB that are nearly all saved responses.
    save("many.json", collection(35_300, 300))?;
    save("bodies.json", collection(2_000, 22_500))?;
    // The smallest texts that reach the limit for values.
    let filler = |entry: &str, count: usize| {
        let list = vec![entry; count].join(",");
        format!(
            r#"{{"info":{{"name":"C","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}},"item":[],"x":[{list}]}}"#
        )
    };
    save("numbers.json", filler("0", 4_999_900))?;
    save("objects.json", filler(r#"{"a":0}"#, 2_499_900))?;
    save("lists.json", filler("[[]]", 1_666_600))?;
    Ok(())
}

/// Requests like the ones of real collections: 76 values and 1.4 KB, with one example.
fn collection(requests: usize, body: usize) -> String {
    let mut out = String::from(
        r#"{"info":{"_postman_id":"5b1c7a52-0000-4000-8000-000000000000","name":"Large","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"variable":[{"key":"baseUrl","value":"https://api.test","type":"string"}],"auth":{"type":"bearer","bearer":[{"key":"token","value":"{{token}}","type":"string"}]},"item":["#,
    );
    let response = "{\\\"id\\\":1,\\\"name\\\":\\\"a\\\"}".repeat(body / 23 + 1);
    for number in 0..requests {
        if number % 50 == 0 {
            out.push_str(if number == 0 { "" } else { "]}," });
            let _ = write!(out, r#"{{"name":"Folder {}","item":["#, number / 50);
        } else {
            out.push(',');
        }
        let _ = write!(
            out,
            r#"{{"name":"Get user {number}","event":[{{"listen":"test","script":{{"type":"text/javascript","exec":["pm.test('Status code is 200', function () {{","    pm.response.to.have.status(200);","}});"]}}}}],"request":{{"method":"POST","header":[{{"key":"Content-Type","value":"application/json"}},{{"key":"X-Request","value":"{{{{request}}}}"}},{{"key":"Accept","value":"*/*","disabled":true}}],"body":{{"mode":"raw","raw":"{{\n    \"name\": \"{{{{name}}}}\",\n    \"number\": {number}\n}}","options":{{"raw":{{"language":"json"}}}}}},"url":{{"raw":"{{{{baseUrl}}}}/users/:id/items?page=1&size=20","host":["{{{{baseUrl}}}}"],"path":["users",":id","items"],"query":[{{"key":"page","value":"1"}},{{"key":"size","value":"20"}}],"variable":[{{"key":"id","value":"{number}"}}]}},"description":"Returns one user with everything that belongs to it."}},"response":[{{"name":"200 OK","originalRequest":{{"method":"POST","header":[],"url":{{"raw":"{{{{baseUrl}}}}/users/1/items","host":["{{{{baseUrl}}}}"],"path":["users","1","items"]}}}},"status":"OK","code":200,"_postman_previewlanguage":"json","header":[{{"key":"Content-Type","value":"application/json"}},{{"key":"Set-Cookie","value":"sid=abc; Path=/"}}],"cookie":[],"body":"{response}"}}]}}"#
        );
    }
    out.push_str("]}]}");
    out
}

fn read(path: &Path, everything: bool) -> Result<(), Box<dyn Error>> {
    let started = Instant::now();
    let import = from_file(path, &Limits::default())?;
    println!("read      {:>8.1?}", started.elapsed());
    let Content::Collection(file) = import.content else {
        return Err("not a collection".into());
    };
    if !everything {
        return Ok(());
    }

    let secrets = SecretNames {
        environment: ["token".to_owned()].into(),
        ..SecretNames::default()
    };
    let started = Instant::now();
    let preview = file.preview(&secrets);
    println!(
        "preview   {:>8.1?}  {} folders, {} requests, complete: {}",
        started.elapsed(),
        preview.folders,
        preview.requests,
        preview.used_variables_complete
    );

    let started = Instant::now();
    let export = Export::new(ExportKind::Collection, file.into_doc(), &[]);
    println!(
        "check     {:>8.1?}  {} secrets",
        started.elapsed(),
        export.check().secrets.total
    );
    let started = Instant::now();
    let text = export.into_text(Choices::default());
    println!(
        "text      {:>8.1?}  {:.1} MB",
        started.elapsed(),
        text.len() as f64 / MB as f64
    );
    let started = Instant::now();
    let target = path.with_extension("export.tmp");
    write_file(&target, &text)?;
    println!("write     {:>8.1?}", started.elapsed());
    fs::remove_file(target)?;
    Ok(())
}

fn read_folder(folder: &Path) -> Result<(), Box<dyn Error>> {
    let started = Instant::now();
    let found = scan(folder, &FolderLimits::default(), &|_| false, &|| false)?;
    println!(
        "folder    {:>8.1?}  {} files, stopped: {:?}",
        started.elapsed(),
        found.files.len(),
        found.stopped
    );
    Ok(())
}

/// The way of a file into the database, and of the collection out of it for an export.
fn store(path: &Path) -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let mut conn = db::open(folder.path())?;
    let vault = Vault::new("key-1", &SecretKey::random()?);
    let import = from_file(path, &Limits::default())?;
    let Content::Collection(file) = import.content else {
        return Err("not a collection".into());
    };
    let started = Instant::now();
    let rows = split(file.into_doc(), &|value| vault.seal(value))?;
    println!("split     {:>8.1?}", started.elapsed());
    let started = Instant::now();
    let tx = conn.transaction()?;
    let workspace = create_workspace(&tx, "Test")?;
    insert(&tx, &workspace, &rows, Trust::Untrusted)?;
    tx.commit()?;
    println!("insert    {:>8.1?}", started.elapsed());
    let started = Instant::now();
    let open = |id: &str| Ok(vault.open(&SealedSecret::load(&conn, id)?)?);
    let doc = export(&conn, &rows.id, &open)?;
    println!("join      {:>8.1?}", started.elapsed());
    drop(doc);
    Ok(())
}
