//! The 118 dynamic variables of the Postman SDK, such as `$guid` and `$timestamp`.
//!
//! The names and order are from `postman-collection` 5.3.1 (Apache-2.0). The values are made by
//! `faker`, a port of the parts of faker.js 5.5.3 (MIT) that the SDK uses. See
//! `crates/core/THIRD-PARTY.md` for the notices.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::tz::TimeZone;

mod faker;
#[rustfmt::skip]
mod tables;

use tables::Words;

/// A source of random numbers. Tests use a seeded one.
pub trait Random {
    /// All 32 bits must be random: `$guid` uses them directly.
    fn next_u32(&mut self) -> u32;
}

/// The time and the local time zone. Tests use a fixed one.
pub trait Clock {
    /// Milliseconds since 1970-01-01 UTC.
    fn now_ms(&self) -> i64;
    /// The local time zone at a moment, because daylight saving time changes it.
    fn zone_at(&self, ms: i64) -> Zone;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Zone {
    /// Seconds east of UTC.
    pub offset_seconds: i32,
    /// Text for the brackets at the end of a date. Empty means no brackets.
    pub name: String,
}

/// Random numbers from the operating system.
pub struct SystemRandom {
    pool: [u8; 256],
    used: usize,
}

impl SystemRandom {
    pub fn new() -> Self {
        Self {
            pool: [0; 256],
            used: 256,
        }
    }

    fn refill(&mut self) {
        self.used = 0;
        if getrandom::fill(&mut self.pool).is_err() {
            // These are sample values, not keys, so a weaker source is better than a failed send.
            for part in self.pool.as_chunks_mut::<8>().0 {
                *part = RandomState::new().build_hasher().finish().to_le_bytes();
            }
        }
    }
}

impl Default for SystemRandom {
    fn default() -> Self {
        Self::new()
    }
}

impl Random for SystemRandom {
    fn next_u32(&mut self) -> u32 {
        if self.used + 4 > self.pool.len() {
            self.refill();
        }
        let mut bytes = [0; 4];
        bytes.copy_from_slice(&self.pool[self.used..self.used + 4]);
        self.used += 4;
        u32::from_le_bytes(bytes)
    }
}

/// The clock and time zone of this computer.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .unwrap_or(0)
    }

    fn zone_at(&self, ms: i64) -> Zone {
        let zone = TimeZone::system();
        let info = zone.to_offset_info(Timestamp::from_millisecond(ms).unwrap_or_default());
        let mut name = info.abbreviation().to_owned();
        // Many zones have only a number. JavaScript writes `GMT+07:00` for a zone without a name.
        if let Some((hours, minutes)) = name.split_at_checked(3)
            && name.starts_with(['+', '-'])
        {
            let minutes = if minutes.is_empty() { "00" } else { minutes };
            name = format!("GMT{hours}:{minutes}");
        }
        Zone {
            offset_seconds: info.offset().seconds(),
            name,
        }
    }
}

/// One dynamic variable.
pub struct Dynamic {
    name: &'static str,
    source: Source,
}

impl Dynamic {
    /// The name with its `$`.
    pub fn name(&self) -> &'static str {
        self.name
    }
}

impl std::fmt::Debug for Dynamic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Dynamic").field(&self.name).finish()
    }
}

impl PartialEq for Dynamic {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Dynamic {}

impl std::hash::Hash for Dynamic {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

#[derive(Clone, Copy)]
enum Source {
    Fixed(&'static str),
    Pick(Words),
    Make(fn(&mut Generator) -> String),
}

/// Makes values for dynamic variables. Every call gives a new value.
pub struct Generator {
    random: Box<dyn Random + Send>,
    clock: Box<dyn Clock + Send>,
}

impl Generator {
    pub fn new(random: impl Random + Send + 'static, clock: impl Clock + Send + 'static) -> Self {
        Self {
            random: Box::new(random),
            clock: Box::new(clock),
        }
    }

    pub fn system() -> Self {
        Self::new(SystemRandom::new(), SystemClock)
    }

    pub fn value(&mut self, variable: &Dynamic) -> String {
        self.make(variable.source)
    }

