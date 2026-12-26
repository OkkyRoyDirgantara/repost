//! NTLM over HTTP: the negotiate (1) and authenticate (3) messages of MS-NLMP, as in Postman.
//!
//! NTLM signs in a connection, not a request, so all steps must use the same connection. The
//! caller takes care of that.

use des::Des;
use des::cipher::{Array, BlockCipherEncrypt, KeyInit};
use md4::Md4;
use sha2::digest::Digest;

use super::body::{HashAlg, base64_text, hmac_md5};
use super::challenge::{Challenge, response_challenges};
use super::{AuthError, AuthOutput, AuthParams, Entropy, NextStep, header_values, js};

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";
/// Version 5.1.2600, NTLM revision 15.
const VERSION: [u8; 8] = [5, 1, 0x28, 0x0a, 0, 0, 0, 15];

const UNICODE: u32 = 0x0000_0001;
const OEM: u32 = 0x0000_0002;
const REQUEST_TARGET: u32 = 0x0000_0004;
const NTLM: u32 = 0x0000_0200;
const OEM_DOMAIN_SUPPLIED: u32 = 0x0000_1000;
const OEM_WORKSTATION_SUPPLIED: u32 = 0x0000_2000;
const ALWAYS_SIGN: u32 = 0x0000_8000;
const EXTENDED_SECURITY: u32 = 0x0008_0000;
const TARGET_INFO: u32 = 0x0080_0000;
const VERSION_SUPPLIED: u32 = 0x0200_0000;
const KEY_128: u32 = 0x2000_0000;
const KEY_56: u32 = 0x8000_0000;
const COMMON_FLAGS: u32 =
    REQUEST_TARGET | NTLM | ALWAYS_SIGN | EXTENDED_SECURITY | VERSION_SUPPLIED | KEY_128 | KEY_56;

/// Who signs in.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub domain: String,
    pub workstation: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account").finish_non_exhaustive()
    }
}

impl Account {
    /// Without a domain, the username may be `DOMAIN\user` or `user@domain`.
    pub fn from_params(params: &AuthParams) -> Self {
        let text = |key| params.set_text(key).unwrap_or_default().into_owned();
        let mut account = Self {
            domain: text("domain"),
            workstation: text("workstation"),
            username: text("username"),
            password: text("password"),
        };
        if account.domain.is_empty()
            && let Some((domain, username)) = split_username(&account.username)
        {
            (account.domain, account.username) = (domain, username);
        }
        account
    }
}

