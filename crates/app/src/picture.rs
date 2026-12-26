//! Pictures of a response, from bytes that nobody has checked.
//!
//! Everything here runs on a thread of its own, with limits that are checked before the
//! memory is taken: a file of a few KB can claim to be a picture of many GB. An SVG gets
//! nothing from this computer or the network but its fonts: a reference inside it works only
//! if the picture is in the document itself (architecture section 12).

use std::io::Cursor;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iced::advanced::image::Handle;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use resvg::tiny_skia;
use resvg::usvg::{self, FontdbResolver, Group, ImageHrefResolver, ImageKind, Node, Paint, fontdb};

/// The longest side of a picture that is opened.
const MOST_SIDE: u32 = 20_000;
/// Memory for the picture while it is opened: about 64 million points.
const MOST_MEMORY: u64 = 256 * 1024 * 1024;
/// The longest side that is kept to be shown. A larger picture is made smaller.
const SHOWN_SIDE: u32 = 4_096;
/// An SVG has no points of its own, so it is drawn for a sharp screen up to this size.
const SVG_SIDE: f32 = 2_048.0;
const MOST_SVG: usize = 10 * 1024 * 1024;
/// How long opening may take. A thread that needs longer goes on, but nobody waits for it.
const MOST_TIME: Duration = Duration::from_secs(10);
/// Enough for the 1,024 levels that the reader of SVG allows.
const STACK: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    WebP,
    Svg,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::WebP => "WebP",
            Self::Svg => "SVG",
        }
    }

    /// What these bytes are. The first ones decide and not the `Content-Type`, which is
    /// often wrong; only for SVG, which is text, it is asked.
    pub fn of(start: &[u8], content_type: Option<&str>) -> Option<Self> {
        match image::guess_format(start) {
            Ok(ImageFormat::Png) => return Some(Self::Png),
            Ok(ImageFormat::Jpeg) => return Some(Self::Jpeg),
            Ok(ImageFormat::Gif) => return Some(Self::Gif),
            Ok(ImageFormat::WebP) => return Some(Self::WebP),
            _ => {}
        }
        let is_svg = content_type.is_some_and(|kind| {
            let kind = kind.split(';').next().unwrap_or_default().trim();
            kind.eq_ignore_ascii_case("image/svg+xml")
        });
        let text = start.trim_ascii_start();
        let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
        (is_svg || text.starts_with(b"<svg")).then_some(Self::Svg)
    }
}

/// A picture that can be shown.
#[derive(Debug, Clone)]
pub struct Picture {
    pub handle: Handle,
    pub kind: Kind,
    /// Its own size in points, which may be larger than what is shown.
    pub size: (u32, u32),
}

/// Why a picture is not shown, in a sentence for the user.
pub type Problem = String;

fn too_large(width: u32, height: u32) -> Problem {
    format!("This picture is too large to be shown here: {width} × {height}")
}

fn broken(kind: Kind) -> Problem {
    format!("This {} can't be opened. It may be damaged.", kind.name())
}

const TOO_COMPLEX: &str = "This SVG is too complex to be shown here.";

/// Opens a picture on a thread of its own.
pub async fn open(
    bytes: impl AsRef<[u8]> + Send + 'static,
    kind: Kind,
) -> Result<Picture, Problem> {
    let (done, answer) = tokio::sync::oneshot::channel();
    let work = move || {
        let _ = done.send(match kind {
            Kind::Svg => svg(bytes.as_ref()),
            _ => raster(bytes.as_ref(), kind),
        });
    };
    let thread = std::thread::Builder::new()
        .name("picture".into())
        .stack_size(STACK);
    if thread.spawn(work).is_err() {
        return Err("There is no memory to open this picture.".to_owned());
    }
    match tokio::time::timeout(MOST_TIME, answer).await {
        Ok(Ok(picture)) => picture,
        // The library gave up in a way that ended the thread.
        Ok(Err(_)) => Err(broken(kind)),
        Err(_) => Err("This picture takes too long to open.".to_owned()),
    }
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MOST_SIDE);
    limits.max_image_height = Some(MOST_SIDE);
    limits.max_alloc = Some(MOST_MEMORY);
    limits
}