    fn make(&mut self, source: Source) -> String {
        match source {
            Source::Fixed(text) => text.to_owned(),
            Source::Pick(words) => self.pick(words).to_owned(),
            Source::Make(make) => make(self),
        }
    }
}

impl Default for Generator {
    fn default() -> Self {
        Self::system()
    }
}

impl std::fmt::Debug for Generator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Generator").finish_non_exhaustive()
    }
}

/// Finds a variable by its exact name, with the `$`.
pub fn find(name: &str) -> Option<&'static Dynamic> {
    static INDEX: LazyLock<HashMap<&'static str, &'static Dynamic>> = LazyLock::new(|| {
        VARIABLES
            .iter()
            .map(|variable| (variable.name, variable))
            .collect()
    });
    if name.starts_with('$') {
        INDEX.get(name).copied()
    } else {
        None
    }
}

const fn fixed(name: &'static str, text: &'static str) -> Dynamic {
    Dynamic {
        name,
        source: Source::Fixed(text),
    }
}

const fn pick(name: &'static str, words: Words) -> Dynamic {
    Dynamic {
        name,
        source: Source::Pick(words),
    }
}

const fn make(name: &'static str, make: fn(&mut Generator) -> String) -> Dynamic {
    Dynamic {
        name,
        source: Source::Make(make),
    }
}

