//! Private keys in PEM or DER, and the JWS signatures made with them.

use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::{ObjectIdentifier, PrivateKeyInfoRef};
use rsa::rand_core::{TryCryptoRng, TryRng};
use rsa::signature::Signer;
use rsa::traits::PublicKeyParts;

use super::body::{hmac_sha256, hmac_sha384, hmac_sha512};
use super::{AuthError, Entropy, js};

const RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const RSASSA_PSS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.10");
const EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    Hmac,
    RsaPkcs1,
    RsaPss,
    Ecdsa,
}

/// A JWS algorithm such as `RS256`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct JwsAlgorithm {
    pub family: Family,
    bits: u16,
}

impl JwsAlgorithm {
    pub(super) fn parse(name: &str) -> Option<Self> {
        let (family, bits) = name.split_at_checked(2)?;
        let family = match family {
            "HS" => Family::Hmac,
            "RS" => Family::RsaPkcs1,
            "PS" => Family::RsaPss,
            "ES" => Family::Ecdsa,
            _ => return None,
        };
        let bits = match bits {
            "256" => 256,
            "384" => 384,
            "512" => 512,
            _ => return None,
        };
        Some(Self { family, bits })
    }

    pub(super) fn hmac(self, secret: &[u8], data: &[u8]) -> Vec<u8> {
        match self.bits {
            256 => hmac_sha256(secret, data),
            384 => hmac_sha384(secret, data),
            _ => hmac_sha512(secret, data),
        }
    }
}

/// Hash functions of the OAuth 1.0 RSA methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RsaHash {
    Sha1,
    Sha256,
    Sha512,
}

pub(super) enum PrivateKey {
    Rsa {
        key: Box<rsa::PrivateKey>,
        /// The file says that the key is only for PSS.
        pss_only: bool,
    },
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
    P521(p521::ecdsa::SigningKey),
}

fn unreadable() -> AuthError {
    AuthError::invalid("The private key could not be read. Enter a valid key in PEM format.")
}

fn wrong_key(needed: &str) -> AuthError {
    AuthError::Invalid(format!(
        "The private key does not fit the algorithm: {needed} is needed."
    ))
}

impl PrivateKey {
    /// Reads the first private key of a PEM text: PKCS#8, PKCS#1 or SEC1. Line breaks may be
    /// missing, because keys are often pasted into one line.
    pub(super) fn from_pem(text: &str) -> Result<Self, AuthError> {
        const DASHES: &str = "-----";
        let mut rest = text;
        while let Some((_, begun)) = rest.split_once("-----BEGIN ") {
            let (label, after) = begun.split_once(DASHES).ok_or_else(unreadable)?;
            let (body, tail) = after.split_once("-----END ").ok_or_else(unreadable)?;
            rest = tail;
            if !label.ends_with("PRIVATE KEY") {
                continue;
            }
            if label.starts_with("ENCRYPTED") || body.contains("ENCRYPTED") {
                return Err(AuthError::invalid(
                    "The private key is protected with a passphrase. Enter a key without one.",
                ));
            }
            let der = js::decode_base64(body);
            return match label {
                "PRIVATE KEY" => Self::from_pkcs8(&der),
                "RSA PRIVATE KEY" => Self::from_pkcs1(&der),
                "EC PRIVATE KEY" => Self::from_sec1(&der),
                _ => Err(unreadable()),
            };
        }
        Err(unreadable())
    }

    /// Reads PKCS#8 or PKCS#1 without PEM around it.
    pub(super) fn from_der(der: &[u8]) -> Result<Self, AuthError> {
        Self::from_pkcs8(der).or_else(|_| Self::from_pkcs1(der))
    }

    fn from_pkcs1(der: &[u8]) -> Result<Self, AuthError> {
        let key = rsa::PrivateKey::from_pkcs1_der(der).map_err(|_| unreadable())?;
        Ok(Self::Rsa {
            key: Box::new(key),
            pss_only: false,
        })
    }

    fn from_pkcs8(der: &[u8]) -> Result<Self, AuthError> {
        let info = PrivateKeyInfoRef::try_from(der).map_err(|_| unreadable())?;
        let inner = info.private_key.as_bytes();
        match info.algorithm.oid {
            RSA_ENCRYPTION => Self::from_pkcs1(inner),
            RSASSA_PSS => match Self::from_pkcs1(inner)? {
                Self::Rsa { key, .. } => Ok(Self::Rsa {
                    key,
                    pss_only: true,
                }),
                other => Ok(other),
            },
            EC_PUBLIC_KEY => {
                let p256 = p256::SecretKey::try_from(info.clone()).map(|k| Self::P256(k.into()));
                let p384 = || p384::SecretKey::try_from(info.clone()).map(|k| Self::P384(k.into()));
                let p521 = || p521::SecretKey::try_from(info.clone()).map(|k| Self::P521(k.into()));
                p256.or_else(|_| p384())
                    .or_else(|_| p521())
                    .map_err(|_| unreadable())
            }
            _ => Err(unreadable()),
        }
    }

