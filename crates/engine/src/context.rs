//! What one send needs from outside, as plain data and two small traits. The Store will fill
//! this in; the engine itself knows nothing about SQLite.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use api_core::json::Value;
use api_core::settings::{SecretRef, Settings};
use api_core::vars::Scopes;

use crate::oauth2::RenewableToken;
use crate::scripts::ScriptSetup;

/// Everything about one request that is to be sent.
#[derive(Clone)]
pub struct ExecutionContext {
    /// The item as it is stored or drafted: `{"name": .., "request": {..},
    /// "protocolProfileBehavior": {..}}`. Variables are not filled in. Scripts in it are not
    /// read, see `scripts`.
    pub item: Value,
    /// The collection first, then the folders down to the one that holds the item. Only `auth`
    /// and `protocolProfileBehavior` are read from them.
    pub parents: Vec<Value>,
    pub scopes: Scopes,
    /// The settings of the application: the last place where a request setting is looked up.
    pub settings: Settings,
    /// The client certificates of the application, for all hosts.
    pub certificates: Vec<Certificate>,
    pub secrets: Arc<dyn SecretSource>,
    pub files: Arc<dyn FileAccess>,
    /// The scripts of the collection, the folders and the request. `None` when there are none,
    /// and when they are not trusted. Then no process is started.
    pub scripts: Option<ScriptSetup>,
    /// The token in the authorization that applies, when it can be renewed. It is renewed
    /// before the scripts run, if it has expired.
    pub token: Option<RenewableToken>,
}

impl ExecutionContext {
    /// A context for an item without parents, variables, stored secrets or file limits.
    pub fn new(item: Value) -> Self {
        Self {
            item,
            parents: Vec::new(),
            scopes: Scopes::default(),
            settings: Settings::default(),
            certificates: Vec::new(),
            secrets: Arc::new(NoSecrets),
            files: Arc::new(AnyFile),
            scripts: None,
            token: None,
        }
    }
}

/// A client certificate for one host. Its files are read when a request is sent.
#[derive(Clone)]
pub struct Certificate {
    /// A name such as `api.example.com`. `*` stands for any text.
    pub host: String,
    /// `None`: 443.
    pub port: Option<u16>,
    pub files: CertificateFiles,
    /// The passphrase is in [`SecretSource`].
    pub passphrase: Option<SecretRef>,
}

#[derive(Clone)]
pub enum CertificateFiles {
    Pem { certificate: PathBuf, key: PathBuf },
    Pfx(PathBuf),
}

/// Names no value: items hold tokens and passwords.
impl fmt::Debug for ExecutionContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecutionContext")
            .field("parents", &self.parents.len())
            .field("scripts", &self.scripts.is_some())
            .finish_non_exhaustive()
    }
}

/// Opens stored secrets: the value behind `{"$secret": "<id>"}` in an auth block, and the
/// password of the proxy.
pub trait SecretSource: Send + Sync {
    /// `None` when the secret does not exist or cannot be opened. The send then stops.
    fn secret(&self, id: &str) -> Option<String>;
}

/// Says which files a request may attach (architecture section 5.3): those in the working
/// folder and those the user picked.
pub trait FileAccess: Send + Sync {
    /// The place of an attachment as it is stored in the item. A path that is not absolute
    /// starts at the working folder.
    fn resolve(&self, path: &Path) -> PathBuf {
        path.to_path_buf()
    }

    /// Asked with the result of [`FileAccess::resolve`].
    fn may_read(&self, path: &Path) -> bool;
}

/// A source without secrets.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSecrets;

impl SecretSource for NoSecrets {
    fn secret(&self, _id: &str) -> Option<String> {
        None
    }
}

/// Every file may be read. For tests and tools, not for imported collections.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnyFile;

impl FileAccess for AnyFile {
    fn may_read(&self, _path: &Path) -> bool {
        true
    }
}

/// Files inside one of the folders, and single files that were granted.
#[derive(Debug, Clone, Default)]
pub struct GrantedFiles {
    /// The working folder first: paths that are not absolute start there.
    pub folders: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    /// The data folder of the application. Nothing in it is read, also not when the user
    /// granted a folder around it (architecture section 12). Only a folder of `folders` that
    /// lies inside of it, such as the default working folder, is still allowed.
    pub data_folder: Option<PathBuf>,
}

impl FileAccess for GrantedFiles {
    fn resolve(&self, path: &Path) -> PathBuf {
        match self.folders.first() {
            Some(folder) if path.is_relative() => folder.join(path),
            _ => path.to_path_buf(),
        }
    }

    /// Compares real locations, so a link or `..` cannot lead out of a folder.
    fn may_read(&self, path: &Path) -> bool {
        let Ok(real) = path.canonicalize() else {
            // A file that does not exist is reported as missing, not as forbidden.
            return true;
        };
        let data = self.data_folder.as_ref();
        let data = data.map(|folder| folder.canonicalize().unwrap_or_else(|_| folder.clone()));
        // `folder` is the data folder or lies around it, and the file is in the data folder.
        let is_private = |folder: &Path| {
            let holds = |data: &PathBuf| real.starts_with(data) && data.starts_with(folder);
            data.as_ref().is_some_and(holds)
        };
        let inside = |folder: &PathBuf| {
            let folder = folder.canonicalize();
            folder.is_ok_and(|f| real.starts_with(&f) && !is_private(&f))
        };
        let same = |file: &PathBuf| {
            let in_data = data.as_ref().is_some_and(|data| real.starts_with(data));
            file.canonicalize().is_ok_and(|f| f == real) && !in_data
        };
        self.folders.iter().any(inside) || self.files.iter().any(same)
    }
}