/// All dynamic variables, in the order of the SDK.
pub static VARIABLES: &[Dynamic] = &[
    make("$guid", Generator::guid),
    make("$timestamp", Generator::timestamp),
    make("$isoTimestamp", Generator::iso_timestamp),
    make("$randomInt", Generator::int),
    make("$randomPhoneNumber", Generator::phone_number),
    make("$randomPhoneNumberExt", Generator::phone_number_ext),
    pick("$randomLocale", tables::LOCALE),
    make("$randomWords", Generator::two_to_five_words),
    make("$randomFilePath", Generator::file_path),
    pick("$randomDirectoryPath", tables::DIRECTORY),
    make("$randomCity", Generator::city),
    make("$randomStreetName", Generator::street_name),
    make("$randomStreetAddress", Generator::street_address),
    pick("$randomCountry", tables::COUNTRY),
    pick("$randomCountryCode", tables::COUNTRY_CODE),
    make("$randomLatitude", Generator::latitude),
    make("$randomLongitude", Generator::longitude),
    pick("$randomColor", tables::COLOR),
    pick("$randomDepartment", tables::DEPARTMENT),
    make("$randomProductName", Generator::product_name),
    pick("$randomProductAdjective", tables::PRODUCT_ADJECTIVE),
    pick("$randomProductMaterial", tables::PRODUCT_MATERIAL),
    pick("$randomProduct", tables::PRODUCT),
    make("$randomCompanyName", Generator::company_name),
    pick("$randomCompanySuffix", tables::COMPANY_SUFFIX),
    make("$randomCatchPhrase", Generator::catch_phrase),
    make("$randomBs", Generator::bs),
    pick(
        "$randomCatchPhraseAdjective",
        tables::CATCH_PHRASE_ADJECTIVE,
    ),
    pick(
        "$randomCatchPhraseDescriptor",
        tables::CATCH_PHRASE_DESCRIPTOR,
    ),
    pick("$randomCatchPhraseNoun", tables::CATCH_PHRASE_NOUN),
    pick("$randomBsAdjective", tables::BS_ADJECTIVE),
    pick("$randomBsBuzz", tables::BS_BUZZ),
    pick("$randomBsNoun", tables::BS_NOUN),
    pick("$randomDatabaseColumn", tables::DATABASE_COLUMN),
    pick("$randomDatabaseType", tables::DATABASE_TYPE),
    pick("$randomDatabaseCollation", tables::DATABASE_COLLATION),
    pick("$randomDatabaseEngine", tables::DATABASE_ENGINE),
    make("$randomDatePast", Generator::date_past),
    make("$randomDateFuture", Generator::date_future),
    make("$randomDateRecent", Generator::date_recent),
    pick("$randomMonth", tables::MONTH),
    pick("$randomWeekday", tables::WEEKDAY),
    make("$randomBankAccount", Generator::bank_account),
    make("$randomBankAccountName", Generator::bank_account_name),
    make("$randomCreditCardMask", Generator::credit_card_mask),
    make("$randomPrice", Generator::price),
    pick("$randomTransactionType", tables::TRANSACTION_TYPE),
    make("$randomCurrencyCode", Generator::currency_code),
    make("$randomCurrencyName", Generator::currency_name),
    make("$randomCurrencySymbol", Generator::currency_symbol),
    make("$randomBitcoin", Generator::bitcoin),
    make("$randomBankAccountIban", Generator::iban),
    make("$randomBankAccountBic", Generator::bic),
    pick("$randomAbbreviation", tables::HACKER_ABBREVIATION),
    pick("$randomAdjective", tables::HACKER_ADJECTIVE),
    pick("$randomNoun", tables::HACKER_NOUN),
    pick("$randomVerb", tables::HACKER_VERB),
    pick("$randomIngverb", tables::HACKER_INGVERB),
    make("$randomPhrase", Generator::phrase),
    make("$randomAvatarImage", Generator::avatar_image),
    fixed("$randomImageUrl", "http://placeimg.com/640/480"),
    fixed(
        "$randomAbstractImage",
        "http://placeimg.com/640/480/abstract",
    ),
    fixed("$randomAnimalsImage", "http://placeimg.com/640/480/animals"),
    fixed(
        "$randomBusinessImage",
        "http://placeimg.com/640/480/business",
    ),
    fixed("$randomCatsImage", "http://placeimg.com/640/480/cats"),
    fixed("$randomCityImage", "http://placeimg.com/640/480/city"),
    fixed("$randomFoodImage", "http://placeimg.com/640/480/food"),
    fixed(
        "$randomNightlifeImage",
        "http://placeimg.com/640/480/nightlife",
    ),
    fixed("$randomFashionImage", "http://placeimg.com/640/480/fashion"),
    fixed("$randomPeopleImage", "http://placeimg.com/640/480/people"),
    fixed("$randomNatureImage", "http://placeimg.com/640/480/nature"),
    fixed("$randomSportsImage", "http://placeimg.com/640/480/sports"),
    fixed(
        "$randomTransportImage",
        "http://placeimg.com/640/480/transport",
    ),
    fixed("$randomImageDataUri", faker::IMAGE_DATA_URI),
    make("$randomEmail", Generator::email),
    make("$randomExampleEmail", Generator::example_email),
    make("$randomUserName", Generator::user_name),
    make("$randomProtocol", Generator::protocol),
    make("$randomUrl", Generator::url),
    make("$randomDomainName", Generator::domain_name),
    pick("$randomDomainSuffix", tables::DOMAIN_SUFFIX),
    make("$randomDomainWord", Generator::domain_word),
    make("$randomIP", Generator::ip),
    make("$randomIPV6", Generator::ipv6),
    make("$randomUserAgent", Generator::user_agent),
    make("$randomHexColor", Generator::hex_color),
    make("$randomMACAddress", Generator::mac_address),
    make("$randomPassword", Generator::password),
    pick("$randomLoremWord", tables::LOREM),
    make("$randomLoremWords", Generator::lorem_words),
    make("$randomLoremSentence", Generator::lorem_sentence),
    make("$randomLoremSlug", Generator::lorem_slug),
    make("$randomLoremSentences", Generator::lorem_sentences),
    make("$randomLoremParagraph", Generator::lorem_paragraph),
    make("$randomLoremParagraphs", Generator::lorem_paragraphs),
    make("$randomLoremText", Generator::lorem_text),
    make("$randomLoremLines", Generator::lorem_lines),
    pick("$randomFirstName", tables::FIRST_NAME),
    pick("$randomLastName", tables::LAST_NAME),
    make("$randomFullName", Generator::full_name),
    make("$randomJobTitle", Generator::job_title),
    pick("$randomNamePrefix", tables::NAME_PREFIX),
    pick("$randomNameSuffix", tables::NAME_SUFFIX),
    pick("$randomJobDescriptor", tables::JOB_DESCRIPTOR),
    pick("$randomJobArea", tables::JOB_AREA),
    pick("$randomJobType", tables::JOB_TYPE),
    make("$randomUUID", Generator::uuid),
    make("$randomBoolean", Generator::boolean),
    make("$randomWord", Generator::word),
    make("$randomAlphaNumeric", Generator::alpha_numeric),
    make("$randomFileName", Generator::file_name),
    make("$randomCommonFileName", Generator::common_file_name),
    pick("$randomMimeType", tables::MIME_TYPE),
    make("$randomCommonFileType", Generator::common_file_type),
    make("$randomCommonFileExt", Generator::common_file_extension),
    pick("$randomFileType", tables::FILE_TYPE),
    pick("$randomFileExt", tables::FILE_EXTENSION),
    make("$randomSemver", Generator::semver),
];

