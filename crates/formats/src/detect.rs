//! Finds the format of a response body from its Content-Type, then from its bytes (FR-RES-02).

use std::borrow::Cow;
use std::io::{self, Read, Write};

use encoding_rs::{BIG5, CoderResult, EUC_KR, Encoding, GBK, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE};

use crate::pretty::{self, Cancel, FormatError, Language};

/// How many bytes from the start of the body [`detect`] looks at.
pub const SNIFF_LEN: usize = 4096;

/// The choices of the format picker, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyFormat {
    Json,
    Xml,
    Html,
    JavaScript,
    Raw,
    Hex,
    Base64,
}

impl BodyFormat {
    pub const ALL: [Self; 7] = [
        Self::Json,
        Self::Xml,
        Self::Html,
        Self::JavaScript,
        Self::Raw,
        Self::Hex,
        Self::Base64,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Xml => "XML",
            Self::Html => "HTML",
            Self::JavaScript => "JavaScript",
            Self::Raw => "Raw",
            Self::Hex => "Hex",
            Self::Base64 => "Base64",
        }
    }

    /// The language for pretty-printing and colours. `None` for plain text and the byte views.
    pub fn language(self) -> Option<Language> {
        match self {
            Self::Json => Some(Language::Json),
            Self::Xml => Some(Language::Xml),
            Self::Html => Some(Language::Html),
            Self::JavaScript => Some(Language::JavaScript),
            Self::Raw | Self::Hex | Self::Base64 => None,
        }
    }
}

/// Images that the response panel can show (FR-RES-03).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    WebP,
    Svg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detected {
    /// The format to select first.
    pub format: BodyFormat,
    /// Set when Preview can show the body as an image.
    pub image: Option<ImageKind>,
    pub encoding: TextEncoding,
}

/// Chooses the first format, the image kind and the text encoding of a body. `head` is the start
/// of the body, [`SNIFF_LEN`] bytes or the whole body when that is shorter.
pub fn detect(content_type: Option<&str>, head: &[u8]) -> Detected {
    let head = head.get(..SNIFF_LEN).unwrap_or(head);
    let encoding = TextEncoding::choose(content_type, head);
    let claim = content_type.map_or(Claim::Unknown, claim_of);
    // Zero bytes are never text here. This also catches Office files, whose type contains "xml".
    let has_zero = !encoding.is_utf16() && memchr::memchr(0, head).is_some();

    let (format, image) = match claim {
        Claim::Text(format) if !has_zero => {
            let is_svg = format == BodyFormat::Xml
                && sniff_text(&encoding.decode(head)).1 == Some(ImageKind::Svg);
            (format, is_svg.then_some(ImageKind::Svg))
        }
        Claim::Svg if !has_zero => (BodyFormat::Xml, Some(ImageKind::Svg)),
        _ => sniff(head, encoding),
    };
    Detected {
        format,
        image,
        encoding,
    }
}

enum Claim {
    Text(BodyFormat),
    Svg,
    /// No usable type: the bytes decide.
    Unknown,
}

/// Follows `mime-format` 2.0.2, which Postman uses. Types that are neither text nor SVG give
/// `Unknown`.
fn claim_of(content_type: &str) -> Claim {
    let mime: String = content_type
        .chars()
        .filter(|c| !c.is_whitespace())
        .take_while(|c| *c != ';')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let base = mime.split('/').next().unwrap_or_default();

    match mime.as_str() {
        "application/x-www-form-urlencoded" | "text/css" | "application/jwt" => {
            return Claim::Text(BodyFormat::Raw);
        }
        "image/svg+xml" => return Claim::Svg,
        _ => {}
    }
    if mime.ends_with("+xml") {
        return Claim::Text(BodyFormat::Xml);
    }
    if mime.ends_with("+json") {
        return Claim::Text(BodyFormat::Json);
    }
    if ["audio", "video", "image"]
        .iter()
        .any(|kind| base.contains(kind))
    {
        return Claim::Unknown;
    }
    // The leftmost word decides, and at one place the longer word goes first.
    let words = [
        ("jsonp", BodyFormat::JavaScript),
        ("json", BodyFormat::Json),
        ("xml", BodyFormat::Xml),
        ("html", BodyFormat::Html),
        ("yaml", BodyFormat::Raw),
        ("vml", BodyFormat::Xml),
        ("webml", BodyFormat::Raw),
        ("script", BodyFormat::JavaScript),
    ];
    let mut best: Option<(usize, BodyFormat)> = None;
    for (word, format) in words {
        if let Some(at) = mime.find(word)
            && best.is_none_or(|(first, _)| at < first)
        {
            best = Some((at, format));
        }
    }
    match best {
        Some((_, format)) => Claim::Text(format),
        None if base.contains("text") => Claim::Text(BodyFormat::Raw),
        None => Claim::Unknown,
    }
}

