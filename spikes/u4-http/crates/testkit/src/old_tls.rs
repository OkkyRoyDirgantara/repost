//! A TLS 1.2 server without RFC 5746 (secure renegotiation). Current TLS libraries can't be
//! told to leave this out, so the handshake is written by hand here. Only for tests: one
//! cipher (TLS_RSA_WITH_AES_128_GCM_SHA256), one request for each connection.

use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::rsa::Padding;
use openssl::sign::Signer;
use openssl::symm::{Cipher, decrypt_aead, encrypt_aead};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Server;
use crate::certs::Certs;

fn hmac(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let key = PKey::hmac(key).expect("key");
    let mut signer = Signer::new(MessageDigest::sha256(), &key).expect("signer");
    for part in parts {
        signer.update(part).expect("update");
    }
    signer.sign_to_vec().expect("sign")
}

fn prf(secret: &[u8], label: &[u8], seed: &[u8], len: usize) -> Vec<u8> {
    let mut a = hmac(secret, &[label, seed]);
    let mut out = Vec::new();
    while out.len() < len {
        out.extend(hmac(secret, &[&a, label, seed]));
        a = hmac(secret, &[&a]);
    }
    out.truncate(len);
    out
}

async fn record(io: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    io.read_exact(&mut head).await?;
    let mut data = vec![0u8; usize::from(u16::from_be_bytes([head[3], head[4]]))];
    io.read_exact(&mut data).await?;
    Ok((head[0], data))
}

fn wrap(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 3, 3];
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
    out
}

fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend(&(body.len() as u32).to_be_bytes()[1..]);
    out.extend(body);
    out
}

struct Side {
    key: Vec<u8>,
    salt: Vec<u8>,
    sequence: u64,
}

impl Side {
    fn seal(&mut self, kind: u8, data: &[u8]) -> Vec<u8> {
        let explicit = self.sequence.to_be_bytes();
        let nonce = [&self.salt[..], &explicit].concat();
        let aad = self.aad(kind, data.len());
        let mut tag = [0u8; 16];
        let sealed = encrypt_aead(
            Cipher::aes_128_gcm(),
            &self.key,
            Some(&nonce),
            &aad,
            data,
            &mut tag,
        );
        self.sequence += 1;
        wrap(
            kind,
            &[&explicit[..], &sealed.expect("seal"), &tag].concat(),
        )
    }

    fn open(&mut self, kind: u8, data: &[u8]) -> Option<Vec<u8>> {
        let nonce = [&self.salt[..], data.get(..8)?].concat();
        let (body, tag) = data
            .get(8..)?
            .split_at_checked(data.len().checked_sub(24)?)?;
        let aad = self.aad(kind, body.len());
        self.sequence += 1;
        decrypt_aead(
            Cipher::aes_128_gcm(),
            &self.key,
            Some(&nonce),
            &aad,
            body,
            tag,
        )
        .ok()
    }

    fn aad(&self, kind: u8, len: usize) -> Vec<u8> {
        let mut aad = self.sequence.to_be_bytes().to_vec();
        aad.extend([kind, 3, 3]);
        aad.extend((len as u16).to_be_bytes());
        aad
    }
}

pub async fn start(certs: &Certs) -> Server {
    let der = certs.server.certificate.to_der().expect("der");
    let key = certs.server.key.clone();
    Server::start(move |stream| {
        let (der, key) = (der.clone(), key.clone());
        async move {
            let _ = serve(stream, &der, &key).await;
        }
    })
    .await
}

async fn serve(
    mut io: TcpStream,
    der: &[u8],
    key: &PKey<openssl::pkey::Private>,
) -> std::io::Result<()> {
    let broken = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let (_, hello) = record(&mut io).await?;
    let client_random = hello.get(6..38).ok_or_else(broken)?.to_vec();
    let mut transcript = hello;

    let mut server_hello = vec![3, 3];
    server_hello.extend([7u8; 32]);
    // Empty session id, the cipher, no compression, and no extensions at all.
    server_hello.extend([0, 0x00, 0x9c, 0]);
    let mut list = ((der.len() + 3) as u32).to_be_bytes()[1..].to_vec();
    list.extend(&(der.len() as u32).to_be_bytes()[1..]);
    list.extend(der);
    let flight = [
        message(2, &server_hello),
        message(11, &list),
        message(14, &[]),
    ]
    .concat();
    io.write_all(&wrap(22, &flight)).await?;
    transcript.extend(&flight);

    let (kind, exchange) = record(&mut io).await?;
    if kind != 22 || exchange.first() != Some(&16) {
        return Err(broken());
    }
    let encrypted = exchange.get(6..).ok_or_else(broken)?;
    let rsa = key.rsa().map_err(|_| broken())?;
    let mut premaster = vec![0u8; rsa.size() as usize];
    let n = rsa
        .private_decrypt(encrypted, &mut premaster, Padding::PKCS1)
        .map_err(|_| broken())?;
    premaster.truncate(n);
    transcript.extend(&exchange);
    let server_random = [7u8; 32];
    let master = prf(
        &premaster,
        b"master secret",
        &[&client_random[..], &server_random].concat(),
        48,
    );
    let block = prf(
        &master,
        b"key expansion",
        &[&server_random[..], &client_random].concat(),
        40,
    );
    let side = |key: usize, salt: usize| Side {
        key: block[key..key + 16].to_vec(),
        salt: block[salt..salt + 4].to_vec(),
        sequence: 0,
    };
    let (mut client, mut server) = (side(0, 32), side(16, 36));

    let _change = record(&mut io).await?;
    let (_, finished) = record(&mut io).await?;
    let finished = client.open(22, &finished).ok_or_else(broken)?;
    transcript.extend(&finished);
    let digest = openssl::sha::sha256(&transcript);
    let verify = prf(&master, b"server finished", &digest, 12);
    let mut out = wrap(20, &[1]);
    out.extend(server.seal(22, &message(20, &verify)));
    io.write_all(&out).await?;

    let (_, request) = record(&mut io).await?;
    client.open(23, &request).ok_or_else(broken)?;
    let mut out = server.seal(
        23,
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nold",
    );
    out.extend(server.seal(21, &[1, 0]));
    io.write_all(&out).await?;
    let _ = io.shutdown().await;
    Ok(())
}
