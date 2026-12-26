//! The value makers. This is a port of the parts of faker.js 5.5.3 that the Postman SDK uses.
//!
//! faker.js is Copyright (c) 2020 Marak Squires, MIT licence. `user_agent` is a port of
//! `vendor/user-agent.js`, Copyright (c) 2012-2014 Jeffrey Mealo, MIT licence, which is based
//! loosely on a script by Luka Pusic (Beer-ware licence). See `crates/core/THIRD-PARTY.md`.
//!
//! Each function draws random numbers in the same order as the original, so the tests can compare
//! exact values and not only shapes.

use std::fmt::Write as _;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::Offset;

use super::Source::{self, Make, Pick};
use super::{Generator, Zone, tables};

/// The SDK calls faker without a size, so the picture really says `undefined`.
pub(super) const IMAGE_DATA_URI: &str = "data:image/svg+xml;charset=UTF-8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20version%3D%221.1%22%20baseProfile%3D%22full%22%20width%3D%22undefined%22%20height%3D%22undefined%22%3E%3Crect%20width%3D%22100%25%22%20height%3D%22100%25%22%20fill%3D%22grey%22%2F%3E%3Ctext%20x%3D%22NaN%22%20y%3D%22NaN%22%20font-size%3D%2220%22%20alignment-baseline%3D%22middle%22%20text-anchor%3D%22middle%22%20fill%3D%22white%22%3Eundefinedxundefined%3C%2Ftext%3E%3C%2Fsvg%3E";

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const HEX: &[u8] = b"0123456789abcdef";
const BITCOIN: &[u8] = b"123456789abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";
const VOWELS: &[u8] = b"AEIOU";

/// A limit for the loops that draw again. A working random source needs only a few draws.
const MAX_DRAWS: usize = 10_000;

/// The kinds of word behind `$randomWord`.
const WORD_SOURCES: &[Source] = &[
    Pick(tables::DEPARTMENT),
    Make(Generator::product_name),
    Pick(tables::PRODUCT_ADJECTIVE),
    Pick(tables::PRODUCT_MATERIAL),
    Pick(tables::PRODUCT),
    Pick(tables::COLOR),
    Pick(tables::CATCH_PHRASE_ADJECTIVE),
    Pick(tables::CATCH_PHRASE_DESCRIPTOR),
    Pick(tables::CATCH_PHRASE_NOUN),
    Pick(tables::BS_ADJECTIVE),
    Pick(tables::BS_BUZZ),
    Pick(tables::BS_NOUN),
    Pick(tables::STREET_SUFFIX),
    Pick(tables::COUNTY),
    Pick(tables::COUNTRY),
    Pick(tables::STATE),
    Make(Generator::bank_account_name),
    Pick(tables::TRANSACTION_TYPE),
    Make(Generator::currency_name),
    Pick(tables::HACKER_NOUN),
    Pick(tables::HACKER_VERB),
    Pick(tables::HACKER_ADJECTIVE),
    Pick(tables::HACKER_INGVERB),
    Pick(tables::HACKER_ABBREVIATION),
    Pick(tables::JOB_DESCRIPTOR),
    Pick(tables::JOB_AREA),
    Pick(tables::JOB_TYPE),
];

/// Basic draws.
impl Generator {
    /// A number from 0 up to but not including 1, like `Math.random`.
    fn unit(&mut self) -> f64 {
        f64::from(self.random.next_u32()) / 4_294_967_296.0
    }

    /// A whole number from `min` to `max`, both included.
    fn number(&mut self, min: i64, max: i64) -> i64 {
        (self.unit() * (max + 1 - min) as f64 + min as f64).floor() as i64
    }

    /// A number with decimals. The odd order of the steps keeps the rounding of faker.
    fn decimal(&mut self, min: f64, max: f64, precision: f64) -> f64 {
        let (top, bottom) = ((max + precision) / precision, min / precision);
        (self.unit() * (top - bottom) + bottom).floor() / (1.0 / precision)
    }

    pub(super) fn pick<T: Copy + Default>(&mut self, list: &[T]) -> T {
        let index = (self.unit() * list.len() as f64) as usize;
        list.get(index).copied().unwrap_or_default()
    }