fn sniff(head: &[u8], encoding: TextEncoding) -> (BodyFormat, Option<ImageKind>) {
    if let Some(kind) = raster_image(head) {
        return (BodyFormat::Hex, Some(kind));
    }
    if !encoding.is_utf16() && head.iter().any(|b| is_binary_byte(*b)) {
        return (BodyFormat::Hex, None);
    }
    sniff_text(&encoding.decode(head))
}

/// The kind of a bitmap image by its first bytes.
pub fn raster_image(head: &[u8]) -> Option<ImageKind> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageKind::Png)
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageKind::Jpeg)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some(ImageKind::Gif)
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some(ImageKind::WebP)
    } else {
        None
    }
}

/// The "binary data byte" of the WHATWG MIME Sniffing standard.
fn is_binary_byte(b: u8) -> bool {
    matches!(b, 0x00..=0x08 | 0x0b | 0x0e..=0x1a | 0x1c..=0x1f)
}

fn sniff_text(text: &str) -> (BodyFormat, Option<ImageKind>) {
    let text = text.trim_start();
    if text.starts_with('<') {
        return sniff_markup(text);
    }
    let object_or_array = text.starts_with(['{', '[']) && !text.starts_with("{{");
    if object_or_array && pretty::is_json_start(text.as_bytes()) {
        return (BodyFormat::Json, None);
    }
    (BodyFormat::Raw, None)
}

fn sniff_markup(text: &str) -> (BodyFormat, Option<ImageKind>) {
    const HTML_ROOTS: [&str; 22] = [
        "html", "head", "body", "title", "meta", "link", "script", "style", "div", "p", "h1", "h2",
        "h3", "h4", "h5", "h6", "table", "ul", "ol", "form", "iframe", "br",
    ];
    const HTML: (BodyFormat, Option<ImageKind>) = (BodyFormat::Html, None);
    const XML: (BodyFormat, Option<ImageKind>) = (BodyFormat::Xml, None);
    const SVG: (BodyFormat, Option<ImageKind>) = (BodyFormat::Xml, Some(ImageKind::Svg));

    let mut rest = text;
    let mut has_declaration = false;
    loop {
        rest = rest.trim_start();
        if let Some(tail) = rest.strip_prefix("<?") {
            has_declaration = true;
            match tail.split_once("?>") {
                Some((_, after)) => rest = after,
                None => return XML,
            }
        } else if let Some(tail) = rest.strip_prefix("<!--") {
            match tail.split_once("-->") {
                Some((_, after)) => rest = after,
                None => return if has_declaration { XML } else { HTML },
            }
        } else if rest
            .get(..9)
            .is_some_and(|s| s.eq_ignore_ascii_case("<!doctype"))
        {
            let name = first_name(rest.get(9..).unwrap_or_default().trim_start());
            return match name.to_ascii_lowercase().as_str() {
                "html" => HTML,
                "svg" => SVG,
                _ => XML,
            };
        } else {
            break;
        }
    }
    let name = first_name(rest.strip_prefix('<').unwrap_or_default());
    let local = name
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if local == "svg" {
        SVG
    } else if HTML_ROOTS.contains(&local.as_str()) {
        HTML
    } else if has_declaration || name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        XML
    } else {
        (BodyFormat::Raw, None)
    }
}