/// A seeded random source and a fixed clock, the same as in the script that made the fixtures.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub struct Seeded(pub u32);

    impl Random for Seeded {
        fn next_u32(&mut self) -> u32 {
            // The mulberry32 generator.
            self.0 = self.0.wrapping_add(0x6D2B_79F5);
            let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
            t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
            t ^ (t >> 14)
        }
    }

    pub struct Fixed(pub i64);

    impl Clock for Fixed {
        fn now_ms(&self) -> i64 {
            self.0
        }

        fn zone_at(&self, _ms: i64) -> Zone {
            Zone {
                offset_seconds: 7 * 3600,
                name: "Western Indonesia Time".into(),
            }
        }
    }

    pub fn seeded(seed: u32) -> Generator {
        Generator::new(Seeded(seed), Fixed(1_735_052_745_678))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use serde_json::Value;

    use super::testing::{Fixed, Seeded, seeded};
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/dynamic.json")).unwrap()
    }

    #[test]
    fn has_the_118_names_of_the_sdk_in_order() {
        let fixture = fixture();
        let expected: Vec<&str> = fixture["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap())
            .collect();
        let names: Vec<&str> = VARIABLES.iter().map(Dynamic::name).collect();
        assert_eq!(names, expected);
        assert_eq!(names.len(), 118);
        for name in names {
            assert_eq!(find(name).unwrap().name(), name);
        }
        for name in ["guid", "$Guid", "$guid ", "$", "", "$randomNothing"] {
            assert!(find(name).is_none(), "{name:?}");
        }
    }

    #[test]
    fn gives_the_same_values_as_the_sdk_for_the_same_random_numbers() {
        let fixture = fixture();
        for variable in VARIABLES {
            let expected = fixture["samples"][variable.name].as_array().unwrap();
            assert!(!expected.is_empty());
            for (seed, expected) in (1..).zip(expected) {
                let value = seeded(seed).value(variable);
                assert_eq!(
                    value,
                    expected.as_str().unwrap(),
                    "{} seed {seed}",
                    variable.name
                );
            }
        }
    }

    #[test]
    fn values_have_the_shape_of_the_sdk_output() {
        let fixture = fixture();
        for variable in VARIABLES {
            let shape = &fixture["shapes"][variable.name];
            let mut generator = seeded(42);
            for _ in 0..300 {
                let value = generator.value(variable);
                if let Some(words) = shape["one_of"].as_array() {
                    assert!(
                        words.iter().any(|word| word == value.as_str()),
                        "{variable:?} {value}"
                    );
                    continue;
                }
                let length = value.chars().count() as u64;
                let (min, max) = (
                    shape["min"].as_u64().unwrap(),
                    shape["max"].as_u64().unwrap(),
                );
                assert!((min..=max).contains(&length), "{variable:?} {value}");
                let chars = shape["chars"].as_str().unwrap();
                assert!(
                    value.chars().all(|c| chars.contains(c)),
                    "{variable:?} {value}"
                );
            }
        }
    }

    #[test]
    fn writes_dates_like_javascript() {
        for date in fixture()["dates"].as_array().unwrap() {
            let ms = date["ms"].as_i64().unwrap();
            let zone = Zone {
                offset_seconds: date["offset_seconds"].as_i64().unwrap() as i32,
                name: date["name"].as_str().unwrap().into(),
            };
            assert_eq!(faker::js_date(ms, &zone), date["text"].as_str().unwrap());
            let mut generator = Generator::new(Seeded(1), Fixed(ms));
            assert_eq!(generator.iso_timestamp(), date["iso"].as_str().unwrap());
        }
        assert_eq!(
            faker::js_date(0, &Zone::default()),
            "Thu Jan 01 1970 00:00:00 GMT+0000",
            "no brackets without a name"
        );
    }

    #[test]
    fn system_sources_work() {
        let mut generator = Generator::system();
        for variable in VARIABLES {
            assert!(!generator.value(variable).is_empty(), "{variable:?}");
        }
        let guid = find("$guid").unwrap();
        let values: std::collections::HashSet<String> =
            (0..1000).map(|_| generator.value(guid)).collect();
        assert_eq!(values.len(), 1000);
        assert!(SystemClock.now_ms() > 1_700_000_000_000);
    }

    #[test]
    fn a_broken_random_source_does_not_hang_or_panic() {
        struct Stuck(u32);
        impl Random for Stuck {
            fn next_u32(&mut self) -> u32 {
                self.0
            }
        }
        for number in [0, u32::MAX] {
            for ms in [i64::MIN, 0, i64::MAX] {
                let mut generator = Generator::new(Stuck(number), Fixed(ms));
                for variable in VARIABLES {
                    generator.value(variable);
                }
            }
        }
    }
}