    fn letter(&mut self, letters: &[u8]) -> char {
        char::from(self.pick(letters))
    }

    fn digits(&mut self, count: usize) -> String {
        (0..count).map(|_| self.letter(b"0123456789")).collect()
    }
}

/// Values that the SDK makes itself.
impl Generator {
    pub(super) fn guid(&mut self) -> String {
        let mut bytes = [0; 16];
        for part in bytes.as_chunks_mut::<4>().0 {
            *part = self.random.next_u32().to_le_bytes();
        }
        bytes[6] = bytes[6] & 0x0f | 0x40;
        bytes[8] = bytes[8] & 0x3f | 0x80;
        let mut out = String::with_capacity(36);
        for (index, byte) in bytes.iter().enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                out.push('-');
            }
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    pub(super) fn timestamp(&mut self) -> String {
        self.clock
            .now_ms()
            .saturating_add(500)
            .div_euclid(1000)
            .to_string()
    }

    pub(super) fn iso_timestamp(&mut self) -> String {
        let ms = self.clock.now_ms();
        let time = civil(ms);
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            time.year(),
            time.month(),
            time.day(),
            time.hour(),
            time.minute(),
            time.second(),
            ms.rem_euclid(1000)
        )
    }

    pub(super) fn int(&mut self) -> String {
        self.number(0, 1000).to_string()
    }

    pub(super) fn phone_number(&mut self) -> String {
        // The first digit of the first two groups is never 0 or 1.
        let area = self.number(2, 9);
        let exchange = (self.digits(2), self.number(2, 9));
        format!(
            "{area}{}-{}{}-{}",
            exchange.0,
            exchange.1,
            self.digits(2),
            self.digits(4)
        )
    }

    pub(super) fn phone_number_ext(&mut self) -> String {
        format!("{}-{}", self.number(1, 99), self.phone_number())
    }

    pub(super) fn two_to_five_words(&mut self) -> String {
        let count = self.number(2, 5);
        self.words(count)
    }

    pub(super) fn file_path(&mut self) -> String {
        format!("{}/{}", self.pick(tables::DIRECTORY), self.file_name())
    }

    pub(super) fn avatar_image(&mut self) -> String {
        // Both numbers are always drawn, as in the SDK.
        let (picture, user) = (self.number(0, 1249), self.number(0, 100_000_000));
        if self.number(0, 1) == 0 {
            format!(
                "https://cloudflare-ipfs.com/ipfs/Qmd3W5DuhgHirLHGVixi6V76LhCkZUz6pnFt5AJBiyvHye/avatar/{picture}.jpg"
            )
        } else {
            format!("https://avatars.githubusercontent.com/u/{user}")
        }
    }
}

/// Addresses, products and companies.
impl Generator {
    pub(super) fn city(&mut self) -> String {
        match self.number(0, 4) {
            0 => format!(
                "{} {}{}",
                self.pick(tables::CITY_PREFIX),
                self.pick(tables::FIRST_NAME),
                self.pick(tables::CITY_SUFFIX)
            ),
            1 => format!(
                "{} {}",
                self.pick(tables::CITY_PREFIX),
                self.pick(tables::FIRST_NAME)
            ),
            2 => format!(
                "{}{}",
                self.pick(tables::FIRST_NAME),
                self.pick(tables::CITY_SUFFIX)
            ),
            3 => format!(
                "{}{}",
                self.pick(tables::LAST_NAME),
                self.pick(tables::CITY_SUFFIX)
            ),
            _ => self.pick(tables::CITY_NAME).to_owned(),
        }
    }

    pub(super) fn street_name(&mut self) -> String {
        let suffix = self.pick(tables::STREET_SUFFIX);
        let names = if self.number(0, 1) == 0 {
            tables::LAST_NAME
        } else {
            tables::FIRST_NAME
        };
        format!("{} {suffix}", self.pick(names))
    }

    pub(super) fn street_address(&mut self) -> String {
        let count = 5 - self.number(0, 2) as usize;
        format!("{} {}", self.digits(count), self.street_name())
    }

    pub(super) fn latitude(&mut self) -> String {
        format!("{:.4}", self.decimal(-90.0, 90.0, 0.0001))
    }

    pub(super) fn longitude(&mut self) -> String {
        format!("{:.4}", self.decimal(-180.0, 180.0, 0.0001))
    }