fn split_username(username: &str) -> Option<(String, String)> {
    let (separator, other) = if username.contains('\\') {
        ('\\', '@')
    } else {
        ('@', '\\')
    };
    let (first, second) = username.split_once(separator)?;
    if first.is_empty()
        || second.is_empty()
        || second.contains(separator)
        || username.contains(other)
    {
        return None;
    }
    let (domain, user) = if separator == '\\' {
        (first, second)
    } else {
        (second, first)
    };
    Some((domain.to_owned(), user.to_owned()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Start,
    Negotiated,
    Authenticated,
}

/// The state of one login. Use one for each request and its repetitions.
#[derive(Clone, Default)]
pub struct Handshake {
    state: State,
    header: Option<String>,
}

impl std::fmt::Debug for Handshake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handshake")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Handshake {
    /// The `Authorization` header for the next attempt. The first attempt has none.
    pub fn sign(&self) -> AuthOutput {
        match &self.header {
            Some(value) => AuthOutput::header("Authorization", value.clone()),
            None => AuthOutput {
                drop_headers: vec!["Authorization".to_owned()],
                ..AuthOutput::default()
            },
        }
    }

    /// Looks at the response to the last attempt and prepares the next one.
    pub fn on_response(
        &mut self,
        params: &AuthParams,
        status: u16,
        headers: &[(String, String)],
        now_ms: i64,
        entropy: &mut dyn Entropy,
    ) -> Result<NextStep, AuthError> {
        let state = std::mem::take(self).state;
        let refused = status == 401 || status == 403;
        if params.is_set("disableRetryRequest") || !refused || state == State::Authenticated {
            return Ok(NextStep::Done);
        }
        let challenges = response_challenges(headers);
        let mut offers = challenges.iter().filter(|c| c.is("NTLM"));
        let account = Account::from_params(params);
        if state == State::Start {
            // Only this spelling, as in Postman: real Negotiate servers want Kerberos.
            let negotiate = header_values(headers, "www-authenticate").any(|v| v == "negotiate");
            if offers.next().is_none() && !negotiate {
                return Ok(NextStep::Done);
            }
            self.header = Some(negotiate_message(&account.domain, &account.workstation)?);
            self.state = State::Negotiated;
            return Ok(NextStep::Retry);
        }
        let token = offers
            .find_map(|c: &Challenge| c.token.as_deref())
            .ok_or_else(|| {
                AuthError::invalid("NTLM: the server did not answer the first message.")
            })?;
        let challenge = ServerChallenge::parse(token)?;
        self.header = Some(authenticate_message(&challenge, &account, now_ms, entropy)?);
        self.state = State::Authenticated;
        Ok(NextStep::Retry)
    }
}

fn too_long() -> AuthError {
    AuthError::invalid("NTLM: the username, domain or workstation is too long.")
}

/// Length, maximum length and offset of a field, as every NTLM message stores them.
fn push_field(message: &mut Vec<u8>, len: usize, offset: usize) -> Result<(), AuthError> {
    let len = u16::try_from(len).map_err(|_| too_long())?;
    let offset = u32::try_from(offset).map_err(|_| too_long())?;
    message.extend(len.to_le_bytes());
    message.extend(len.to_le_bytes());
    message.extend(offset.to_le_bytes());
    Ok(())
}

/// Message 1 as the value of an `Authorization` header.
pub fn negotiate_message(domain: &str, workstation: &str) -> Result<String, AuthError> {
    const HEADER_LEN: usize = 40;
    let domain = js::escape(&domain.to_uppercase());
    let workstation = js::escape(&workstation.to_uppercase());
    let mut flags = COMMON_FLAGS | UNICODE | OEM | OEM_WORKSTATION_SUPPLIED;
    if !domain.is_empty() {
        flags |= OEM_DOMAIN_SUPPLIED;
    }
    let mut message = SIGNATURE.to_vec();
    message.extend(1u32.to_le_bytes());
    message.extend(flags.to_le_bytes());
    push_field(&mut message, domain.len(), HEADER_LEN + workstation.len())?;
    push_field(&mut message, workstation.len(), HEADER_LEN)?;
    message.extend(VERSION);
    message.extend(workstation.as_bytes());
    message.extend(domain.as_bytes());
    Ok(format!("NTLM {}", base64_text(&message)))
}

/// Message 2, sent by the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerChallenge {
    flags: u32,
    nonce: [u8; 8],
    target_info: Option<Vec<u8>>,
}

impl ServerChallenge {
    /// Reads the base64 text after `NTLM ` in a `WWW-Authenticate` header.
    pub fn parse(token: &str) -> Result<Self, AuthError> {
        let message = js::decode_base64(token);
        Self::read(&message).ok_or_else(|| {
            AuthError::invalid("NTLM: the server sent a challenge that could not be read.")
        })
    }

