//! Client certificates, one for each host that asks for one. The table holds the places of the
//! files; they are read when a request is sent. A passphrase is a sealed secret.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension as _, Row, params};

use crate::reply::Reply;
use crate::secrets::SecretText;
use crate::thread::StoreHandle;
use crate::{Result, StoreError, new_id};

/// The longest name that DNS knows, with room for brackets.
const LONGEST_HOST: usize = 255;

#[derive(Clone, PartialEq, Eq)]
pub struct Certificate {
    pub id: String,
    /// A name such as `api.example.com`. `*` stands for any text.
    pub host: String,
    /// `None`: 443.
    pub port: Option<u16>,
    pub files: CertificateFiles,
    /// The row of the passphrase, when there is one.
    pub passphrase: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum CertificateFiles {
    /// A certificate and its key.
    Pem { certificate: PathBuf, key: PathBuf },
    /// Both in one file.
    Pfx(PathBuf),
}

/// What the user entered.
#[derive(Clone)]
pub struct CertificateInput {
    pub host: String,
    pub port: Option<u16>,
    pub files: CertificateFiles,
    pub passphrase: Passphrase,
    pub enabled: bool,
}

#[derive(Clone)]
pub enum Passphrase {
    /// The one that is stored already, if any.
    Keep,
    /// An empty text means that there is none.
    Set(SecretText),
}

// Paths hold the name of the user.
impl std::fmt::Debug for Certificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Certificate")
            .field("id", &self.id)
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for CertificateFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pem { .. } => "Pem",
            Self::Pfx(_) => "Pfx",
        })
    }
}

impl std::fmt::Debug for CertificateInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertificateInput")
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<Option<Certificate>> {
    let path = |at| -> rusqlite::Result<Option<PathBuf>> {
        Ok(row.get::<_, Option<String>>(at)?.map(PathBuf::from))
    };
    let files = match (path(3)?, path(4)?, path(5)?) {
        (_, _, Some(pfx)) => CertificateFiles::Pfx(pfx),
        (Some(certificate), Some(key), None) => CertificateFiles::Pem { certificate, key },
        // Damaged: there is nothing to use.
        _ => return Ok(None),
    };
    Ok(Some(Certificate {
        id: row.get(0)?,
        host: row.get(1)?,
        port: row.get(2)?,
        files,
        passphrase: row.get(6)?,
        enabled: row.get(7)?,
    }))
}

/// By host and port.
pub(crate) fn list(conn: &Connection) -> Result<Vec<Certificate>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, host_pattern, port, cert_path, key_path, pfx_path, passphrase_secret_id, enabled
         FROM client_certificate ORDER BY host_pattern COLLATE NOCASE, port, id",
    )?;
    let rows = statement.query_map([], read)?;
    // A row with a value of another type is skipped like a damaged one.
    Ok(rows.filter_map(|row| row.ok().flatten()).collect())
}

fn text_of(path: &Path) -> Result<&str> {
    match path.to_str() {
        Some(text) if path.is_absolute() => Ok(text),
        _ => Err(StoreError::Invalid("This file can't be used")),
    }
}

fn is_host(host: &str) -> bool {
    let is_bad = |c: char| c.is_whitespace() || c.is_control() || "/\\@?#".contains(c);
    !host.is_empty() && host.len() <= LONGEST_HOST && !host.contains(is_bad)
}

impl StoreHandle {
    /// Every client certificate, by host.
    pub fn certificates(&self) -> Reply<Vec<Certificate>> {
        self.call(|s| list(&s.conn))
    }

    /// Adds a certificate, or changes the one with this id. Answers with all of them.
    pub fn save_certificate(
        &self,
        id: Option<String>,
        input: CertificateInput,
    ) -> Reply<Vec<Certificate>> {
        self.call(move |s| {
            let host = input.host.trim();
            if !is_host(host) {
                return Err(StoreError::Invalid("This is not the name of a host"));
            }
            let (certificate, key, pfx) = match &input.files {
                CertificateFiles::Pem { certificate, key } => {
                    (Some(text_of(certificate)?), Some(text_of(key)?), None)
                }
                CertificateFiles::Pfx(file) => (None, None, Some(text_of(file)?)),
            };
            let files = (certificate, key, pfx);
            s.keeper.transaction(&mut s.conn, |tx, keeper| {
                let before: Option<Option<String>> = match &id {
                    None => None,
                    Some(id) => tx
                        .prepare_cached(
                            "SELECT passphrase_secret_id FROM client_certificate WHERE id = ?1",
                        )?
                        .query_row([id], |row| row.get(0))
                        .optional()?,
                };
                if id.is_some() && before.is_none() {
                    return Err(StoreError::NotFound("certificate"));
                }
                let before = before.flatten();
                let passphrase = match &input.passphrase {
                    Passphrase::Keep => before,
                    Passphrase::Set(text) if text.as_str().is_empty() => None,
                    Passphrase::Set(text) => {
                        let known: Vec<String> = before.into_iter().collect();
                        Some(keeper.store_value(tx, text.as_str(), &known)?)
                    }
                };
                tx.prepare_cached(
                    "INSERT INTO client_certificate
                       (id, host_pattern, port, cert_path, key_path, pfx_path,
                        passphrase_secret_id, enabled)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(id) DO UPDATE SET host_pattern = excluded.host_pattern,
                       port = excluded.port, cert_path = excluded.cert_path,
                       key_path = excluded.key_path, pfx_path = excluded.pfx_path,
                       passphrase_secret_id = excluded.passphrase_secret_id,
                       enabled = excluded.enabled",
                )?
                .execute(params![
                    id.clone().unwrap_or_else(new_id),
                    host,
                    input.port,
                    files.0,
                    files.1,
                    files.2,
                    passphrase,
                    input.enabled,
                ])?;
                list(tx)
            })
        })
    }

    /// Uses this certificate, or not. Answers with all of them.
    pub fn enable_certificate(
        &self,
        id: impl Into<String>,
        enabled: bool,
    ) -> Reply<Vec<Certificate>> {
        let id = id.into();
        self.call(move |s| {
            let sql = "UPDATE client_certificate SET enabled = ?2 WHERE id = ?1";
            match s.conn.execute(sql, params![id, enabled])? {
                0 => Err(StoreError::NotFound("certificate")),
                _ => list(&s.conn),
            }
        })
    }

    /// Forgets a certificate. Its files stay. Answers with the others.
    pub fn remove_certificate(&self, id: impl Into<String>) -> Reply<Vec<Certificate>> {
        let id = id.into();
        self.call(move |s| {
            let sql = "DELETE FROM client_certificate WHERE id = ?1";
            s.conn.execute(sql, [&id])?;
            list(&s.conn)
        })
    }
}