    pub(super) fn product_name(&mut self) -> String {
        self.join(&[
            tables::PRODUCT_ADJECTIVE,
            tables::PRODUCT_MATERIAL,
            tables::PRODUCT,
        ])
    }

    pub(super) fn company_name(&mut self) -> String {
        let kind = self.number(0, 2);
        let name = self.pick(tables::LAST_NAME);
        match kind {
            0 => format!("{name} {}", self.pick(tables::COMPANY_SUFFIX)),
            1 => format!("{name} - {}", self.pick(tables::LAST_NAME)),
            _ => format!(
                "{name}, {} and {}",
                self.pick(tables::LAST_NAME),
                self.pick(tables::LAST_NAME)
            ),
        }
    }

    pub(super) fn catch_phrase(&mut self) -> String {
        self.join(&[
            tables::CATCH_PHRASE_ADJECTIVE,
            tables::CATCH_PHRASE_DESCRIPTOR,
            tables::CATCH_PHRASE_NOUN,
        ])
    }

    pub(super) fn bs(&mut self) -> String {
        self.join(&[tables::BS_BUZZ, tables::BS_ADJECTIVE, tables::BS_NOUN])
    }

    /// One word from each table, with spaces between them.
    fn join(&mut self, lists: &[tables::Words]) -> String {
        let words: Vec<&str> = lists.iter().map(|list| self.pick(list)).collect();
        words.join(" ")
    }
}

/// Dates.
impl Generator {
    pub(super) fn date_past(&mut self) -> String {
        let distance = self.number(1000, 365 * DAY_MS);
        self.date(-distance)
    }

    pub(super) fn date_future(&mut self) -> String {
        let distance = self.number(1000, 365 * DAY_MS);
        self.date(distance)
    }

    pub(super) fn date_recent(&mut self) -> String {
        let distance = self.number(1000, DAY_MS);
        self.date(-distance)
    }

    fn date(&mut self, distance: i64) -> String {
        let ms = self.clock.now_ms().saturating_add(distance);
        js_date(ms, &self.clock.zone_at(ms))
    }
}

/// Money and banks.
impl Generator {
    pub(super) fn bank_account(&mut self) -> String {
        self.digits(8)
    }

    pub(super) fn bank_account_name(&mut self) -> String {
        format!("{} Account", self.pick(tables::ACCOUNT_TYPE))
    }

    pub(super) fn credit_card_mask(&mut self) -> String {
        self.digits(4)
    }

    pub(super) fn price(&mut self) -> String {
        format!("{:.2}", self.decimal(0.0, 1000.0, 0.01))
    }

    pub(super) fn currency_code(&mut self) -> String {
        self.pick(tables::CURRENCY).1.to_owned()
    }

    pub(super) fn currency_name(&mut self) -> String {
        self.pick(tables::CURRENCY).0.to_owned()
    }

    pub(super) fn currency_symbol(&mut self) -> String {
        for _ in 0..MAX_DRAWS {
            let symbol = self.pick(tables::CURRENCY).2;
            if !symbol.is_empty() {
                return symbol.to_owned();
            }
        }
        "$".to_owned()
    }

    pub(super) fn bitcoin(&mut self) -> String {
        let length = self.number(25, 34);
        let mut out = String::from(self.letter(b"13"));
        out.extend((1..length).map(|_| self.letter(BITCOIN)));
        out
    }

    pub(super) fn iban(&mut self) -> String {
        let (country, parts) = self.pick(tables::IBAN);
        let mut account = String::new();
        let mut length = 0;
        for &(kind, count) in parts {
            length += count;
            while account.len() < length {
                match kind {
                    'a' => account.push(self.letter(UPPER)),
                    'c' if self.number(0, 100) >= 80 => account.push(self.letter(UPPER)),
                    'n' if length - account.len() >= 3 && self.number(0, 100) < 30 => {
                        let zeros = if self.number(0, 1) == 1 { "00" } else { "0" };
                        let _ = write!(account, "{zeros}{}", self.number(1, 9));
                    }
                    _ => account.push(self.letter(b"0123456789")),
                }
            }
        }
        let check = 98 - mod97(&format!("{account}{country}00"));
        format!("{country}{check:02}{account}")
    }

