# Third-party data in this crate

Only test data. The licences of the crates in `Cargo.toml` are not listed here.

## Collection files of Newman 6.2.3 and of the Postman collection schemas

- Sources: <https://github.com/postmanlabs/newman> (version 6.2.3) and <https://github.com/postmanlabs/schemas>, both by Postman Inc.
- Used in: `tests/fixtures/official/`, read by `tests/collections.rs` to check that real collection files come out of the database as they went in
- Changes: none. Only the 182 files that are collections (a JSON object with `info` and `item`) were copied; folders are as in the sources
- Licence: Apache License 2.0. The full text is next to the files: `tests/fixtures/official/newman/LICENSE.md` and `tests/fixtures/official/schemas/LICENSE.md`
