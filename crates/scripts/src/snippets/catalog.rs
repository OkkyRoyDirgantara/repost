//! The languages of the Code panel and their options. The list is part of the program, so the
//! panel can be drawn before a process runs. A test compares it with the generators.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One entry of the language list.
#[derive(Debug, PartialEq, Eq)]
pub struct Variant {
    /// Fixed name for settings, such as `php/Guzzle`.
    pub id: &'static str,
    pub language: &'static str,
    /// The library, such as `Guzzle`.
    pub name: &'static str,
    /// Language for the colours of the text.
    pub syntax: &'static str,
    pub options: &'static [OptionInfo],
}

impl Variant {
    /// `PHP - Guzzle`, or only `cURL`.
    pub fn label(&self) -> String {
        if self.language == self.name {
            return self.name.to_owned();
        }
        format!("{} - {}", self.language, self.name)
    }

    /// All options with their values: those of `options` where they fit, else the defaults.
    pub(super) fn values(&self, options: &SnippetOptions) -> Map<String, Value> {
        let mut out: Map<String, Value> = self
            .options
            .iter()
            .map(|info| (info.id.to_owned(), options.get(info).into()))
            .collect();
        for (id, value) in self.fixed() {
            out.insert((*id).to_owned(), Value::from(*value));
        }
        out
    }

    /// Options of the generator that the panel does not show. In double quotes and with `^` or
    /// `` ` `` at the end of a line, a value of the request could start another program.
    pub(super) fn fixed(&self) -> &'static [(&'static str, &'static str)] {
        match self.id {
            CURL => &[("quoteType", "single"), ("lineContinuationCharacter", "\\")],
            _ => &[],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct OptionInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub kind: OptionKind,
}

/// Which control an option needs.
#[derive(Debug, PartialEq, Eq)]
pub enum OptionKind {
    Switch {
        default: bool,
    },
    Number {
        default: u32,
        max: u32,
    },
    Choice {
        default: &'static str,
        values: &'static [&'static str],
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OptionValue {
    Switch(bool),
    Number(u32),
    Choice(String),
}

impl From<OptionValue> for Value {
    fn from(value: OptionValue) -> Self {
        match value {
            OptionValue::Switch(on) => on.into(),
            OptionValue::Number(number) => number.into(),
            OptionValue::Choice(text) => text.into(),
        }
    }
}

/// The values that the user has set, by the id of the option. One set may serve all languages,
/// and it can be stored: what a language does not know or does not take has no effect.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SnippetOptions(BTreeMap<String, OptionValue>);

impl SnippetOptions {
    pub fn set(&mut self, id: &str, value: OptionValue) {
        self.0.insert(id.to_owned(), value);
    }

