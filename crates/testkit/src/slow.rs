//! Servers that are slow, impatient or broken.

use std::time::Duration;

use tokio::io::AsyncWriteExt;

use crate::Server;
use crate::recorder::read_request;

/// Bytes that are different at every place, so a lost or repeated part is seen.
pub fn pattern(len: usize) -> Vec<u8> {
    let mut data: Vec<u8> = (0..len.div_ceil(4) as u32)
        .flat_map(u32::to_le_bytes)
        .collect();
    data.truncate(len);
    data
}

/// Answers every connection with `200 OK` and [`pattern`] of `len` bytes. Resets the connection
/// when the client does not read for `patience`.
pub async fn impatient(len: usize, patience: Duration) -> Server {
    Server::start(move |mut io| async move {
        let mut buf = Vec::new();
        read_request(&mut io, &mut buf).await;
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n\r\n");
        let _ = io.write_all(head.as_bytes()).await;
        for piece in pattern(len).chunks(100_000) {
            if tokio::time::timeout(patience, io.write_all(piece))
                .await
                .is_err()
            {
                let _ = io.set_zero_linger();
                return;
            }
        }
    })
    .await
}

/// Sends `head`, then one of `pieces` after each `pause`, then closes.
pub async fn drip(head: &str, pieces: Vec<Vec<u8>>, pause: Duration) -> Server {
    let head = head.to_string();
    Server::start(move |mut io| {
        let (head, pieces) = (head.clone(), pieces.clone());
        async move {
            let mut buf = Vec::new();
            read_request(&mut io, &mut buf).await;
            if io.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            for piece in pieces {
                tokio::time::sleep(pause).await;
                if io.write_all(&piece).await.is_err() {
                    return;
                }
            }
            let _ = io.shutdown().await;
        }
    })
    .await
}

/// Reads the request, then resets the connection without an answer.
pub async fn reset() -> Server {
    Server::start(|mut io| async move {
        let mut buf = Vec::new();
        read_request(&mut io, &mut buf).await;
        let _ = io.set_zero_linger();
    })
    .await
}

/// Accepts connections and never answers.
pub async fn silent() -> Server {
    Server::start(|io| async move {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        drop(io);
    })
    .await
}
