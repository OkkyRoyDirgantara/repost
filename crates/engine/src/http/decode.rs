//! Content decoding: gzip, deflate, br and zstd.
//!
//! The decoder is pulled: it never makes more output than it is asked for. A small body that
//! grows to gigabytes therefore stops at the limit without using memory.
//!
//! Errors are lenient, as in browsers and Postman: what was decoded before the error is kept.

use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};
use bytes::{Buf, Bytes, BytesMut};
use flate2::{Decompress, FlushDecompress, Status};
use zstd::stream::raw::{Decoder as ZstdDecoder, Operation};

type Brotli = BrotliState<StandardAlloc, StandardAlloc, StandardAlloc>;

enum Engine {
    Gzip(Decompress),
    /// `deflate` can mean zlib or raw deflate. The first byte tells which.
    DeflateUnknown,
    Deflate(Decompress),
    Brotli(Box<Brotli>),
    Zstd {
        decoder: ZstdDecoder<'static>,
        in_frame: bool,
    },
}

pub struct Decoder {
    engine: Engine,
    input: BytesMut,
    /// Nothing more comes out: the stream has ended, or it is broken.
    ended: bool,
    /// The decoder may still hold output although the input is empty.
    more: bool,
    any_input: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Output {
    Data(Bytes),
    NeedInput,
    /// The rest of the input is not part of the body.
    End,
    Broken(String),
}

const WINDOW: usize = 64 * 1024;

/// `None` when the body is not compressed, or the coding is not known.
pub fn for_header(value: &str) -> Option<Decoder> {
    let engine = match value.trim().to_ascii_lowercase().as_str() {
        "gzip" | "x-gzip" => Engine::Gzip(Decompress::new_gzip(15)),
        "deflate" => Engine::DeflateUnknown,
        "br" => Engine::Brotli(Box::new(BrotliState::new(
            StandardAlloc::default(),
            StandardAlloc::default(),
            StandardAlloc::default(),
        ))),
        "zstd" => Engine::Zstd {
            decoder: ZstdDecoder::new().ok()?,
            in_frame: false,
        },
        _ => return None,
    };
    Some(Decoder {
        engine,
        input: BytesMut::new(),
        ended: false,
        more: false,
        any_input: false,
    })
}

impl Decoder {
    pub fn push(&mut self, data: &[u8]) {
        self.any_input |= !data.is_empty();
        if !self.ended {
            self.input.extend_from_slice(data);
        }
    }

    /// True when a complete stream was decoded. False at the end of the body means that the
    /// server cut the stream.
    pub fn complete(&self) -> bool {
        self.ended
            || !self.any_input
            || matches!(
                &self.engine,
                Engine::Zstd {
                    in_frame: false,
                    ..
                }
            ) && self.input.is_empty()
    }

    /// Makes at most `max` bytes.
    pub fn pull(&mut self, max: usize) -> Output {
        if self.ended {
            return Output::End;
        }
        if max == 0 {
            return Output::Data(Bytes::new());
        }
        let mut out = vec![0u8; max.min(WINDOW)];
        loop {
            if self.input.is_empty() && !self.more {
                return Output::NeedInput;
            }
            let step = self.step(&mut out);
            let (read, written, state) = match step {
                Ok(step) => step,
                Err(message) => {
                    self.ended = true;
                    self.input.clear();
                    return Output::Broken(message);
                }
            };
            self.input.advance(read);
            // A full output window can hide more output.
            self.more = written == out.len();
            if state == State::StreamEnd {
                self.more = false;
                if !self.next_member() {
                    self.ended = true;
                    self.input.clear();
                }
            }
            if written > 0 {
                out.truncate(written);
                return Output::Data(out.into());
            }
            if self.ended {
                return Output::End;
            }
            if read == 0 && state == State::Going {
                return Output::NeedInput;
            }
        }
    }