fn first_name(text: &str) -> &str {
    let end = text
        .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/' | '<' | '['))
        .unwrap_or(text.len());
    text.get(..end).unwrap_or_default()
}

/// How the bytes of a body become text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextEncoding {
    charset: Charset,
    bom_len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charset {
    /// Every byte is the character with that number, as in Postman. The encoding standard for
    /// browsers reads this label as windows-1252, which differs in 0x80 to 0x9F.
    Latin1,
    Standard(&'static Encoding),
}

impl TextEncoding {
    pub const UTF_8: Self = Self {
        charset: Charset::Standard(UTF_8),
        bom_len: 0,
    };

    /// A byte order mark wins, then the charset of the Content-Type header, then UTF-8. An unknown
    /// charset is read as UTF-8, as in Postman.
    pub fn choose(content_type: Option<&str>, head: &[u8]) -> Self {
        if let Some((encoding, bom_len)) = Encoding::for_bom(head) {
            return Self {
                charset: Charset::Standard(encoding),
                bom_len,
            };
        }
        let charset = content_type
            .and_then(charset_label)
            .and_then(|label| charset(label, head));
        Self {
            charset: charset.unwrap_or(Charset::Standard(UTF_8)),
            bom_len: 0,
        }
    }

    pub fn name(&self) -> &'static str {
        match self.charset {
            Charset::Latin1 => "ISO-8859-1",
            Charset::Standard(encoding) => encoding.name(),
        }
    }

    /// The length of the byte order mark. It is not part of the text.
    pub fn bom_len(&self) -> usize {
        self.bom_len
    }

    /// True when the body can be shown from its own bytes, after the byte order mark.
    pub fn is_utf8(&self) -> bool {
        self.charset == Charset::Standard(UTF_8)
    }

    fn is_utf16(&self) -> bool {
        matches!(self.charset, Charset::Standard(e) if e == UTF_16LE || e == UTF_16BE)
    }

    /// Decodes a whole body, without its byte order mark. Valid UTF-8 is not copied. Bytes that
    /// are not valid become U+FFFD.
    pub fn decode<'a>(&self, body: &'a [u8]) -> Cow<'a, str> {
        let bytes = body.get(self.bom_len..).unwrap_or_default();
        match self.charset {
            Charset::Latin1 => encoding_rs::mem::decode_latin1(bytes),
            Charset::Standard(encoding) => encoding.decode_without_bom_handling(bytes).0,
        }
    }

    /// Writes a body as UTF-8 without keeping it in memory. Returns the number of bytes written.
    pub fn transcode<R: Read, W: Write>(
        &self,
        body: R,
        mut out: W,
        cancelled: Cancel<'_>,
    ) -> Result<u64, FormatError> {
        const INPUT: usize = 32 * 1024;
        let mut body = body;
        let mut bom = Vec::new();
        body.by_ref()
            .take(self.bom_len as u64)
            .read_to_end(&mut bom)?;

        let mut decoder = match self.charset {
            Charset::Latin1 => None,
            Charset::Standard(encoding) => Some(encoding.new_decoder_without_bom_handling()),
        };
        let mut input = vec![0; INPUT];
        // Latin-1 needs two bytes for one, and the decoder asks for more than three at a time.
        let mut output = vec![0; INPUT * 3 + 16];
        let mut total = 0u64;
        loop {
            if cancelled() {
                return Err(FormatError::Cancelled);
            }
            let count = read_some(&mut body, &mut input)?;
            let mut rest = input.get(..count).unwrap_or_default();
            let last = count == 0;
            match &mut decoder {
                None => {
                    let written = encoding_rs::mem::convert_latin1_to_utf8(rest, &mut output);
                    out.write_all(output.get(..written).unwrap_or_default())?;
                    total += written as u64;
                }
                Some(decoder) => loop {
                    let (result, read, written, _) =
                        decoder.decode_to_utf8(rest, &mut output, last);
                    out.write_all(output.get(..written).unwrap_or_default())?;
                    total += written as u64;
                    rest = rest.get(read..).unwrap_or_default();
                    if result == CoderResult::InputEmpty {
                        break;
                    }
                },
            }
            if last {
                out.flush()?;
                return Ok(total);
            }
        }
    }
}