    pub(super) fn bic(&mut self) -> String {
        let chance = self.number(0, 100);
        let mut out: String = (0..3).map(|_| self.letter(UPPER)).collect();
        out.push(self.letter(VOWELS));
        out.push_str(self.pick(tables::ISO3166));
        out.push(self.letter(UPPER));
        out.push('1');
        if chance < 10 {
            let vowel = self.letter(VOWELS);
            out.extend([self.letter(UPPER), vowel, self.letter(UPPER)]);
        } else if chance < 40 {
            out.push_str(&self.digits(3));
        }
        out
    }
}

/// Internet and files.
impl Generator {
    pub(super) fn email(&mut self) -> String {
        let provider = self.pick(tables::FREE_EMAIL);
        format!("{}@{provider}", self.user_name())
    }

    pub(super) fn example_email(&mut self) -> String {
        let provider = self.pick(tables::EXAMPLE_EMAIL);
        format!("{}@{provider}", self.user_name())
    }

    pub(super) fn user_name(&mut self) -> String {
        let (first, last) = (self.pick(tables::FIRST_NAME), self.pick(tables::LAST_NAME));
        let kind = self.number(0, 2);
        let mut name = first.to_owned();
        if kind > 0 {
            name.push(self.letter(b"._"));
            name.push_str(last);
        }
        if kind != 1 {
            let _ = write!(name, "{}", self.number(0, 99));
        }
        name.retain(|c| c != '\'' && c != ' ');
        name
    }

    pub(super) fn protocol(&mut self) -> String {
        self.pick(&["http", "https"]).to_owned()
    }

    pub(super) fn url(&mut self) -> String {
        format!("{}://{}", self.protocol(), self.domain_name())
    }

    pub(super) fn domain_name(&mut self) -> String {
        format!(
            "{}.{}",
            self.domain_word(),
            self.pick(tables::DOMAIN_SUFFIX)
        )
    }

    pub(super) fn domain_word(&mut self) -> String {
        self.pick(tables::FIRST_NAME)
            .replace('\'', "")
            .to_lowercase()
    }

    pub(super) fn ip(&mut self) -> String {
        let parts: [i64; 4] = std::array::from_fn(|_| self.number(0, 255));
        format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[3])
    }

    pub(super) fn ipv6(&mut self) -> String {
        self.groups(8, 4)
    }

    pub(super) fn mac_address(&mut self) -> String {
        self.groups(6, 2)
    }

    /// Hexadecimal digits in groups with `:` between them.
    fn groups(&mut self, count: usize, size: usize) -> String {
        let mut out = String::new();
        for group in 0..count {
            if group > 0 {
                out.push(':');
            }
            out.extend((0..size).map(|_| self.letter(HEX)));
        }
        out
    }

    pub(super) fn hex_color(&mut self) -> String {
        // faker halves the range to get softer colours.
        let parts: [i64; 3] = std::array::from_fn(|_| self.number(0, 256) / 2);
        format!("#{:02x}{:02x}{:02x}", parts[0], parts[1], parts[2])
    }

    pub(super) fn password(&mut self) -> String {
        let mut out = String::with_capacity(15);
        for _ in 0..MAX_DRAWS {
            if out.len() == 15 {
                break;
            }
            let byte = self.number(33, 127) as u8;
            if byte == b'_' || byte.is_ascii_alphanumeric() {
                out.push(char::from(byte));
            }
        }
        out
    }

    pub(super) fn uuid(&mut self) -> String {
        let mut out = String::with_capacity(36);
        for mark in "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".chars() {
            match mark {
                'x' => out.push(self.letter(HEX)),
                'y' => out.push(self.letter(b"89ab89ab89ab89ab")),
                other => out.push(other),
            }
        }
        out
    }

    pub(super) fn boolean(&mut self) -> String {
        (self.number(0, 1) == 1).to_string()
    }

    pub(super) fn alpha_numeric(&mut self) -> String {
        self.letter(b"0123456789abcdefghijklmnopqrstuvwxyz")
            .to_string()
    }

    pub(super) fn file_name(&mut self) -> String {
        format!("{}.{}", self.file_stem(), self.pick(tables::FILE_EXTENSION))
    }

    pub(super) fn common_file_name(&mut self) -> String {
        format!("{}.{}", self.file_stem(), self.common_file_extension())
    }

    fn file_stem(&mut self) -> String {
        let count = self.number(1, 3);
        let safe = |c: char| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        };
        self.words(count).chars().map(safe).collect()
    }

    pub(super) fn common_file_type(&mut self) -> String {
        self.pick(&["video", "audio", "image", "text", "application"])
            .to_owned()
    }

    pub(super) fn common_file_extension(&mut self) -> String {
        let extensions = self.pick(tables::COMMON_FILE_EXTENSION);
        self.pick(extensions).to_owned()
    }

    pub(super) fn semver(&mut self) -> String {
        format!(
            "{}.{}.{}",
            self.number(0, 9),
            self.number(0, 9),
            self.number(0, 9)
        )
    }
}