    fn from_sec1(der: &[u8]) -> Result<Self, AuthError> {
        let p256 = p256::SecretKey::from_sec1_der(der).map(|k| Self::P256(k.into()));
        let p384 = || p384::SecretKey::from_sec1_der(der).map(|k| Self::P384(k.into()));
        let p521 = || p521::SecretKey::from_sec1_der(der).map(|k| Self::P521(k.into()));
        p256.or_else(|_| p384())
            .or_else(|_| p521())
            .map_err(|_| unreadable())
    }

    /// A JWS signature. ECDSA uses the fixed-size form of RFC 7518.
    pub(super) fn sign_jws(
        &self,
        algorithm: JwsAlgorithm,
        data: &[u8],
        entropy: &mut dyn Entropy,
    ) -> Result<Vec<u8>, AuthError> {
        match (algorithm.family, algorithm.bits) {
            (Family::Ecdsa, 256) => match self {
                Self::P256(key) => {
                    ecdsa(key, data).map(|s: p256::ecdsa::Signature| s.to_bytes().to_vec())
                }
                _ => Err(wrong_key("an EC key on curve P-256")),
            },
            (Family::Ecdsa, 384) => match self {
                Self::P384(key) => {
                    ecdsa(key, data).map(|s: p384::ecdsa::Signature| s.to_bytes().to_vec())
                }
                _ => Err(wrong_key("an EC key on curve P-384")),
            },
            (Family::Ecdsa, _) => match self {
                Self::P521(key) => {
                    ecdsa(key, data).map(|s: p521::ecdsa::Signature| s.to_bytes().to_vec())
                }
                _ => Err(wrong_key("an EC key on curve P-521")),
            },
            (family, bits) => {
                let is_pss = family == Family::RsaPss;
                let Self::Rsa { key, pss_only } = self else {
                    return Err(wrong_key("an RSA key"));
                };
                if *pss_only && !is_pss {
                    return Err(wrong_key("an RSA key that is not limited to PSS"));
                }
                if key.n().bit_width() < 2048 {
                    return Err(wrong_key("an RSA key of 2048 bits or more"));
                }
                let rng = &mut SignatureRng(entropy);
                let signature = match (is_pss, bits) {
                    (false, 256) => key.pkcs1v15_sign_with_rng::<sha2::Sha256, _>(rng, data),
                    (false, 384) => key.pkcs1v15_sign_with_rng::<sha2::Sha384, _>(rng, data),
                    (false, _) => key.pkcs1v15_sign_with_rng::<sha2::Sha512, _>(rng, data),
                    (true, 256) => key.pss_sign_with_rng::<sha2::Sha256, _>(rng, data),
                    (true, 384) => key.pss_sign_with_rng::<sha2::Sha384, _>(rng, data),
                    (true, _) => key.pss_sign_with_rng::<sha2::Sha512, _>(rng, data),
                };
                signature.map_err(|_| signing_failed())
            }
        }
    }

    /// RSASSA-PKCS1-v1_5 for OAuth 1.0.
    pub(super) fn sign_pkcs1(
        &self,
        hash: RsaHash,
        data: &[u8],
        entropy: &mut dyn Entropy,
    ) -> Result<Vec<u8>, AuthError> {
        let Self::Rsa { key, .. } = self else {
            return Err(wrong_key("an RSA key"));
        };
        let rng = &mut SignatureRng(entropy);
        match hash {
            RsaHash::Sha1 => key.pkcs1v15_sign_with_rng::<sha1::Sha1, _>(rng, data),
            RsaHash::Sha256 => key.pkcs1v15_sign_with_rng::<sha2::Sha256, _>(rng, data),
            RsaHash::Sha512 => key.pkcs1v15_sign_with_rng::<sha2::Sha512, _>(rng, data),
        }
        .map_err(|_| signing_failed())
    }
}

fn ecdsa<S>(key: &impl Signer<S>, data: &[u8]) -> Result<S, AuthError> {
    key.try_sign(data).map_err(|_| signing_failed())
}

fn signing_failed() -> AuthError {
    AuthError::invalid("The request could not be signed with this private key.")
}

/// Gives the RSA code our replaceable random source, for PSS salts and blinding.
struct SignatureRng<'a>(&'a mut dyn Entropy);

impl TryRng for SignatureRng<'_> {
    type Error = AuthError;

    fn try_next_u32(&mut self) -> Result<u32, AuthError> {
        let mut bytes = [0; 4];
        self.0.fill(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, AuthError> {
        let mut bytes = [0; 8];
        self.0.fill(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), AuthError> {
        self.0.fill(out)
    }
}

impl TryCryptoRng for SignatureRng<'_> {}