/// Whether so many points fit into the limits.
fn fits(width: u32, height: u32) -> bool {
    let points = u64::from(width) * u64::from(height);
    width <= MOST_SIDE && height <= MOST_SIDE && points * 4 <= MOST_MEMORY
}

fn raster(bytes: &[u8], kind: Kind) -> Result<Picture, Problem> {
    let format = match kind {
        Kind::Png => ImageFormat::Png,
        Kind::Jpeg => ImageFormat::Jpeg,
        Kind::Gif => ImageFormat::Gif,
        Kind::WebP => ImageFormat::WebP,
        Kind::Svg => return Err(broken(kind)),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    // The size is checked by us first, for a message that names it.
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(|_| broken(kind))?;
    let (width, height) = decoder.dimensions();
    if !fits(width, height) || decoder.total_bytes() > MOST_MEMORY {
        return Err(too_large(width, height));
    }
    decoder
        .set_limits(limits())
        .map_err(|_| too_large(width, height))?;
    // A photo of a phone lies on its side and says so.
    let turned = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|_| broken(kind))?;
    if let Some(turned) = turned {
        picture.apply_orientation(turned);
    }
    let size = (picture.width(), picture.height());
    if size.0.max(size.1) > SHOWN_SIDE {
        picture = picture.thumbnail(SHOWN_SIDE, SHOWN_SIDE);
    }
    let shown = picture.into_rgba8();
    let (width, height) = shown.dimensions();
    Ok(Picture {
        handle: Handle::from_rgba(width, height, shown.into_raw()),
        kind,
        size,
    })
}

/// The fonts of this computer, for the texts of an SVG. Read once, when one has a text.
fn fonts() -> Arc<fontdb::Database> {
    static FONTS: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    let read = || {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        for font in api_ui_kit::font::files() {
            fonts.load_font_data(font.into_owned());
        }
        fonts.set_sans_serif_family("Inter");
        fonts.set_monospace_family("JetBrains Mono NL");
        Arc::new(fonts)
    };
    FONTS.get_or_init(read).clone()
}

/// Pictures inside an SVG come only from the document itself.
fn hrefs() -> ImageHrefResolver<'static> {
    ImageHrefResolver {
        resolve_data: Box::new(|_, data, _, _| {
            // Its size is checked before the picture is opened, as for one that comes alone.
            let reader = ImageReader::new(Cursor::new(data.as_slice())).with_guessed_format();
            let (width, height) = reader.ok()?.into_dimensions().ok()?;
            if !fits(width, height) {
                return None;
            }
            match Kind::of(&data, None)? {
                Kind::Png => Some(ImageKind::PNG(data)),
                Kind::Jpeg => Some(ImageKind::JPEG(data)),
                Kind::Gif => Some(ImageKind::GIF(data)),
                Kind::WebP => Some(ImageKind::WEBP(data)),
                Kind::Svg => None,
            }
        }),
        // A path of this computer, or an address.
        resolve_string: Box::new(|_, _, _| None),
    }
}

/// The most steps that one filter of this document has. The library does not tell it.
fn filter_steps(text: &str) -> u64 {
    let filters = text.split("filter").map(|part| {
        // `<feOffset` and `<svg:feOffset`
        let steps = part
            .match_indices("fe")
            .filter(|(at, _)| matches!(part.as_bytes().get(at.wrapping_sub(1)), Some(b'<' | b':')));
        steps.count() as u64
    });
    filters.max().unwrap_or_default()
}