/// People, words and lorem ipsum.
impl Generator {
    pub(super) fn full_name(&mut self) -> String {
        let kind = self.number(0, 8);
        let first = if self.number(0, 1) == 0 {
            self.pick(tables::MALE_FIRST_NAME)
        } else {
            self.pick(tables::FEMALE_FIRST_NAME)
        };
        let last = self.pick(tables::LAST_NAME);
        match kind {
            0 => format!("{} {first} {last}", self.pick(tables::NAME_PREFIX)),
            1 => format!("{first} {last} {}", self.pick(tables::NAME_SUFFIX)),
            _ => format!("{first} {last}"),
        }
    }

    pub(super) fn job_title(&mut self) -> String {
        self.join(&[tables::JOB_DESCRIPTOR, tables::JOB_AREA, tables::JOB_TYPE])
    }

    pub(super) fn word(&mut self) -> String {
        let index = self.number(0, WORD_SOURCES.len() as i64 - 1) as usize;
        let text = WORD_SOURCES
            .get(index)
            .map(|&source| self.make(source))
            .unwrap_or_default();
        let words: Vec<&str> = text.split(' ').collect();
        self.pick(&words).to_owned()
    }

    fn words(&mut self, count: i64) -> String {
        let words: Vec<String> = (0..count).map(|_| self.word()).collect();
        words.join(" ")
    }

    pub(super) fn phrase(&mut self) -> String {
        let mut phrase = self.pick(tables::HACKER_PHRASE).to_owned();
        // One kind after the other, because faker draws in this order.
        for (mark, words) in [
            ("{{abbreviation}}", tables::HACKER_ABBREVIATION),
            ("{{adjective}}", tables::HACKER_ADJECTIVE),
            ("{{ingverb}}", tables::HACKER_INGVERB),
            ("{{noun}}", tables::HACKER_NOUN),
            ("{{verb}}", tables::HACKER_VERB),
        ] {
            let mut parts = phrase.split(mark);
            let mut filled = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                filled.push_str(self.pick(words));
                filled.push_str(part);
            }
            phrase = filled;
        }
        phrase
    }

    fn lorem(&mut self, count: i64) -> String {
        let words: Vec<&str> = (0..count).map(|_| self.pick(tables::LOREM)).collect();
        words.join(" ")
    }

    pub(super) fn lorem_words(&mut self) -> String {
        self.lorem(3)
    }

    pub(super) fn lorem_slug(&mut self) -> String {
        self.lorem(3).replace(' ', "-")
    }

    pub(super) fn lorem_sentence(&mut self) -> String {
        let count = self.number(3, 10);
        let mut sentence = self.lorem(count);
        if let Some(first) = sentence.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        sentence.push('.');
        sentence
    }

    fn sentences(&mut self, count: i64, separator: &str) -> String {
        let sentences: Vec<String> = (0..count).map(|_| self.lorem_sentence()).collect();
        sentences.join(separator)
    }

    pub(super) fn lorem_sentences(&mut self) -> String {
        let count = self.number(2, 6);
        self.sentences(count, " ")
    }

    pub(super) fn lorem_paragraph(&mut self) -> String {
        let count = 3 + self.number(0, 3);
        self.sentences(count, " ")
    }

    pub(super) fn lorem_paragraphs(&mut self) -> String {
        let paragraphs: [String; 3] = std::array::from_fn(|_| self.lorem_paragraph());
        paragraphs.join("\n \r")
    }

    pub(super) fn lorem_lines(&mut self) -> String {
        let count = self.number(1, 5);
        self.sentences(count, "\n")
    }

    pub(super) fn lorem_text(&mut self) -> String {
        match self.number(0, 6) {
            0 => self.lorem(1),
            1 => self.lorem_words(),
            2 => self.lorem_sentence(),
            3 => self.lorem_sentences(),
            4 => self.lorem_paragraph(),
            5 => self.lorem_paragraphs(),
            _ => self.lorem_lines(),
        }
    }
}