/// Reads up to the size of the buffer. Zero means the end.
pub(crate) fn read_some<R: Read>(reader: &mut R, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match reader.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            // A reader that reports more than the buffer holds must not lead to a panic.
            other => return other.map(|count| count.min(buffer.len())),
        }
    }
}

/// The same rule as the `charset` package:
/// `/(?:charset|encoding)\s{0,10}=\s{0,10}['"]? {0,10}([\w\-]{1,100})/i`.
fn charset_label(content_type: &str) -> Option<&str> {
    let bytes = content_type.as_bytes();
    (0..bytes.len()).find_map(|start| {
        let rest = bytes.get(start..)?;
        if !["charset", "encoding"].iter().any(|word| {
            rest.get(..word.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(word.as_bytes()))
        }) {
            return None;
        }
        // Both words are 7 or 8 letters long; the equals sign ends the name.
        let word_len = if rest.first()?.eq_ignore_ascii_case(&b'c') {
            7
        } else {
            8
        };
        let mut at = skip_spaces(bytes, start + word_len);
        if bytes.get(at) != Some(&b'=') {
            return None;
        }
        at = skip_spaces(bytes, at + 1);
        if matches!(bytes.get(at), Some(b'"' | b'\'')) {
            at = skip_spaces(bytes, at + 1);
        }
        let len = bytes
            .get(at..)?
            .iter()
            .take(100)
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            .count();
        if len == 0 {
            None
        } else {
            content_type.get(at..at + len)
        }
    })
}

fn skip_spaces(bytes: &[u8], from: usize) -> usize {
    let spaces = bytes
        .iter()
        .skip(from)
        .take(10)
        .take_while(|b| b.is_ascii_whitespace())
        .count();
    from + spaces
}

fn charset(label: &str, head: &[u8]) -> Option<Charset> {
    let plain: String = label
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let standard = match plain.as_str() {
        "iso88591" | "latin1" | "l1" | "cp819" | "ibm819" | "binary" => {
            return Some(Charset::Latin1);
        }
        // Text that is really ASCII reads the same, and other text is usually UTF-8.
        "ascii" | "usascii" | "utf8" => UTF_8,
        "utf16" | "ucs2" => {
            if looks_big_endian(head) {
                UTF_16BE
            } else {
                UTF_16LE
            }
        }
        "utf16le" => UTF_16LE,
        "utf16be" => UTF_16BE,
        // Windows code page names that the encoding standard does not list.
        "cp932" | "win932" | "windows932" => SHIFT_JIS,
        "cp936" | "win936" | "windows936" => GBK,
        "cp949" | "win949" | "windows949" => EUC_KR,
        "cp950" | "win950" | "windows950" => BIG5,
        _ => Encoding::for_label_no_replacement(label.as_bytes())?,
    };
    Some(Charset::Standard(standard))
}