/// The pictures of the whole size that drawing a group needs: together, and at the same time.
/// `steps` is what one filter may take.
fn layers(group: &Group, steps: u64) -> (u64, u64) {
    let own = u64::from(group.should_isolate()) + group.filters().len() as u64 * (steps + 1);
    let mut all = own;
    let mut deepest = 0;
    let mut add = |(sum, deep): (u64, u64)| {
        all = all.saturating_add(sum);
        deepest = deepest.max(deep);
    };
    let mut clip = group.clip_path();
    while let Some(path) = clip {
        let (sum, deep) = layers(path.root(), steps);
        add((sum + 1, deep + 1));
        clip = path.clip_path();
    }
    let mut mask = group.mask();
    while let Some(inner) = mask {
        let (sum, deep) = layers(inner.root(), steps);
        add((sum + 1, deep + 1));
        mask = inner.mask();
    }
    for node in group.children() {
        match node {
            Node::Group(inner) => add(layers(inner, steps)),
            Node::Path(path) => {
                let fill = path.fill().map(usvg::Fill::paint);
                let stroke = path.stroke().map(usvg::Stroke::paint);
                for paint in fill.into_iter().chain(stroke) {
                    if let Paint::Pattern(pattern) = paint {
                        let (sum, deep) = layers(pattern.root(), steps);
                        add((sum + 1, deep + 1));
                    }
                }
            }
            Node::Text(text) => add(layers(text.flattened(), steps)),
            Node::Image(_) => {}
        }
    }
    (all, own + deepest)
}