/// User agents.
impl Generator {
    /// Picks a key by its weight.
    fn weighted(&mut self, table: &[(&'static str, f64)]) -> &'static str {
        let chance = self.number(0, 100) as f64 / 100.0;
        let (mut key, mut min) = ("", 0.0);
        for &(name, weight) in table {
            key = name;
            if chance >= min && chance <= weight + min {
                break;
            }
            min += weight;
        }
        key
    }

    pub(super) fn user_agent(&mut self) -> String {
        let browser = self.weighted(&[
            ("chrome", 0.45132810566),
            ("iexplorer", 0.27477061836),
            ("firefox", 0.19384170608),
            ("safari", 0.06186781118),
            ("opera", 0.01574236955),
        ]);
        match browser {
            "chrome" => {
                let system = self.weighted(&[("win", 0.89), ("mac", 0.09), ("lin", 0.02)]);
                self.chrome(system)
            }
            "firefox" => {
                let system = self.weighted(&[("win", 0.83), ("mac", 0.16), ("lin", 0.01)]);
                self.firefox(system)
            }
            "opera" => {
                let system = self.weighted(&[("win", 0.91), ("mac", 0.03), ("lin", 0.06)]);
                self.opera(system)
            }
            "safari" => {
                let system = self.weighted(&[("win", 0.04), ("mac", 0.96)]);
                self.safari(system)
            }
            _ => {
                // faker draws from a list with only "win" in it.
                self.unit();
                self.internet_explorer()
            }
        }
    }

    fn processor(&mut self, system: &str) -> &'static str {
        match system {
            "lin" => self.pick(&["i686", "x86_64"]),
            "mac" => self.weighted(&[
                ("Intel", 0.48),
                ("PPC", 0.01),
                ("U; Intel", 0.48),
                ("U; PPC", 0.01),
            ]),
            _ => self.pick(&["", "WOW64", "Win64; x64"]),
        }
    }

    fn windows_version(&mut self) -> String {
        format!("{}.{}", self.number(5, 6), self.number(0, 3))
    }

    fn mac_version(&mut self, separator: char) -> String {
        format!(
            "10{separator}{}{separator}{}",
            self.number(5, 10),
            self.number(0, 9)
        )
    }

    fn webkit_version(&mut self) -> String {
        format!(
            "{}.{}.{}",
            self.number(531, 538),
            self.number(0, 2),
            self.number(0, 2)
        )
    }

    fn presto_version(&mut self) -> String {
        format!(
            "Presto/2.9.{} Version/{}.00)",
            self.number(160, 190),
            self.number(10, 12)
        )
    }

    fn chrome(&mut self, system: &str) -> String {
        let webkit = self.webkit_version();
        let system = match system {
            "mac" => {
                format!(
                    "(Macintosh; {} Mac OS X {}) ",
                    self.processor("mac"),
                    self.mac_version('_')
                )
            }
            "win" => format!("(Windows; U; Windows NT {})", self.windows_version()),
            // The missing bracket is in the original too.
            _ => format!("(X11; Linux {}", self.processor("lin")),
        };
        format!(
            "Mozilla/5.0 {system} AppleWebKit/{webkit} (KHTML, like Gecko) Chrome/{}.0.{}.0 Safari/{webkit}",
            self.number(13, 39),
            self.number(800, 899)
        )
    }

    fn firefox(&mut self, system: &str) -> String {
        let revision = format!("{}.{}", self.number(5, 15), self.number(0, 9));
        let patch = self.number(0, 9);
        let processor = self.processor(system);
        let system = match system {
            "win" => {
                let version = self.windows_version();
                let separator = if processor.is_empty() { "" } else { "; " };
                format!("(Windows NT {version}{separator}{processor}")
            }
            "mac" => format!("(Macintosh; {processor} Mac OS X {}", self.mac_version('.')),
            _ => format!("(X11; Linux {processor}"),
        };
        format!("Mozilla/5.0 {system}; rv:{revision}) Gecko/20100101 Firefox/{revision}.{patch}")
    }

    fn internet_explorer(&mut self) -> String {
        let version = self.number(7, 11);
        if version >= 11 {
            return format!(
                "Mozilla/5.0 (Windows NT 6.{}; Trident/7.0; {}rv:11.0) like Gecko",
                self.number(1, 3),
                self.pick(&["Touch; ", ""])
            );
        }
        let mut out = format!(
            "Mozilla/5.0 (compatible; MSIE {version}.0; Windows NT {}; Trident/{}.{}",
            self.windows_version(),
            self.number(3, 7),
            self.number(0, 1)
        );
        if self.number(0, 1) == 1 {
            let _ = write!(
                out,
                "; .NET CLR {}.{}.{}.{}",
                self.number(1, 4),
                self.number(0, 9),
                self.number(10_000, 99_999),
                self.number(0, 9)
            );
        }
        out.push(')');
        out
    }

    fn opera(&mut self, system: &str) -> String {
        let presto = self.presto_version();
        let system = match system {
            "win" => format!(
                "(Windows NT {}; U; {} {presto}",
                self.windows_version(),
                self.pick(tables::USER_AGENT_LANGUAGE)
            ),
            "lin" => format!(
                "(X11; Linux {}; U; {} {presto}",
                self.processor("lin"),
                self.pick(tables::USER_AGENT_LANGUAGE)
            ),
            _ => format!(
                "(Macintosh; Intel Mac OS X {} U; {} {}",
                self.mac_version('.'),
                self.pick(tables::USER_AGENT_LANGUAGE),
                self.presto_version()
            ),
        };
        format!(
            "Opera/{}.{} {system}",
            self.number(9, 14),
            self.number(0, 99)
        )
    }

    fn safari(&mut self, system: &str) -> String {
        let webkit = self.webkit_version();
        let version = format!(
            "{}.{}.{}",
            self.number(4, 7),
            self.number(0, 1),
            self.number(0, 10)
        );
        let system = if system == "mac" {
            format!(
                "(Macintosh; {} Mac OS X {} rv:{}.0; {}) ",
                self.processor("mac"),
                self.mac_version('_'),
                self.number(2, 6),
                self.pick(tables::USER_AGENT_LANGUAGE)
            )
        } else {
            format!("(Windows; U; Windows NT {})", self.windows_version())
        };
        format!(
            "Mozilla/5.0 {system}AppleWebKit/{webkit} (KHTML, like Gecko) Version/{version} Safari/{webkit}"
        )
    }
}

fn mod97(text: &str) -> u32 {
    let digits = text.chars().filter_map(|c| c.to_digit(36));
    digits.fold(0, |rest, digit| {
        if digit < 10 {
            (rest * 10 + digit) % 97
        } else {
            (rest * 100 + digit) % 97
        }
    })
}

/// The date and time in UTC.
fn civil(ms: i64) -> DateTime {
    Offset::UTC.to_datetime(Timestamp::from_millisecond(ms).unwrap_or_default())
}

/// The text of `Date.prototype.toString`, which is what the SDK puts in the request.
pub(super) fn js_date(ms: i64, zone: &Zone) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let time = civil(ms.saturating_add(i64::from(zone.offset_seconds) * 1000));
    let day = DAYS[time.weekday().to_sunday_zero_offset() as usize % 7];
    let month = MONTHS[(time.month() as usize + 11) % 12];
    let sign = if zone.offset_seconds < 0 { '-' } else { '+' };
    let minutes = zone.offset_seconds.unsigned_abs() / 60;
    let mut out = format!(
        "{day} {month} {:02} {:04} {:02}:{:02}:{:02} GMT{sign}{:02}{:02}",
        time.day(),
        time.year(),
        time.hour(),
        time.minute(),
        time.second(),
        minutes / 60,
        minutes % 60
    );
    if !zone.name.is_empty() {
        let _ = write!(out, " ({})", zone.name);
    }
    out
}