    /// The value that counts: the one that was set, or the default.
    pub fn get(&self, info: &OptionInfo) -> OptionValue {
        let set = self.0.get(info.id);
        match (&info.kind, set) {
            (OptionKind::Switch { .. }, Some(OptionValue::Switch(on))) => OptionValue::Switch(*on),
            (OptionKind::Switch { default }, _) => OptionValue::Switch(*default),
            (OptionKind::Number { max, .. }, Some(OptionValue::Number(number))) => {
                OptionValue::Number(*number.min(max))
            }
            (OptionKind::Number { default, .. }, _) => OptionValue::Number(*default),
            (OptionKind::Choice { values, .. }, Some(OptionValue::Choice(text)))
                if values.contains(&text.as_str()) =>
            {
                OptionValue::Choice(text.clone())
            }
            (OptionKind::Choice { default, .. }, _) => OptionValue::Choice((*default).to_owned()),
        }
    }
}

const fn switch(
    id: &'static str,
    default: bool,
    name: &'static str,
    description: &'static str,
) -> OptionInfo {
    OptionInfo {
        id,
        name,
        description,
        kind: OptionKind::Switch { default },
    }
}

const INDENT_COUNT: OptionInfo = OptionInfo {
    id: "indentCount",
    name: "Set indentation count",
    description: "Set the number of indentation characters to add per code level",
    kind: OptionKind::Number { default: 2, max: 8 },
};
const INDENT_TYPE: OptionInfo = OptionInfo {
    id: "indentType",
    name: "Set indentation type",
    description: "Select the character used to indent lines of code",
    kind: OptionKind::Choice {
        default: "Space",
        values: &["Tab", "Space"],
    },
};
/// Java, C# and `setTimeout` of JavaScript take the time as a number of 32 bits with a sign.
const MAX_TIME: u32 = i32::MAX as u32;
const TIMEOUT: OptionInfo = OptionInfo {
    id: "requestTimeout",
    name: "Set request timeout",
    description: "Set number of milliseconds the request should wait for a response before timing \
                  out (use 0 for infinity)",
    kind: OptionKind::Number {
        default: 0,
        max: MAX_TIME,
    },
};
const REDIRECTS: OptionInfo = switch(
    "followRedirect",
    true,
    "Follow redirects",
    "Automatically follow HTTP redirects",
);
const TRIM: OptionInfo = switch(
    "trimRequestBody",
    false,
    "Trim request body fields",
    "Remove white space and additional lines that may affect the server's response",
);
const ASYNC: OptionInfo = switch(
    "asyncAwaitEnabled",
    false,
    "Use async/await",
    "Modifies code snippet to use async/await",
);
const BOILERPLATE: OptionInfo = switch(
    "includeBoilerplate",
    false,
    "Include boilerplate",
    "Include class definition and import statements in snippet",
);

pub(super) const CURL: &str = "curl/cURL";
const JAVASCRIPT: &[OptionInfo] = &[INDENT_COUNT, INDENT_TYPE, TIMEOUT, REDIRECTS, TRIM, ASYNC];
const PLAIN: &[OptionInfo] = &[INDENT_COUNT, INDENT_TYPE, TIMEOUT, REDIRECTS, TRIM];
const COMPILED: &[OptionInfo] = &[
    BOILERPLATE,
    INDENT_COUNT,
    INDENT_TYPE,
    TIMEOUT,
    REDIRECTS,
    TRIM,
];

static VARIANTS: [Variant; 11] = [
    Variant {
        id: CURL,
        language: "cURL",
        name: "cURL",
        syntax: "shell",
        options: &[
            switch(
                "multiLine",
                true,
                "Generate multiline snippet",
                "Split cURL command across multiple lines",
            ),
            switch(
                "longFormat",
                true,
                "Use long form options",
                "Use the long form for cURL options (--header instead of -H)",
            ),
            OptionInfo {
                id: "requestTimeoutInSeconds",
                name: "Set request timeout (in seconds)",
                description: "Set number of seconds the request should wait for a response before \
                              timing out (use 0 for infinity)",
                kind: OptionKind::Number {
                    default: 0,
                    max: MAX_TIME,
                },
            },
            REDIRECTS,
            switch(
                "followOriginalHttpMethod",
                false,
                "Follow original HTTP method",
                "Redirect with the original HTTP method instead of the default behavior of \
                 redirecting with GET",
            ),
            TRIM,
            switch(
                "silent",
                false,
                "Use Silent Mode",
                "Display the requested data without showing the cURL progress meter or error \
                 messages",
            ),
        ],
    },
    Variant {
        id: "javascript/Fetch",
        language: "JavaScript",
        name: "Fetch",
        syntax: "javascript",
        options: JAVASCRIPT,
    },
    Variant {
        id: "nodejs/Axios",
        language: "NodeJs",
        name: "Axios",
        syntax: "javascript",
        options: JAVASCRIPT,
    },
    Variant {
        id: "python/Requests",
        language: "Python",
        name: "Requests",
        syntax: "python",
        options: PLAIN,
    },
    Variant {
        id: "go/Native",
        language: "Go",
        name: "Native",
        syntax: "go",
        options: PLAIN,
    },
    Variant {
        id: "java/OkHttp",
        language: "Java",
        name: "OkHttp",
        syntax: "java",
        options: COMPILED,
    },
    Variant {
        id: "java/Unirest",
        language: "Java",
        name: "Unirest",
        syntax: "java",
        options: COMPILED,
    },
    Variant {
        id: "php/cURL",
        language: "PHP",
        name: "cURL",
        syntax: "php",
        options: PLAIN,
    },
    Variant {
        id: "php/Guzzle",
        language: "PHP",
        name: "Guzzle",
        syntax: "php",
        options: &[
            INDENT_COUNT,
            INDENT_TYPE,
            TRIM,
            TIMEOUT,
            REDIRECTS,
            OptionInfo {
                id: "asyncType",
                name: "Set communication type",
                description: "Set if the requests will be asynchronous or synchronous",
                kind: OptionKind::Choice {
                    default: "async",
                    values: &["async", "sync"],
                },
            },
            BOILERPLATE,
        ],
    },
    Variant {
        id: "csharp/HttpClient",
        language: "C#",
        name: "HttpClient",
        syntax: "csharp",
        options: &[BOILERPLATE, INDENT_COUNT, INDENT_TYPE, TIMEOUT, REDIRECTS],
    },
    Variant {
        id: "csharp/RestSharp",
        language: "C#",
        name: "RestSharp",
        syntax: "csharp",
        options: COMPILED,
    },
];

/// The languages of FR-GEN-01 in the order of the panel.
pub fn variants() -> &'static [Variant] {
    &VARIANTS
}

pub fn variant(id: &str) -> Option<&'static Variant> {
    VARIANTS.iter().find(|variant| variant.id == id)
}
