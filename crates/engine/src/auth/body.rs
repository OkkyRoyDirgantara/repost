//! Hashes, and the digest of the request body that some schemes sign.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use sha2::digest::{Digest, DynDigest};

use super::{AuthParams, AuthRequest, awsv4, digest, edgegrid, hawk, header_values, oauth1};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HashAlg {
    Md5,
    Sha1,
    Sha256,
    Sha512,
    Sha512Trunc256,
}

impl HashAlg {
    fn hasher(self) -> Box<dyn DynDigest + Send> {
        match self {
            Self::Md5 => Box::new(md5::Md5::new()),
            Self::Sha1 => Box::new(sha1::Sha1::new()),
            Self::Sha256 => Box::new(sha2::Sha256::new()),
            Self::Sha512 => Box::new(sha2::Sha512::new()),
            Self::Sha512Trunc256 => Box::new(sha2::Sha512_256::new()),
        }
    }

    pub(super) fn hash(self, data: &[u8]) -> Box<[u8]> {
        let mut hasher = self.hasher();
        hasher.update(data);
        hasher.finalize()
    }

    pub(super) fn hash_hex(self, data: &[u8]) -> String {
        hex(&self.hash(data))
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn base64_text(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

macro_rules! hmac_fn {
    ($name:ident, $hash:ty) => {
        pub(super) fn $name(key: &[u8], data: &[u8]) -> Vec<u8> {
            // HMAC takes a key of any length, so the error case cannot happen.
            let Ok(mut mac) = <Hmac<$hash> as KeyInit>::new_from_slice(key) else {
                return Vec::new();
            };
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
    };
}

hmac_fn!(hmac_md5, md5::Md5);
hmac_fn!(hmac_sha1, sha1::Sha1);
hmac_fn!(hmac_sha256, sha2::Sha256);
hmac_fn!(hmac_sha384, sha2::Sha384);
hmac_fn!(hmac_sha512, sha2::Sha512);

#[derive(Clone, Copy)]
pub(super) enum Encoding {
    Hex,
    Base64,
}

/// Calculates the body digest of a scheme piece by piece, for a body that is read from a file.
pub struct BodyDigest {
    hasher: Box<dyn DynDigest + Send>,
    encoding: Encoding,
    /// Written after the body.
    suffix: &'static [u8],
    /// Bytes that still count.
    remaining: u64,
}

impl fmt::Debug for BodyDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyDigest").finish_non_exhaustive()
    }
}

impl BodyDigest {
    pub(super) fn new(algorithm: HashAlg, encoding: Encoding) -> Self {
        Self {
            hasher: algorithm.hasher(),
            encoding,
            suffix: b"",
            remaining: u64::MAX,
        }
    }

    pub(super) fn with_frame(mut self, prefix: &[u8], suffix: &'static [u8]) -> Self {
        self.hasher.update(prefix);
        self.suffix = suffix;
        self
    }

    pub(super) fn with_limit(mut self, bytes: u64) -> Self {
        self.remaining = bytes;
        self
    }

    pub fn update(&mut self, chunk: &[u8]) {
        let take = usize::try_from(self.remaining)
            .unwrap_or(usize::MAX)
            .min(chunk.len());
        self.remaining -= take as u64;
        self.hasher.update(&chunk[..take]);
    }

    /// The text for [`AuthRequest::body_digest`].
    pub fn finish(mut self) -> String {
        self.hasher.update(self.suffix);
        let hash = self.hasher.finalize();
        match self.encoding {
            Encoding::Hex => hex(&hash),
            Encoding::Base64 => base64_text(&hash),
        }
    }

    /// The digest of the body of `request`, or `None` when it is unknown.
    pub(super) fn of(mut self, request: &AuthRequest<'_>) -> Option<String> {
        match request.body {
            Some(body) => {
                self.update(body);
                Some(self.finish())
            }
            None => request.body_digest.map(str::to_owned),
        }
    }
}

/// The digest a scheme needs for a streamed body, or `None` when it does not sign the body.
///
/// Ask again for every attempt: Digest only knows after the challenge of the server.
pub fn body_digest(
    kind: &str,
    params: &AuthParams,
    method: &str,
    headers: &[(String, String)],
) -> Option<BodyDigest> {
    match kind {
        "digest" => digest::body_digest(params),
        "awsv4" => awsv4::body_digest(params),
        "oauth1" => oauth1::body_digest(params),
        "hawk" => hawk::body_digest(params, header_values(headers, "content-type").next_back()),
        "edgegrid" => edgegrid::body_digest(params, method),
        _ => None,
    }
}