    fn step(&mut self, out: &mut [u8]) -> Result<(usize, usize, State), String> {
        if matches!(self.engine, Engine::DeflateUnknown) {
            let zlib = self.input.first().is_some_and(|b| b & 0x0f == 8);
            self.engine = Engine::Deflate(Decompress::new(zlib));
        }
        match &mut self.engine {
            Engine::Gzip(z) | Engine::Deflate(z) => {
                let (before_in, before_out) = (z.total_in(), z.total_out());
                let status = z.decompress(&self.input, out, FlushDecompress::Sync);
                let read = (z.total_in() - before_in) as usize;
                let written = (z.total_out() - before_out) as usize;
                match status {
                    Ok(Status::StreamEnd) => Ok((read, written, State::StreamEnd)),
                    Ok(_) => Ok((read, written, State::Going)),
                    Err(e) => Err(e.to_string()),
                }
            }
            Engine::DeflateUnknown => Ok((0, 0, State::Going)),
            Engine::Brotli(state) => {
                let (mut left_in, mut at_in) = (self.input.len(), 0);
                let (mut left_out, mut at_out) = (out.len(), 0);
                let mut total = 0;
                let result = BrotliDecompressStream(
                    &mut left_in,
                    &mut at_in,
                    &self.input,
                    &mut left_out,
                    &mut at_out,
                    out,
                    &mut total,
                    state,
                );
                match result {
                    BrotliResult::ResultSuccess => Ok((at_in, at_out, State::StreamEnd)),
                    BrotliResult::ResultFailure => Err("invalid brotli data".to_string()),
                    _ => Ok((at_in, at_out, State::Going)),
                }
            }
            // Between two frames the library would ask for the next header.
            Engine::Zstd {
                in_frame: false, ..
            } if self.input.is_empty() => Ok((0, 0, State::Going)),
            Engine::Zstd { decoder, in_frame } => {
                let status = decoder
                    .run_on_buffers(&self.input, out)
                    .map_err(|e| e.to_string())?;
                *in_frame = status.remaining != 0;
                Ok((status.bytes_read, status.bytes_written, State::Going))
            }
        }
    }

    /// A gzip body can have several members. Other bytes after the end are ignored.
    fn next_member(&mut self) -> bool {
        match &mut self.engine {
            Engine::Gzip(z) if self.input.first() == Some(&0x1f) => {
                *z = Decompress::new_gzip(15);
                true
            }
            _ => false,
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum State {
    Going,
    StreamEnd,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// Feeds `data` in pieces and returns body, completeness and error.
    fn run(coding: &str, data: &[u8], step: usize) -> (Vec<u8>, bool, Option<String>) {
        let mut d = for_header(coding).unwrap();
        let mut out = Vec::new();
        for piece in data.chunks(step) {
            d.push(piece);
            loop {
                match d.pull(1000) {
                    Output::Data(b) => out.extend_from_slice(&b),
                    Output::NeedInput | Output::End => break,
                    Output::Broken(e) => return (out, false, Some(e)),
                }
            }
        }
        (out, d.complete(), None)
    }

    fn sample() -> Vec<u8> {
        (0..200_000u32)
            .flat_map(|i| (i / 7).to_le_bytes())
            .collect()
    }

    #[test]
    fn all_codings_in_pieces() {
        let data = sample();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        zlib.write_all(&data).unwrap();
        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        raw.write_all(&data).unwrap();
        let zstd = zstd::encode_all(&data[..], 3).unwrap();
        for (coding, body) in [
            ("gzip", gzip(&data)),
            (" X-GZIP", gzip(&data)),
            ("deflate", zlib.finish().unwrap()),
            ("deflate", raw.finish().unwrap()),
            ("zstd", zstd),
        ] {
            for step in [1, 7, 4096, usize::MAX] {
                let (out, complete, err) = run(coding, &body, step);
                assert_eq!(err, None);
                assert!(out == data && complete, "{coding} {step}");
            }
        }
    }

    #[test]
    fn members_garbage_and_cuts() {
        let two = [gzip(b"one"), gzip(b"two")].concat();
        assert_eq!(run("gzip", &two, 5).0, b"onetwo");
        let garbage = [gzip(b"one"), b"\0\0junk".to_vec()].concat();
        assert_eq!(run("gzip", &garbage, 5), (b"one".to_vec(), true, None));
        let data = sample();
        let full = gzip(&data);
        let (out, complete, err) = run("gzip", &full[..full.len() / 2], 100);
        assert!(!out.is_empty() && data.starts_with(&out) && !complete && err.is_none());
        assert!(run("gzip", b"plain text", 100).2.is_some());
        assert_eq!(run("gzip", b"", 1), (vec![], true, None));
        // Cut after the header, so there is no output at all.
        assert_eq!(run("gzip", &full[..10], 1), (vec![], false, None));
    }

    #[test]
    fn bomb_uses_no_memory() {
        let bomb = gzip(&vec![0u8; 50 << 20]);
        let mut d = for_header("gzip").unwrap();
        d.push(&bomb);
        let mut total = 0;
        while total < 1 << 20 {
            match d.pull(WINDOW) {
                Output::Data(b) => {
                    assert!(b.len() <= WINDOW);
                    total += b.len();
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(d.input.len() <= bomb.len());
    }
}
