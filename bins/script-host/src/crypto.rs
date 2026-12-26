//! Native part of `crypto.subtle` and of CryptoJS' PBKDF2. Every helper takes
//! names and bytes and returns `None` when the input does not fit; the prelude
//! turns that into the DOMException of the Web Crypto API.

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

/// Upper bound for derived keys, so that a script cannot ask for gigabytes.
const MAX_DERIVED: usize = 1 << 20;

macro_rules! with_hash {
    ($name:expr, $h:ident => $body:expr) => {
        match $name {
            "SHA-1" => {
                type $h = Sha1;
                $body
            }
            "SHA-256" => {
                type $h = Sha256;
                $body
            }
            "SHA-384" => {
                type $h = Sha384;
                $body
            }
            "SHA-512" => {
                type $h = Sha512;
                $body
            }
            _ => None,
        }
    };
}

pub fn digest(hash: &str, data: &[u8]) -> Option<Vec<u8>> {
    with_hash!(hash, H => Some(H::digest(data).to_vec()))
}

pub fn hmac(hash: &str, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    with_hash!(hash, H => {
        let mut m = <Hmac<H> as KeyInit>::new_from_slice(key).ok()?;
        m.update(data);
        Some(m.finalize().into_bytes().to_vec())
    })
}

pub fn pbkdf2(
    hash: &str,
    password: &[u8],
    salt: &[u8],
    rounds: u32,
    len: usize,
) -> Option<Vec<u8>> {
    if len > MAX_DERIVED || rounds == 0 {
        return None;
    }
    let mut out = vec![0; len];
    with_hash!(hash, H => { pbkdf2::pbkdf2_hmac::<H>(password, salt, rounds, &mut out); Some(()) })?;
    Some(out)
}

pub fn hkdf(hash: &str, key: &[u8], salt: &[u8], info: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut out = vec![0; len.min(MAX_DERIVED)];
    with_hash!(hash, H => hkdf::Hkdf::<H>::new(Some(salt), key).expand(info, &mut out).ok())?;
    (out.len() == len).then_some(out)
}

/// `extra` is the counter length in bits for CTR and the tag length for GCM.
pub fn aes(
    mode: &str,
    encrypt: bool,
    key: &[u8],
    iv: &[u8],
    data: &[u8],
    aad: &[u8],
    extra: u32,
) -> Option<Vec<u8>> {
    match key.len() {
        16 => aes_with::<aes::Aes128>(mode, encrypt, key, iv, data, aad, extra),
        24 => aes_with::<aes::Aes192>(mode, encrypt, key, iv, data, aad, extra),
        32 => aes_with::<aes::Aes256>(mode, encrypt, key, iv, data, aad, extra),
        _ => None,
    }
}

fn aes_with<C>(
    mode: &str,
    encrypt: bool,
    key: &[u8],
    iv: &[u8],
    data: &[u8],
    aad: &[u8],
    extra: u32,
) -> Option<Vec<u8>>
where
    C: aes::cipher::BlockCipherEncrypt
        + aes::cipher::BlockCipherDecrypt
        + aes::cipher::BlockSizeUser<BlockSize = aes::cipher::consts::U16>
        + aes::cipher::KeyInit
        + Clone,
{
    use aes::cipher::{
        BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, StreamCipher, block_padding::Pkcs7,
    };
    use aes_gcm::{
        AesGcm,
        aead::{Aead, Payload},
    };
    match mode {
        "AES-CBC" if encrypt => Some(
            cbc::Encryptor::<C>::new_from_slices(key, iv)
                .ok()?
                .encrypt_padded_vec::<Pkcs7>(data),
        ),
        "AES-CBC" => cbc::Decryptor::<C>::new_from_slices(key, iv)
            .ok()?
            .decrypt_padded_vec::<Pkcs7>(data)
            .ok(),
        // Only full 128-bit counters; others are rare and refused.
        "AES-CTR" if extra == 128 => {
            let mut out = data.to_vec();
            ctr::Ctr128BE::<C>::new_from_slices(key, iv)
                .ok()?
                .apply_keystream(&mut out);
            Some(out)
        }
        // The usual 96-bit nonce and full tag only.
        "AES-GCM" if iv.len() == 12 && extra == 128 => {
            let c = <AesGcm<C, aes::cipher::consts::U12> as aes_gcm::KeyInit>::new_from_slice(key)
                .ok()?;
            let nonce = iv.try_into().ok()?;
            let msg = Payload { msg: data, aad };
            if encrypt {
                c.encrypt(nonce, msg).ok()
            } else {
                c.decrypt(nonce, msg).ok()
            }
        }
        _ => None,
    }
}

pub mod pkcs1 {
    //! RSASSA-PKCS1-v1_5, the scheme behind RS256 and friends.
    use super::*;
    use rsa::{
        Pkcs1v15Sign, PrivateKey, PublicKey,
        pkcs8::{DecodePrivateKey, DecodePublicKey},
        traits::PublicKeyParts,
    };

    /// Modulus length in bits, if the key can be read.
    pub fn check(private: bool, der: &[u8]) -> Option<u32> {
        let size = if private {
            PrivateKey::from_pkcs8_der(der).ok()?.size()
        } else {
            PublicKey::from_public_key_der(der).ok()?.size()
        };
        u32::try_from(size * 8).ok()
    }

    fn scheme(hash: &str) -> Option<Pkcs1v15Sign> {
        Some(match hash {
            "SHA-256" => Pkcs1v15Sign::new::<Sha256>(),
            "SHA-384" => Pkcs1v15Sign::new::<Sha384>(),
            "SHA-512" => Pkcs1v15Sign::new::<Sha512>(),
            _ => return None,
        })
    }

    pub fn sign(hash: &str, der: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        PrivateKey::from_pkcs8_der(der)
            .ok()?
            .sign(scheme(hash)?, &digest(hash, data)?)
            .ok()
    }

    pub fn verify(hash: &str, der: &[u8], signature: &[u8], data: &[u8]) -> Option<bool> {
        let key = PublicKey::from_public_key_der(der).ok()?;
        Some(
            key.verify(scheme(hash)?, &digest(hash, data)?, signature)
                .is_ok(),
        )
    }
}