    fn read(message: &[u8]) -> Option<Self> {
        if message.get(8..10)? != [2, 0] {
            return None;
        }
        let flags = u32::from_le_bytes(array(message, 20)?);
        let target_info = if flags & TARGET_INFO == 0 {
            None
        } else {
            let len = usize::from(u16::from_le_bytes(array(message, 40)?));
            let start = u32::from_le_bytes(array(message, 44)?) as usize;
            let end = start.checked_add(len)?.min(message.len());
            Some(message.get(start.min(end)..end)?.to_vec())
        };
        Some(Self {
            flags,
            nonce: array(message, 24)?,
            target_info,
        })
    }
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

/// Message 3 as the value of an `Authorization` header.
pub fn authenticate_message(
    challenge: &ServerChallenge,
    account: &Account,
    now_ms: i64,
    entropy: &mut dyn Entropy,
) -> Result<String, AuthError> {
    const HEADER_LEN: usize = 72;
    let is_unicode = challenge.flags & UNICODE != 0;
    let domain = js::escape(&account.domain.to_uppercase());
    let workstation = js::escape(&account.workstation.to_uppercase());
    let encode = |text: &str| {
        if is_unicode {
            utf16(text)
        } else {
            low_bytes(text)
        }
    };
    let fields = [
        encode(&domain),
        encode(&account.username),
        encode(&workstation),
    ];

    let nt_hash = Md4::digest(utf16(&account.password));
    let (lm, nt) = if challenge.flags & EXTENDED_SECURITY == 0 {
        let lm_hash = lm_hash(&account.password);
        (
            des_response(&lm_hash, &challenge.nonce),
            des_response(&nt_hash, &challenge.nonce),
        )
    } else {
        let mut client = [0; 8];
        entropy.fill(&mut client)?;
        let nonces = [challenge.nonce, client].concat();
        match &challenge.target_info {
            Some(target_info) => {
                let owner = utf16(&(account.username.to_uppercase() + &domain));
                let key = hmac_md5(&nt_hash, &owner);
                let lm = [hmac_md5(&key, &nonces), client.to_vec()].concat();
                let mut blob = vec![1, 1, 0, 0, 0, 0, 0, 0];
                blob.extend(file_time(now_ms).to_le_bytes());
                blob.extend(client);
                blob.extend([0; 4]);
                blob.extend(target_info);
                blob.extend([0; 4]);
                let proof = hmac_md5(&key, &[&challenge.nonce, blob.as_slice()].concat());
                (lm, [proof, blob].concat())
            }
            None => {
                let session = HashAlg::Md5.hash(&nonces);
                let nt = des_response(&nt_hash, array(&session, 0).as_ref().unwrap_or(&client));
                ([client.as_slice(), &[0; 16]].concat(), nt)
            }
        }
    };

    let [domain, username, workstation] = &fields;
    let username_at = HEADER_LEN + domain.len();
    let workstation_at = username_at + username.len();
    let lm_at = workstation_at + workstation.len();
    let nt_at = lm_at + lm.len();
    let mut message = SIGNATURE.to_vec();
    message.extend(3u32.to_le_bytes());
    push_field(&mut message, lm.len(), lm_at)?;
    push_field(&mut message, nt.len(), nt_at)?;
    push_field(&mut message, domain.len(), HEADER_LEN)?;
    push_field(&mut message, username.len(), username_at)?;
    push_field(&mut message, workstation.len(), workstation_at)?;
    push_field(&mut message, 0, nt_at + nt.len())?;
    let flags = COMMON_FLAGS | TARGET_INFO | if is_unicode { UNICODE } else { 0 };
    message.extend(flags.to_le_bytes());
    message.extend(VERSION);
    for part in fields.iter().chain([&lm, &nt]) {
        message.extend(part);
    }
    Ok(format!("NTLM {}", base64_text(&message)))
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// `Buffer.from(text, 'ascii')`
fn low_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .map(|unit| unit.to_le_bytes()[0])
        .collect()
}

/// 100-nanosecond steps since 1601.
fn file_time(now_ms: i64) -> u64 {
    const MS_1601_TO_1970: u64 = 11_644_473_600_000;
    MS_1601_TO_1970
        .saturating_add_signed(now_ms)
        .wrapping_mul(10_000)
}

/// Encrypts one block with DES. The 56 key bits are spread over 8 bytes, without parity.
fn des_block(key: &[u8], block: &[u8; 8]) -> [u8; 8] {
    let bits = key
        .iter()
        .take(7)
        .fold(0u64, |bits, &byte| bits << 8 | u64::from(byte));
    let mut spread = [0; 8];
    for (at, byte) in spread.iter_mut().enumerate() {
        *byte = ((bits >> (49 - 7 * at)) as u8) << 1;
    }
    let mut out = Array::from(*block);
    Des::new(&Array::from(spread)).encrypt_block(&mut out);
    out.into()
}

fn lm_hash(password: &str) -> Vec<u8> {
    let mut key = low_bytes(&password.to_uppercase());
    key.resize(14, 0);
    key.chunks(7)
        .flat_map(|part| des_block(part, b"KGS!@#$%"))
        .collect()
}

fn des_response(hash: &[u8], nonce: &[u8; 8]) -> Vec<u8> {
    let mut key = hash.to_vec();
    key.resize(21, 0);
    key.chunks(7)
        .flat_map(|part| des_block(part, nonce))
        .collect()
}
