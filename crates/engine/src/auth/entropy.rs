//! Time and random values for signatures, replaceable in tests.

use super::AuthError;

pub trait Entropy {
    /// Fills `out` with unpredictable bytes.
    fn fill(&mut self, out: &mut [u8]) -> Result<(), AuthError>;
}

/// Random bytes from the operating system.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemEntropy;

impl Entropy for SystemEntropy {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), AuthError> {
        getrandom::fill(out)
            .map_err(|_| AuthError::invalid("The system could not provide random bytes."))
    }
}

pub struct AuthEnv<'a> {
    /// Milliseconds since 1970.
    pub now_ms: i64,
    pub entropy: &'a mut dyn Entropy,
}

impl AuthEnv<'_> {
    pub(super) fn now_seconds(&self) -> i64 {
        self.now_ms.div_euclid(1000)
    }

    pub(super) fn random_text(&mut self, alphabet: &[u8], len: usize) -> Result<String, AuthError> {
        random_text(self.entropy, alphabet, len)
    }

    pub(super) fn uuid_v4(&mut self) -> Result<String, AuthError> {
        let mut bytes = [0; 16];
        self.entropy.fill(&mut bytes)?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let parts = [
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..],
        ];
        Ok(parts.join("-"))
    }
}

pub(super) const ALPHANUMERIC: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// Picks each character with 32 random bits, so the alphabet is used evenly.
pub(super) fn random_text(
    entropy: &mut dyn Entropy,
    alphabet: &[u8],
    len: usize,
) -> Result<String, AuthError> {
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let mut bytes = [0; 4];
        entropy.fill(&mut bytes)?;
        let index = (u64::from(u32::from_le_bytes(bytes)) * alphabet.len() as u64) >> 32;
        out.extend(alphabet.get(index as usize).map(|&b| char::from(b)));
    }
    Ok(out)
}