fn svg(bytes: &[u8]) -> Result<Picture, Problem> {
    if bytes.len() > MOST_SVG {
        return Err(TOO_COMPLEX.to_owned());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| broken(Kind::Svg))?;
    let options = usvg::Options {
        font_family: "Inter".to_owned(),
        ..usvg::Options::default()
    };
    let found = FontdbResolver::new(fonts);
    let resolvers = usvg::Resolvers {
        image_href: hrefs(),
        font: &found,
    };
    let tree = usvg::Tree::from_str(text, &options, &resolvers).map_err(|error| match error {
        usvg::Error::ElementsLimitReached => TOO_COMPLEX.to_owned(),
        _ => broken(Kind::Svg),
    })?;
    let (width, height) = (tree.size().width(), tree.size().height());
    // Twice its size for a sharp screen, as far as that is not too much.
    let scale = (SVG_SIDE / width.max(height)).min(2.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let whole = |side: f32| (side.ceil() as u32).max(1);
    let (across, down) = (whole(width * scale), whole(height * scale));
    let points = u64::from(across) * u64::from(down);
    let (all, at_once) = layers(tree.root(), filter_steps(text));
    if at_once.saturating_mul(points * 4) > 4 * MOST_MEMORY
        || all.saturating_mul(points) > 20_000_000_000
    {
        return Err(TOO_COMPLEX.to_owned());
    }
    let mut canvas = tiny_skia::Pixmap::new(across, down).ok_or_else(|| broken(Kind::Svg))?;
    let scale = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, scale, &mut canvas.as_mut());
    Ok(Picture {
        handle: Handle::from_rgba(across, down, canvas.take_demultiplied()),
        kind: Kind::Svg,
        size: (whole(width), whole(height)),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

    fn opened(bytes: &[u8]) -> Result<Picture, Problem> {
        let kind = Kind::of(bytes, None).expect("a picture");
        match kind {
            Kind::Svg => svg(bytes),
            _ => raster(bytes, kind),
        }
    }

    fn points(picture: &Picture) -> (u32, u32, Vec<u8>) {
        match &picture.handle {
            Handle::Rgba {
                width,
                height,
                pixels,
                ..
            } => (*width, *height, pixels.to_vec()),
            _ => panic!("no points"),
        }
    }

    fn small() -> DynamicImage {
        let point = |x: u32, _| Rgba([if x == 0 { 200 } else { 10 }, 20, 30, 255]);
        DynamicImage::ImageRgba8(RgbaImage::from_fn(3, 2, point))
    }

    #[test]
    fn every_kind_of_picture_opens() {
        for (format, kind) in [
            (ImageFormat::Png, Kind::Png),
            (ImageFormat::Gif, Kind::Gif),
            (ImageFormat::WebP, Kind::WebP),
            (ImageFormat::Jpeg, Kind::Jpeg),
        ] {
            let mut bytes = Cursor::new(Vec::new());
            let source = if format == ImageFormat::Jpeg {
                DynamicImage::ImageRgb8(small().into_rgb8())
            } else {
                small()
            };
            source.write_to(&mut bytes, format).unwrap();
            let picture = opened(bytes.get_ref()).unwrap();
            assert_eq!((picture.kind, picture.size), (kind, (3, 2)));
            let (width, height, points) = points(&picture);
            assert_eq!((width, height, points.len()), (3, 2, 24));
            // The left side is lighter than the right one, and in red.
            assert!(points[0] > points[8] + 60, "{kind:?}: {points:?}");
            // Cut in the middle it says so, or shows what is there. It never ends the app.
            let half = &bytes.get_ref()[..bytes.get_ref().len() / 2];
            let _ = opened(half);
        }
    }

    #[test]
    fn a_text_is_no_picture() {
        for text in [
            "",
            "{}",
            "<html></html>",
            "<?xml version=\"1.0\"?><a/>",
            "GIF",
        ] {
            assert_eq!(
                Kind::of(text.as_bytes(), Some("text/plain")),
                None,
                "{text}"
            );
        }
        let xml = b"<?xml version=\"1.0\"?><svg/>";
        assert_eq!(
            Kind::of(xml, Some("image/svg+xml; charset=utf-8")),
            Some(Kind::Svg)
        );
        assert_eq!(Kind::of(b"  <svg/>", None), Some(Kind::Svg));
    }

    /// A PNG that says this size, with next to no data in it.
    fn claims(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .write_image(&[0; 4], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        bytes[16..20].copy_from_slice(&width.to_be_bytes());
        bytes[20..24].copy_from_slice(&height.to_be_bytes());
        // The check sum of the first part, so only the size is wrong.
        let sum = bytes[12..29].iter().fold(u32::MAX, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
                (sum >> 1) ^ (0xEDB8_8320 & (sum & 1).wrapping_neg())
            })
        });
        bytes[29..33].copy_from_slice(&(!sum).to_be_bytes());
        bytes
    }

    #[test]
    fn a_picture_that_claims_to_be_huge_is_refused_with_its_size() {
        for (width, height) in [(20_001, 1), (60_000, 60_000), (9_000, 9_000)] {
            let problem = opened(&claims(width, height)).unwrap_err();
            assert_eq!(problem, too_large(width, height));
        }
        // It fits, but there is nothing in it.
        assert_eq!(
            opened(&claims(4_000, 4_000)).unwrap_err(),
            broken(Kind::Png)
        );
    }

    #[test]
    fn a_large_picture_is_kept_smaller_and_tells_its_own_size() {
        let mut bytes = Cursor::new(Vec::new());
        let large = DynamicImage::new_rgb8(6_000, 300);
        large.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let picture = opened(bytes.get_ref()).unwrap();
        assert_eq!(picture.size, (6_000, 300));
        let (width, height, _) = points(&picture);
        assert_eq!((width, height), (4_096, 205));
    }

    #[test]
    fn an_svg_is_drawn_for_a_sharp_screen() {
        let text = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
            <rect width="40" height="20" fill="#ff0000"/></svg>"##;
        let picture = opened(text).unwrap();
        assert_eq!(picture.size, (40, 20));
        let (width, height, points) = points(&picture);
        assert_eq!((width, height), (80, 40));
        assert_eq!(points[..4], [255, 0, 0, 255]);
    }

    #[test]
    fn the_text_of_an_svg_is_drawn() {
        let text = br#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="30">
            <text x="4" y="22" font-family="Nothing, sans-serif" font-size="20">Hello</text></svg>"#;
        let (.., points) = points(&opened(text).unwrap());
        assert!(points.chunks(4).filter(|point| point[3] > 128).count() > 200);
    }

    #[test]
    fn an_svg_reads_no_file_of_this_computer() {
        let folder = tempfile::tempdir().unwrap();
        let secret = folder.path().join("secret.png");
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255])))
            .save(&secret)
            .unwrap();
        let path = secret.display().to_string();
        for href in [
            path.clone(),
            format!("file://{path}"),
            "http://127.0.0.1:1/a.png".into(),
        ] {
            let text = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"
                 xmlns:xlink="http://www.w3.org/1999/xlink">
                 <image href="{href}" width="8" height="8"/>
                 <image xlink:href="{href}" width="8" height="8"/>
                 <filter id="f"><feImage href="{href}"/></filter>
                 <rect width="8" height="8" filter="url(#f)" fill="none"/></svg>"#
            );
            let (.., points) = points(&opened(text.as_bytes()).unwrap());
            assert!(points.iter().all(|value| *value == 0), "{href} was read");
        }
    }

    #[test]
    fn a_picture_inside_an_svg_has_the_same_limits() {
        use base64::Engine as _;
        let inside = |bytes: &[u8]| {
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            let text = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="3" height="2">
                <image href="data:image/png;base64,{data}" width="3" height="2"/></svg>"#
            );
            points(&opened(text.as_bytes()).unwrap()).2
        };
        let mut good = Cursor::new(Vec::new());
        small().write_to(&mut good, ImageFormat::Png).unwrap();
        assert!(inside(good.get_ref()).iter().any(|value| *value > 0));
        assert!(
            inside(&claims(60_000, 60_000))
                .iter()
                .all(|value| *value == 0)
        );
    }

    /// Whether this SVG is refused, and soon.
    fn is_refused(text: &str) -> bool {
        let start = std::time::Instant::now();
        let text = text.to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let answer = runtime.unwrap().block_on(open(text, Kind::Svg));
        assert!(start.elapsed() < MOST_TIME + Duration::from_secs(2));
        answer.is_err()
    }

    #[test]
    fn an_svg_that_wants_too_much_is_refused() {
        // Each level uses the one before ten times: 10^9 copies.
        let mut uses = r#"<g id="a0"><rect width="1" height="1"/></g>"#.to_owned();
        for level in 1..10 {
            let copies = format!(r##"<use href="#a{}"/>"##, level - 1).repeat(10);
            uses += &format!(r#"<g id="a{level}">{copies}</g>"#);
        }
        // A layer in a layer in a layer, each as large as the picture.
        let deep = |count: usize| {
            let open = r#"<g opacity="0.9">"#.repeat(count);
            format!(
                r#"{open}<rect width="2000" height="2000"/>{}"#,
                "</g>".repeat(count)
            )
        };
        let steps = format!(
            r#"<filter id="f">{}</filter><rect width="2000" height="2000" filter="url(#f)"/>"#,
            r#"<feFlood flood-color="red"/>"#.repeat(20_000)
        );
        let svg = |inside: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="2000">{inside}</svg>"#
            )
        };
        for (name, inside) in [
            ("uses", uses),
            ("900 layers", deep(900)),
            ("100,000 levels", deep(100_000)),
            ("filter", steps),
        ] {
            assert!(is_refused(&svg(&inside)), "{name}");
        }
        assert!(!is_refused(&svg(&deep(5))));
        // One that uses itself, and entities that grow.
        let own = r##"<g id="a"><use href="#a"/><rect width="1" height="1"/></g>"##;
        let _ = is_refused(&svg(own));
        let laughs = (1..12).fold(r#"<!ENTITY e0 "ha">"#.to_owned(), |all, level| {
            all + &format!(
                r#"<!ENTITY e{level} "{}">"#,
                format!("&e{};", level - 1).repeat(10)
            )
        });
        let laughs = format!(
            r#"<!DOCTYPE svg [{laughs}]><svg xmlns="http://www.w3.org/2000/svg"><text>&e11;</text></svg>"#
        );
        assert!(is_refused(&laughs));
    }
}
