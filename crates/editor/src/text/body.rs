//! One body and the texts that show it: as received, formatted, as a hex dump
//! or as Base64. The body itself is kept once, in memory or in a file.

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use api_formats::detect::{self, BodyFormat, ImageKind, SNIFF_LEN, TextEncoding};
use api_formats::pretty::{self, FormatOptions, Language};

use super::document::Document;
use super::index::IndexBuilder;
use super::sink::Sink;
use super::source::Source;
use super::{Cancel, JobError};

/// Bytes decoded for the first frame when the body is not UTF-8.
const PREVIEW: u64 = 256 * 1024;

/// The bytes of a response or request body, with what its start says about it.
#[derive(Debug, Clone)]
pub struct Body {
    source: Source,
    /// The format to select first.
    pub format: BodyFormat,
    /// Set when the body can be shown as an image.
    pub image: Option<ImageKind>,
    pub encoding: TextEncoding,
    /// The body as UTF-8, made once when the body is in another encoding.
    text: Arc<OnceLock<Source>>,
}

impl Body {
    /// Reads the first bytes to choose the format and the text encoding.
    /// `content_type` is the value of the Content-Type header.
    pub fn new(source: Source, content_type: Option<&str>) -> Self {
        let head = source.read(0..SNIFF_LEN as u64).unwrap_or_default();
        let detected = detect::detect(content_type, &head);
        Self {
            source,
            format: detected.format,
            image: detected.image,
            encoding: detected.encoding,
            text: Arc::default(),
        }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn len(&self) -> u64 {
        self.source.len()
    }

    pub fn is_empty(&self) -> bool {
        self.source.is_empty()
    }

    fn is_plain_utf8(&self) -> bool {
        self.encoding.is_utf8() && self.encoding.bom_len() == 0
    }

    /// The body as UTF-8 text without a byte order mark. UTF-8 is not copied.
    pub fn text(&self, options: &ViewOptions, cancel: &Cancel) -> Result<Source, JobError> {
        if self.is_plain_utf8() {
            return Ok(self.source.clone());
        }
        if let Some(text) = self.text.get() {
            return Ok(text.clone());
        }
        let mut sink = Sink::new(options.memory_limit, &options.temp_dir);
        let cancelled = || cancel.is_cancelled();
        self.encoding
            .transcode(self.source.reader(0), &mut sink, &cancelled)?;
        let text = sink.finish()?;
        Ok(self.text.get_or_init(|| text).clone())
    }
}

/// Where and how large the texts made from a body may be.
#[derive(Debug, Clone)]
pub struct ViewOptions {
    /// A folder that only this user can read. It must exist. Texts above
    /// `memory_limit` are written there and removed when they are dropped.
    pub temp_dir: PathBuf,
    /// Texts up to this size stay in memory.
    pub memory_limit: usize,
    /// Spaces for each level of the formatted text.
    pub indent: usize,
    /// Give up formatting when the result passes this size.
    pub max_output: u64,
}

impl ViewOptions {
    pub fn new(temp_dir: PathBuf) -> Self {
        let defaults = FormatOptions::default();
        Self {
            temp_dir,
            memory_limit: 5 * 1024 * 1024,
            indent: defaults.indent,
            max_output: defaults.max_output,
        }
    }
}

/// Result of [`open`].
#[derive(Debug)]
pub struct Opened {
    pub document: Document,
    /// Why the text is shown as received although a formatted view was asked
    /// for: it is not valid, the result would be too large, or it could not be
    /// written to the temporary folder.
    pub not_formatted: Option<JobError>,
}

/// The first frame of a view, fast enough for the UI thread: the start of the
/// text as it is, or the whole dump. [`open`] gives the complete view.
pub fn preview(body: &Body, format: BodyFormat) -> Document {
    match format {
        BodyFormat::Hex => return Document::hex(body.source.clone()),
        BodyFormat::Base64 => return Document::base64(body.source.clone()),
        _ => {}
    }
    if body.is_plain_utf8() {
        return Document::preview(body.source.clone(), format.language());
    }
    if let Some(text) = body.text.get() {
        return Document::preview(text.clone(), format.language());
    }
    let head = body.source.read(0..PREVIEW).unwrap_or_default();
    let text = Source::from_bytes(body.encoding.decode(&head).as_bytes());
    Document::preview(text, format.language())
}

/// Builds the complete view of a body. Run this on a worker thread.
///
/// JSON, XML and HTML are formatted; JSON and XML get folds. When that fails
/// because the text is not valid, the text is shown as received, with
/// colours, and the reason is returned next to it.
pub fn open(
    body: &Body,
    format: BodyFormat,
    options: &ViewOptions,
    cancel: &Cancel,
) -> Result<Opened, JobError> {
    let plain = |document| Opened {
        document,
        not_formatted: None,
    };
    let language = match format {
        BodyFormat::Hex => return Ok(plain(Document::hex(body.source.clone()))),
        BodyFormat::Base64 => return Ok(plain(Document::base64(body.source.clone()))),
        BodyFormat::Raw => None,
        BodyFormat::Json => Some(Language::Json),
        BodyFormat::Xml => Some(Language::Xml),
        BodyFormat::Html => Some(Language::Html),
        BodyFormat::JavaScript => Some(Language::JavaScript),
    };
    let text = body.text(options, cancel)?;
    let not_formatted = match language {
        // JavaScript is only coloured.
        None | Some(Language::JavaScript) => None,
        Some(language) => match format_text(&text, language, options, cancel) {
            Ok(document) => return Ok(plain(document)),
            Err(JobError::Cancelled) => return Err(JobError::Cancelled),
            // Also when there is no room for the formatted text. If the body
            // itself cannot be read, opening it fails below.
            Err(error) => Some(error),
        },
    };
    Ok(Opened {
        document: Document::open(text, language, cancel)?,
        not_formatted,
    })
}

/// Pretty-prints `text` into a new document, with its index and folds.
pub fn format_text(
    text: &Source,
    language: Language,
    options: &ViewOptions,
    cancel: &Cancel,
) -> Result<Document, JobError> {
    let mut out = Indexed {
        sink: Sink::new(options.memory_limit, &options.temp_dir),
        index: IndexBuilder::new(Some(language)),
    };
    let format = FormatOptions {
        indent: options.indent,
        folds: true,
        max_output: options.max_output,
    };
    let cancelled = || cancel.is_cancelled();
    let formatted = if language == Language::Json {
        pretty::format_json_stream(text.reader(0), &mut out, &format, &cancelled)?
    } else {
        // These formatters need the whole text in one block.
        let mut whole = Vec::new();
        text.with(0..text.len(), &mut whole, |bytes| {
            pretty::format(language, bytes, &mut out, &format, &cancelled)
        })??
    };
    Ok(Document::with_index(
        out.sink.finish()?,
        out.index.finish(),
        Some(language),
        formatted.folds,
    ))
}

/// Builds the line index while the text is written.
struct Indexed {
    sink: Sink,
    index: IndexBuilder,
}

impl Write for Indexed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.sink.write_all(bytes)?;
        self.index.feed(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn options() -> ViewOptions {
        ViewOptions {
            indent: 2,
            ..ViewOptions::new(std::env::temp_dir())
        }
    }

    fn body(bytes: &[u8], content_type: &str) -> Body {
        Body::new(Source::from_bytes(bytes), Some(content_type))
    }

    fn all(document: &Document) -> String {
        document.text(0..document.len())
    }

    #[test]
    fn text_that_is_not_valid_is_shown_as_received_with_the_reason() {
        let broken = body(b"{\"a\": [1, 2,\n \"b\": }", "application/json");
        assert_eq!(broken.format, BodyFormat::Json);
        let opened = open(&broken, BodyFormat::Json, &options(), &Cancel::new()).unwrap();
        assert_eq!(all(&opened.document), "{\"a\": [1, 2,\n \"b\": }");
        assert!(matches!(opened.not_formatted, Some(JobError::Syntax(_))));
        let reason = opened
            .not_formatted
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(reason.contains("line 2"), "{reason}");
        // Still coloured as JSON.
        assert_eq!(opened.document.language(), Some(Language::Json));
        assert!(!opened.document.has_folds());
    }

    #[test]
    fn a_result_that_would_be_too_large_is_not_made() {
        let deep = body(b"[[[[[[[[[[1,2,3]]]]]]]]]]", "application/json");
        let small = ViewOptions {
            max_output: 30,
            ..options()
        };
        let opened = open(&deep, BodyFormat::Json, &small, &Cancel::new()).unwrap();
        assert!(matches!(opened.not_formatted, Some(JobError::TooLarge)));
        assert_eq!(all(&opened.document), "[[[[[[[[[[1,2,3]]]]]]]]]]");
    }

    #[test]
    fn a_cancelled_job_gives_nothing() {
        let cancel = Cancel::new();
        cancel.cancel();
        let json = body(b"{\"a\":1}", "application/json");
        for format in [BodyFormat::Json, BodyFormat::Raw] {
            let result = open(&json, format, &options(), &cancel);
            assert!(matches!(result, Err(JobError::Cancelled)), "{format:?}");
        }
    }

    #[test]
    fn html_is_formatted_and_scripts_are_only_coloured() {
        let html = body(
            b"<html><body><ul><li>a</li><li>b</li></ul></body></html>",
            "text/html",
        );
        assert_eq!(html.format, BodyFormat::Html);
        let opened = open(&html, BodyFormat::Html, &options(), &Cancel::new()).unwrap();
        let text = all(&opened.document);
        assert!(text.contains("\n    <ul>\n      <li>a</li>\n"), "{text}");
        // The formatter gives folds for JSON and XML only.
        assert!(!opened.document.has_folds());
        assert!(opened.not_formatted.is_none());

        let script = body(b"function f(){return 1}", "application/javascript");
        assert_eq!(script.format, BodyFormat::JavaScript);
        let opened = open(&script, script.format, &options(), &Cancel::new()).unwrap();
        assert_eq!(all(&opened.document), "function f(){return 1}");
        assert_eq!(opened.document.language(), Some(Language::JavaScript));
        assert!(opened.not_formatted.is_none());
    }

    #[test]
    fn a_byte_order_mark_is_not_part_of_the_text() {
        let marked = body(b"\xef\xbb\xbf{\"a\":1}", "application/json");
        let opened = open(&marked, BodyFormat::Json, &options(), &Cancel::new()).unwrap();
        assert_eq!(all(&opened.document), "{\n  \"a\": 1\n}");
        assert!(opened.not_formatted.is_none());
        let raw = open(&marked, BodyFormat::Raw, &options(), &Cancel::new()).unwrap();
        assert_eq!(all(&raw.document), "{\"a\":1}");
        // The dump shows the body as it came.
        let hex = open(&marked, BodyFormat::Hex, &options(), &Cancel::new()).unwrap();
        assert!(all(&hex.document).starts_with("00000000  ef bb bf 7b"));
        // The preview is decoded too.
        assert_eq!(all(&preview(&marked, BodyFormat::Raw)), "{\"a\":1}");
    }

    #[test]
    fn decoding_happens_once_for_all_views() {
        let latin = body(b"caf\xe9 \xfcber", "text/plain; charset=iso-8859-1");
        let first = latin.text(&options(), &Cancel::new()).unwrap();
        let second = latin.clone().text(&options(), &Cancel::new()).unwrap();
        assert_eq!(
            first.read(0..100).unwrap(),
            "caf\u{e9} \u{fc}ber".as_bytes()
        );
        let (Source::Memory(a), Source::Memory(b)) = (&first, &second) else {
            panic!("small texts stay in memory");
        };
        assert!(
            Arc::ptr_eq(a, b),
            "the clone of the body shares the decoded text"
        );
        // Plain UTF-8 is not copied at all.
        let plain = Body::new(Source::from_shared(b"plain".to_vec()), None);
        assert!(matches!(
            plain.text(&options(), &Cancel::new()).unwrap(),
            Source::Shared(_)
        ));
    }

    #[test]
    fn debug_output_shows_no_content() {
        let secret = body(b"{\"token\":\"hunter2\"}", "application/json");
        let shown = format!("{secret:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("token"),
            "{shown}"
        );
    }
}