/// For UTF-16 without a byte order mark: ASCII characters have their zero byte first.
fn looks_big_endian(head: &[u8]) -> bool {
    let mut big = 0usize;
    let mut little = 0usize;
    for pair in head.as_chunks::<2>().0 {
        match pair {
            [0, b] if *b != 0 => big += 1,
            [b, 0] if *b != 0 => little += 1,
            _ => {}
        }
    }
    big > little
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use serde_json::Value;

    use super::*;

    fn fixture(text: &str) -> Vec<Value> {
        serde_json::from_str(text).unwrap()
    }

    fn bytes(hex: &Value) -> Vec<u8> {
        let hex = hex.as_str().unwrap();
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    }

    fn sniffed(head: &[u8]) -> (BodyFormat, Option<ImageKind>) {
        let found = detect(None, head);
        (found.format, found.image)
    }

    #[test]
    fn content_types_match_mime_format() {
        for case in fixture(include_str!("../tests/fixtures/text/content_types.json")) {
            let content_type = case["content_type"].as_str().unwrap();
            let kind = (
                case["type"].as_str().unwrap(),
                case["format"].as_str().unwrap(),
            );
            // The bytes only decide when the reference finds no text type.
            let expected = match kind {
                ("text", "json") => BodyFormat::Json,
                ("text", "xml") => BodyFormat::Xml,
                ("text", "html") => BodyFormat::Html,
                ("text", "script" | "jsonp") => BodyFormat::JavaScript,
                ("text", _) => BodyFormat::Raw,
                _ => BodyFormat::Hex,
            };
            let body: &[u8] = if kind.0 == "text" {
                b"some words"
            } else {
                b"\x01\x02"
            };
            assert_eq!(
                detect(Some(content_type), body).format,
                expected,
                "{content_type}"
            );

            let charset = charset_label(content_type).map(str::to_ascii_lowercase);
            let expected = case["charset"]
                .as_str()
                .map(|c| if c == "utf8" { "utf-8" } else { c });
            assert_eq!(charset.as_deref(), expected, "{content_type}");
        }
    }

    #[test]
    fn charsets_match_iconv() {
        for case in fixture(include_str!("../tests/fixtures/text/charsets.json")) {
            let label = case["charset"].as_str().unwrap();
            let body = bytes(&case["hex"]);
            let expected = case["text"].as_str().unwrap();
            let encoding =
                TextEncoding::choose(Some(&format!("text/plain; charset={label}")), &body);
            assert_eq!(encoding.decode(&body), expected, "{label}");

            let mut out = Vec::new();
            let count = encoding
                .transcode(body.as_slice(), &mut out, &|| false)
                .unwrap();
            assert_eq!(std::str::from_utf8(&out).unwrap(), expected, "{label}");
            assert_eq!(count, out.len() as u64);
        }
    }

    #[test]
    fn images_match_file_type() {
        for case in fixture(include_str!("../tests/fixtures/text/images.json")) {
            let expected = match case["mime"].as_str() {
                Some("image/png") => Some(ImageKind::Png),
                Some("image/jpeg") => Some(ImageKind::Jpeg),
                Some("image/gif") => Some(ImageKind::Gif),
                Some("image/webp") => Some(ImageKind::WebP),
                _ => None,
            };
            assert_eq!(detect(None, &bytes(&case["hex"])).image, expected, "{case}");
        }
    }

    #[test]
    fn a_byte_order_mark_wins_over_the_header() {
        let utf16 = b"\xff\xfe{\0}\0";
        let found = detect(Some("application/json; charset=utf-8"), utf16);
        assert_eq!(found.encoding.name(), "UTF-16LE");
        assert_eq!(found.encoding.bom_len(), 2);
        assert_eq!(found.encoding.decode(utf16), "{}");
        assert_eq!(found.format, BodyFormat::Json);

        assert_eq!(sniffed(b"\xfe\xff\0[\0]"), (BodyFormat::Json, None));
        let found = detect(Some("text/plain; charset=latin1"), b"\xef\xbb\xbf\xc3\xa9");
        assert!(found.encoding.is_utf8());
        assert_eq!(found.encoding.decode(b"\xef\xbb\xbf\xc3\xa9"), "\u{e9}");
    }

    #[test]
    fn valid_utf8_is_not_copied() {
        let encoding = TextEncoding::choose(None, b"abc");
        assert!(matches!(encoding.decode(b"abc"), Cow::Borrowed("abc")));
        assert!(matches!(TextEncoding::UTF_8.decode(b""), Cow::Borrowed("")));
    }

    #[test]
    fn long_text_is_transcoded_in_pieces() {
        for (label, text) in [
            ("shift_jis", "日本語".repeat(20_000)),
            ("iso-8859-1", "é\u{80}".repeat(50_000)),
        ] {
            let encoding = TextEncoding::choose(Some(&format!("a/b;charset={label}")), b"");
            let body = match encoding.charset {
                Charset::Latin1 => text.chars().map(|c| c as u8).collect(),
                Charset::Standard(standard) => standard.encode(&text).0.into_owned(),
            };
            let mut out = Vec::new();
            encoding
                .transcode(body.as_slice(), &mut out, &|| false)
                .unwrap();
            assert!(out == text.as_bytes(), "{label}");
            let stopped = encoding.transcode(body.as_slice(), io::sink(), &|| true);
            assert!(matches!(stopped, Err(FormatError::Cancelled)));
        }
    }

    #[test]
    fn without_a_header_the_bytes_decide() {
        let json = (BodyFormat::Json, None);
        let xml = (BodyFormat::Xml, None);
        let html = (BodyFormat::Html, None);
        let svg = (BodyFormat::Xml, Some(ImageKind::Svg));
        let raw = (BodyFormat::Raw, None);
        for (head, expected) in [
            (&b""[..], raw),
            (b" \n{\"a\": 1}", json),
            (b"\xef\xbb\xbf[1, 2]", json),
            (b"[1, \"cut of", json),
            (b"[2026-01-01] started", raw),
            (b"{{name}}", raw),
            (b"{ not json }", raw),
            (b"12", raw),
            (b"plain words", raw),
            (b"< 5", raw),
            (b"<?xml version=\"1.0\"?><a/>", xml),
            (b"<note><to>x</to></note>", xml),
            (b"<!-- c --><note/>", xml),
            (b"<!DOCTYPE note SYSTEM \"x\"><note/>", xml),
            (b"<!doctype html><p>", html),
            (b"\n<HTML lang=en>", html),
            (b"<!-- c --><div>", html),
            (b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", svg),
            (b"<?xml version=\"1.0\"?>\n<!-- c --><svg:svg/>", svg),
            (b"<!DOCTYPE svg PUBLIC \"x\"><svg/>", svg),
            (b"abc\0def", (BodyFormat::Hex, None)),
            (b"\x1f\x8b\x08\0", (BodyFormat::Hex, None)),
        ] {
            assert_eq!(sniffed(head), expected, "{}", String::from_utf8_lossy(head));
        }
    }

    #[test]
    fn the_header_wins_for_text_but_not_for_binary() {
        assert_eq!(
            detect(Some("text/plain"), b"{\"a\":1}").format,
            BodyFormat::Raw
        );
        assert_eq!(
            detect(Some("application/octet-stream"), b"{\"a\":1}").format,
            BodyFormat::Json
        );
        assert_eq!(detect(Some(""), b"{\"a\":1}").format, BodyFormat::Json);

        let docx = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
        assert_eq!(
            detect(Some(docx), b"PK\x03\x04\x14\0\x06\0").format,
            BodyFormat::Hex
        );
        // The magic bytes decide between image types, and an error page is not an image.
        let gif = detect(Some("image/png"), b"GIF89a\x01\0");
        assert_eq!(
            (gif.format, gif.image),
            (BodyFormat::Hex, Some(ImageKind::Gif))
        );
        let page = detect(Some("image/png"), b"<html></html>");
        assert_eq!((page.format, page.image), (BodyFormat::Html, None));
        let svg = detect(Some("image/svg+xml; charset=utf-8"), b"<svg/>");
        assert_eq!(
            (svg.format, svg.image),
            (BodyFormat::Xml, Some(ImageKind::Svg))
        );
        let svg = detect(Some("application/xml"), b"<svg/>");
        assert_eq!(
            (svg.format, svg.image),
            (BodyFormat::Xml, Some(ImageKind::Svg))
        );
    }

    proptest::proptest! {
        #[test]
        fn never_panics(header in ".{0,40}", body in proptest::collection::vec(proptest::num::u8::ANY, 0..300)) {
            let found = detect(Some(&header), &body);
            let text = found.encoding.decode(&body);
            let mut out = Vec::new();
            found.encoding.transcode(body.as_slice(), &mut out, &|| false).unwrap();
            assert_eq!(out, text.as_bytes());
            detect(None, &body);
        }
    }
}
