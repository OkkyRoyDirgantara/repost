//! Application settings: the keys, types and first values of data model section 13.
//!
//! In the database each setting is one row: the key and its value as JSON text. [`Settings`]
//! is the typed form of all rows together. A row that is missing, or that holds a value this
//! version does not understand, reads as the first value, and the row itself is left alone.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::json::{self, Number, Object, Value};

/// The name of a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    RequestTimeoutMs,
    RequestMaxResponseMb,
    RequestHttpVersion,
    RequestVerifySsl,
    RequestFollowRedirects,
    RequestMaxRedirects,
    RequestEncodeUrl,
    RequestUseCookieJar,
    RequestAllowOldTls,
    RequestAllowUnsafeRenegotiation,
    NetworkProxyMode,
    NetworkProxyUrl,
    NetworkProxyBypass,
    NetworkProxyUseEnvironment,
    NetworkProxyUsername,
    NetworkProxyPassword,
    NetworkExtraCaPath,
    ScriptTimeoutMs,
    ScriptMemoryMb,
    HistorySaveResponses,
    HistoryMaxEntries,
    UiTheme,
    UiResponsePosition,
    UiLayout,
    UiActiveWorkspaceId,
    UiSnippet,
    UiShortcuts,
    FilesWorkingDirectory,
}

impl Key {
    pub const ALL: [Key; 28] = [
        Key::RequestTimeoutMs,
        Key::RequestMaxResponseMb,
        Key::RequestHttpVersion,
        Key::RequestVerifySsl,
        Key::RequestFollowRedirects,
        Key::RequestMaxRedirects,
        Key::RequestEncodeUrl,
        Key::RequestUseCookieJar,
        Key::RequestAllowOldTls,
        Key::RequestAllowUnsafeRenegotiation,
        Key::NetworkProxyMode,
        Key::NetworkProxyUrl,
        Key::NetworkProxyBypass,
        Key::NetworkProxyUseEnvironment,
        Key::NetworkProxyUsername,
        Key::NetworkProxyPassword,
        Key::NetworkExtraCaPath,
        Key::ScriptTimeoutMs,
        Key::ScriptMemoryMb,
        Key::HistorySaveResponses,
        Key::HistoryMaxEntries,
        Key::UiTheme,
        Key::UiResponsePosition,
        Key::UiLayout,
        Key::UiActiveWorkspaceId,
        Key::UiSnippet,
        Key::UiShortcuts,
        Key::FilesWorkingDirectory,
    ];

    /// The key as it is stored.
    pub const fn as_str(self) -> &'static str {
        match self {
            Key::RequestTimeoutMs => "request.timeoutMs",
            Key::RequestMaxResponseMb => "request.maxResponseMb",
            Key::RequestHttpVersion => "request.httpVersion",
            Key::RequestVerifySsl => "request.verifySsl",
            Key::RequestFollowRedirects => "request.followRedirects",
            Key::RequestMaxRedirects => "request.maxRedirects",
            Key::RequestEncodeUrl => "request.encodeUrl",
            Key::RequestUseCookieJar => "request.useCookieJar",
            Key::RequestAllowOldTls => "request.allowOldTls",
            Key::RequestAllowUnsafeRenegotiation => "request.allowUnsafeRenegotiation",
            Key::NetworkProxyMode => "network.proxy.mode",
            Key::NetworkProxyUrl => "network.proxy.url",
            Key::NetworkProxyBypass => "network.proxy.bypass",
            Key::NetworkProxyUseEnvironment => "network.proxy.useEnvironment",
            Key::NetworkProxyUsername => "network.proxy.username",
            Key::NetworkProxyPassword => "network.proxy.password",
            Key::NetworkExtraCaPath => "network.extraCaPath",
            Key::ScriptTimeoutMs => "script.timeoutMs",
            Key::ScriptMemoryMb => "script.memoryMb",
            Key::HistorySaveResponses => "history.saveResponses",
            Key::HistoryMaxEntries => "history.maxEntries",
            Key::UiTheme => "ui.theme",
            Key::UiResponsePosition => "ui.responsePosition",
            Key::UiLayout => "ui.layout",
            Key::UiActiveWorkspaceId => "ui.activeWorkspaceId",
            Key::UiSnippet => "ui.snippet",
            Key::UiShortcuts => "ui.shortcuts",
            Key::FilesWorkingDirectory => "files.workingDirectory",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.as_str() == text)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Declares an enum that is stored as one of a few fixed words.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$inner:meta])* $variant:ident => $word:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$inner])* $variant,)+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant,)+];

            /// The word as it is stored.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $word,)+
                }
            }

            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.as_str() == text)
            }
        }
    };
}

words! {
    HttpVersion {
        /// HTTP/2 when the server offers it, else HTTP/1.1.
        #[default]
        Auto => "auto",
        Http1 => "http1",
        Http2 => "http2",
    }
}

words! {
    ProxyMode {
        /// Follow the system settings.
        #[default]
        System => "system",
        Manual => "manual",
        /// Connect directly.
        Off => "none",
    }
}

words! {
    Theme {
        #[default]
        System => "system",
        Light => "light",
        Dark => "dark",
    }
}

words! {
    ResponsePosition {
        #[default]
        Bottom => "bottom",
        Right => "right",
    }
}

words! {
    SidebarView {
        #[default]
        Items => "items",
        Environments => "environments",
        History => "history",
    }
}

words! {
    RightView {
        #[default]
        Code => "code",
        Variables => "variables",
        Info => "info",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestSettings {
    /// 0 means no limit.
    pub timeout_ms: u64,
    pub max_response_mb: u64,
    pub http_version: HttpVersion,
    pub verify_ssl: bool,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub encode_url: bool,
    pub use_cookie_jar: bool,
    /// TLS 1.0 and 1.1.
    pub allow_old_tls: bool,
    /// Servers without the secure renegotiation of RFC 5746.
    pub allow_unsafe_renegotiation: bool,
}

impl Default for RequestSettings {
    fn default() -> Self {
        Self {
            timeout_ms: 0,
            max_response_mb: 50,
            http_version: HttpVersion::Auto,
            verify_ssl: true,
            follow_redirects: true,
            max_redirects: 10,
            encode_url: true,
            use_cookie_jar: true,
            allow_old_tls: false,
            allow_unsafe_renegotiation: false,
        }
    }
}

/// The id of a row in the `secret` table. In a stored value it reads `{"$secret": "<id>"}`.
/// The value itself is only ever given out by the store.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SecretRef(pub String);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProxySettings {
    pub mode: ProxyMode,
    pub url: String,
    /// Hosts that are reached without the proxy, as the user typed them.
    pub bypass: String,
    /// Also read `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`.
    pub use_environment: bool,
    pub username: String,
    pub password: Option<SecretRef>,
}

impl fmt::Debug for ProxySettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // People paste addresses with a user name and password in them.
        f.debug_struct("ProxySettings")
            .field("mode", &self.mode)
            .field("url", &!self.url.is_empty())
            .field("bypass", &!self.bypass.is_empty())
            .field("use_environment", &self.use_environment)
            .field("username", &!self.username.is_empty())
            .field("password", &self.password.is_some())
            .finish()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkSettings {
    pub proxy: ProxySettings,
    /// A file with more certificate authorities. Set through a file dialog only.
    pub extra_ca_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptSettings {
    pub timeout_ms: u64,
    pub memory_mb: u64,
}

impl Default for ScriptSettings {
    fn default() -> Self {
        Self {
            timeout_ms: 10_000,
            memory_mb: 512,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySettings {
    pub save_responses: bool,
    /// For each workspace.
    pub max_entries: u64,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            save_responses: false,
            max_entries: 5_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarLayout {
    pub view: SidebarView,
    pub open: bool,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RightLayout {
    pub view: Option<RightView>,
    pub open: bool,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConsoleLayout {
    pub open: bool,
    pub height: f32,
}

/// Share of the request panel: `bottom` when the response is below, `right` when beside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitLayout {
    pub bottom: f32,
    pub right: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLayout {
    pub width: f32,
    pub height: f32,
}

/// `ui.layout`: one JSON object with the sizes and open states of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub sidebar: SidebarLayout,
    pub right: RightLayout,
    pub console: ConsoleLayout,
    pub split: SplitLayout,
    pub window: WindowLayout,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar: SidebarLayout {
                view: SidebarView::Items,
                open: true,
                width: 264.0,
            },
            right: RightLayout {
                view: None,
                open: false,
                width: 300.0,
            },
            console: ConsoleLayout {
                open: false,
                height: 240.0,
            },
            split: SplitLayout {
                bottom: 0.60,
                right: 0.50,
            },
            window: WindowLayout {
                width: 1280.0,
                height: 800.0,
            },
        }
    }
}

impl Layout {
    /// Reads what is there, field by field. A missing or odd field reads as its first value. A
    /// view this version does not have reads as `items` for the sidebar and as a closed panel
    /// on the right.
    pub fn from_json(value: &Value) -> Self {
        fn flag(part: Option<&Value>, name: &str, first: bool) -> bool {
            part.and_then(|part| part.get(name))
                .and_then(Value::as_bool)
                .unwrap_or(first)
        }
        fn size(part: Option<&Value>, name: &str, first: f32) -> f32 {
            match part.and_then(|part| part.get(name)) {
                Some(Value::Number(number)) => {
                    let size = number.as_f64() as f32;
                    if size.is_finite() { size } else { first }
                }
                _ => first,
            }
        }
        fn word(part: Option<&Value>) -> Option<&str> {
            part.and_then(|part| part.get("view"))
                .and_then(Value::as_str)
        }
        let first = Self::default();
        let part = |name: &str| value.get(name);
        let (sidebar, right, console) = (part("sidebar"), part("right"), part("console"));
        let (split, window) = (part("split"), part("window"));
        let right_view = word(right).and_then(RightView::parse);
        Self {
            sidebar: SidebarLayout {
                view: word(sidebar)
                    .and_then(SidebarView::parse)
                    .unwrap_or(first.sidebar.view),
                open: flag(sidebar, "open", first.sidebar.open),
                width: size(sidebar, "width", first.sidebar.width),
            },
            right: RightLayout {
                view: right_view,
                // Without a view there is nothing to show.
                open: right_view.is_some() && flag(right, "open", first.right.open),
                width: size(right, "width", first.right.width),
            },
            console: ConsoleLayout {
                open: flag(console, "open", first.console.open),
                height: size(console, "height", first.console.height),
            },
            split: SplitLayout {
                bottom: size(split, "bottom", first.split.bottom),
                right: size(split, "right", first.split.right),
            },
            window: WindowLayout {
                width: size(window, "width", first.window.width),
                height: size(window, "height", first.window.height),
            },
        }
    }

    pub fn to_json(&self) -> Value {
        let first = Self::default();
        // A size that JSON cannot hold is written as its first value.
        let size = |size: f32, first: f32| {
            let size = if size.is_finite() { size } else { first };
            Number::parse(&size.to_string()).map_or(Value::Null, Value::Number)
        };
        object([
            (
                "sidebar",
                object([
                    ("view", Value::string(self.sidebar.view.as_str())),
                    ("open", Value::Bool(self.sidebar.open)),
                    ("width", size(self.sidebar.width, first.sidebar.width)),
                ]),
            ),
            (
                "right",
                object([
                    (
                        "view",
                        self.right
                            .view
                            .map_or(Value::Null, |view| Value::string(view.as_str())),
                    ),
                    ("open", Value::Bool(self.right.open)),
                    ("width", size(self.right.width, first.right.width)),
                ]),
            ),
            (
                "console",
                object([
                    ("open", Value::Bool(self.console.open)),
                    ("height", size(self.console.height, first.console.height)),
                ]),
            ),
            (
                "split",
                object([
                    ("bottom", size(self.split.bottom, first.split.bottom)),
                    ("right", size(self.split.right, first.split.right)),
                ]),
            ),
            (
                "window",
                object([
                    ("width", size(self.window.width, first.window.width)),
                    ("height", size(self.window.height, first.window.height)),
                ]),
            ),
        ])
    }

    /// The layout with every size inside the fixed limits of UI spec section 2. The stored
    /// value is not changed by reading it this way. Limits that depend on the current size of
    /// the window, such as the least width of the work area, are applied by the UI.
    pub fn clamped(&self) -> Self {
        let first = Self::default();
        // A size that is not a number has no place between two limits.
        let real = |size: f32, first: f32| if size.is_finite() { size } else { first };
        let mut layout = *self;
        layout.window.width = real(layout.window.width, first.window.width);
        layout.window.height = real(layout.window.height, first.window.height);
        layout.sidebar.width = real(layout.sidebar.width, first.sidebar.width);
        layout.right.width = real(layout.right.width, first.right.width);
        layout.console.height = real(layout.console.height, first.console.height);
        layout.split.bottom = real(layout.split.bottom, first.split.bottom);
        layout.split.right = real(layout.split.right, first.split.right);
        layout.window.width = layout.window.width.max(Self::MIN_WINDOW.0);
        layout.window.height = layout.window.height.max(Self::MIN_WINDOW.1);
        layout.sidebar.width = layout
            .sidebar
            .width
            .clamp(Self::SIDEBAR_WIDTH.0, Self::SIDEBAR_WIDTH.1);
        layout.right.width = layout
            .right
            .width
            .clamp(Self::RIGHT_WIDTH.0, Self::RIGHT_WIDTH.1);
        let console_max =
            (layout.window.height - Self::CONSOLE_KEEPS_FREE).max(Self::MIN_CONSOLE_HEIGHT);
        layout.console.height = layout
            .console
            .height
            .clamp(Self::MIN_CONSOLE_HEIGHT, console_max);
        layout.split.bottom = layout.split.bottom.clamp(0.0, 1.0);
        layout.split.right = layout.split.right.clamp(0.0, 1.0);
        layout
    }

    pub const SIDEBAR_WIDTH: (f32, f32) = (220.0, 480.0);
    pub const RIGHT_WIDTH: (f32, f32) = (280.0, 560.0);
    pub const MIN_CONSOLE_HEIGHT: f32 = 120.0;
    /// The Console is at most the height of the window less this.
    pub const CONSOLE_KEEPS_FREE: f32 = 456.0;
    pub const MIN_WINDOW: (f32, f32) = (960.0, 600.0);
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiSettings {
    pub theme: Theme,
    pub response_position: ResponsePosition,
    pub layout: Layout,
    /// `None` means the first workspace.
    pub active_workspace_id: Option<String>,
    /// The language and the options of the Code panel. Only the panel knows what is in it.
    pub snippet: Object,
    /// Commands with other keys than the app gives them. Only the app knows what is in it.
    pub shortcuts: Object,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSettings {
    /// `None` means the folder `files` inside the data folder; see
    /// [`Settings::working_directory`].
    pub working_directory: Option<String>,
}

/// All settings of the application.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub request: RequestSettings,
    pub network: NetworkSettings,
    pub script: ScriptSettings,
    pub history: HistorySettings,
    pub ui: UiSettings,
    pub files: FileSettings,
}

/// Name of the working directory inside the data folder.
pub const DEFAULT_WORKING_DIRECTORY: &str = "files";

const SECRET_MARKER: &str = "$secret";

impl Settings {
    /// Builds the settings from stored rows: key and JSON text of the value. Keys that this
    /// version does not know and values of the wrong form are skipped.
    pub fn from_stored<'a>(rows: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut settings = Self::default();
        for (key, text) in rows {
            if let (Some(key), Ok(value)) = (Key::parse(key), json::parse(text)) {
                settings.set(key, &value);
            }
        }
        settings
    }

    /// The value of one setting in its stored form.
    pub fn get(&self, key: Key) -> Value {
        // Written from the digits: a number above `i64::MAX` must not come back smaller.
        let number = |n: u64| Number::parse(&n.to_string()).map_or(Value::Null, Value::Number);
        let optional = |text: &Option<String>| text.as_deref().map_or(Value::Null, Value::string);
        let proxy = &self.network.proxy;
        match key {
            Key::RequestTimeoutMs => number(self.request.timeout_ms),
            Key::RequestMaxResponseMb => number(self.request.max_response_mb),
            Key::RequestHttpVersion => Value::string(self.request.http_version.as_str()),
            Key::RequestVerifySsl => Value::Bool(self.request.verify_ssl),
            Key::RequestFollowRedirects => Value::Bool(self.request.follow_redirects),
            Key::RequestMaxRedirects => number(u64::from(self.request.max_redirects)),
            Key::RequestEncodeUrl => Value::Bool(self.request.encode_url),
            Key::RequestUseCookieJar => Value::Bool(self.request.use_cookie_jar),
            Key::RequestAllowOldTls => Value::Bool(self.request.allow_old_tls),
            Key::RequestAllowUnsafeRenegotiation => {
                Value::Bool(self.request.allow_unsafe_renegotiation)
            }
            Key::NetworkProxyMode => Value::string(proxy.mode.as_str()),
            Key::NetworkProxyUrl => Value::string(&*proxy.url),
            Key::NetworkProxyBypass => Value::string(&*proxy.bypass),
            Key::NetworkProxyUseEnvironment => Value::Bool(proxy.use_environment),
            Key::NetworkProxyUsername => Value::string(&*proxy.username),
            Key::NetworkProxyPassword => match &proxy.password {
                Some(SecretRef(id)) => object([(SECRET_MARKER, Value::string(&**id))]),
                None => Value::Null,
            },
            Key::NetworkExtraCaPath => optional(&self.network.extra_ca_path),
            Key::ScriptTimeoutMs => number(self.script.timeout_ms),
            Key::ScriptMemoryMb => number(self.script.memory_mb),
            Key::HistorySaveResponses => Value::Bool(self.history.save_responses),
            Key::HistoryMaxEntries => number(self.history.max_entries),
            Key::UiTheme => Value::string(self.ui.theme.as_str()),
            Key::UiResponsePosition => Value::string(self.ui.response_position.as_str()),
            Key::UiLayout => self.ui.layout.to_json(),
            Key::UiActiveWorkspaceId => optional(&self.ui.active_workspace_id),
            Key::UiSnippet => Value::Object(self.ui.snippet.clone()),
            Key::UiShortcuts => Value::Object(self.ui.shortcuts.clone()),
            Key::FilesWorkingDirectory => optional(&self.files.working_directory),
        }
    }

    /// The text for the `value` column.
    pub fn stored_text(&self, key: Key) -> String {
        json::to_string(&self.get(key))
    }

    /// Takes over one stored value. Answers false, and changes nothing, when the value does
    /// not have the form of that setting.
    pub fn set(&mut self, key: Key, value: &Value) -> bool {
        fn put<T>(place: &mut T, value: Option<T>) -> bool {
            match value {
                Some(value) => {
                    *place = value;
                    true
                }
                None => false,
            }
        }
        let number = || match value {
            Value::Number(number) => number.as_str().parse::<u64>().ok(),
            _ => None,
        };
        let text = || value.as_str().map(str::to_owned);
        // An empty text and `null` both mean "not set".
        let optional = || match value {
            Value::Null => Some(None),
            Value::String(_) => text().map(|text| (!text.is_empty()).then_some(text)),
            _ => None,
        };
        let proxy = &mut self.network.proxy;
        match key {
            Key::RequestTimeoutMs => put(&mut self.request.timeout_ms, number()),
            Key::RequestMaxResponseMb => put(&mut self.request.max_response_mb, number()),
            Key::RequestHttpVersion => put(
                &mut self.request.http_version,
                value.as_str().and_then(HttpVersion::parse),
            ),
            Key::RequestVerifySsl => put(&mut self.request.verify_ssl, value.as_bool()),
            Key::RequestFollowRedirects => put(&mut self.request.follow_redirects, value.as_bool()),
            Key::RequestMaxRedirects => put(
                &mut self.request.max_redirects,
                number().and_then(|n| u32::try_from(n).ok()),
            ),
            Key::RequestEncodeUrl => put(&mut self.request.encode_url, value.as_bool()),
            Key::RequestUseCookieJar => put(&mut self.request.use_cookie_jar, value.as_bool()),
            Key::RequestAllowOldTls => put(&mut self.request.allow_old_tls, value.as_bool()),
            Key::RequestAllowUnsafeRenegotiation => put(
                &mut self.request.allow_unsafe_renegotiation,
                value.as_bool(),
            ),
            Key::NetworkProxyMode => {
                put(&mut proxy.mode, value.as_str().and_then(ProxyMode::parse))
            }
            Key::NetworkProxyUrl => put(&mut proxy.url, text()),
            Key::NetworkProxyBypass => put(&mut proxy.bypass, text()),
            Key::NetworkProxyUseEnvironment => put(&mut proxy.use_environment, value.as_bool()),
            Key::NetworkProxyUsername => put(&mut proxy.username, text()),
            Key::NetworkProxyPassword => put(&mut proxy.password, secret_ref(value)),
            Key::NetworkExtraCaPath => put(&mut self.network.extra_ca_path, optional()),
            Key::ScriptTimeoutMs => put(&mut self.script.timeout_ms, number()),
            Key::ScriptMemoryMb => put(&mut self.script.memory_mb, number()),
            Key::HistorySaveResponses => put(&mut self.history.save_responses, value.as_bool()),
            Key::HistoryMaxEntries => put(&mut self.history.max_entries, number()),
            Key::UiTheme => put(&mut self.ui.theme, value.as_str().and_then(Theme::parse)),
            Key::UiResponsePosition => put(
                &mut self.ui.response_position,
                value.as_str().and_then(ResponsePosition::parse),
            ),
            Key::UiLayout => put(
                &mut self.ui.layout,
                value.as_object().map(|_| Layout::from_json(value)),
            ),
            Key::UiActiveWorkspaceId => put(&mut self.ui.active_workspace_id, optional()),
            Key::UiSnippet => put(&mut self.ui.snippet, value.as_object().cloned()),
            Key::UiShortcuts => put(&mut self.ui.shortcuts, value.as_object().cloned()),
            Key::FilesWorkingDirectory => put(&mut self.files.working_directory, optional()),
        }
    }

    /// The keys whose values differ between the two.
    pub fn changed_keys(&self, other: &Settings) -> Vec<Key> {
        Key::ALL
            .into_iter()
            .filter(|key| self.get(*key) != other.get(*key))
            .collect()
    }

    /// Where attachments are looked up: the folder that was chosen, else `files` inside the
    /// data folder.
    pub fn working_directory(&self, data_folder: &Path) -> PathBuf {
        match &self.files.working_directory {
            Some(chosen) => PathBuf::from(chosen),
            None => data_folder.join(DEFAULT_WORKING_DIRECTORY),
        }
    }
}

/// `null` is no password; `{"$secret": "<id>"}` names the row that holds it. A plain text is
/// refused: a password is never stored like that.
fn secret_ref(value: &Value) -> Option<Option<SecretRef>> {
    match value {
        Value::Null => Some(None),
        Value::Object(marker) if marker.len() == 1 => {
            let id = marker.get(SECRET_MARKER)?.as_str()?;
            Some(Some(SecretRef(id.to_owned())))
        }
        _ => None,
    }
}

fn object<const N: usize>(members: [(&'static str, Value); N]) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect::<Object>(),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::json::{parse, to_string};

    fn data_model() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/data-model.md");
        std::fs::read_to_string(path).unwrap()
    }

    /// The part of the document from the heading of section 13 to the next section.
    fn section_13(doc: &str) -> &str {
        let start = doc.find("\n## 13.").unwrap();
        let end = doc[start + 1..].find("\n## ").unwrap();
        &doc[start..start + 1 + end]
    }

    #[test]
    fn the_keys_are_those_of_data_model_section_13() {
        let doc = data_model();
        let table = section_13(&doc);
        let mut documented = Vec::new();
        for line in table.lines().filter(|line| line.starts_with("| `")) {
            let first_cell = line.split('|').nth(1).unwrap();
            let mut prefix = String::new();
            for name in first_cell.split('`').skip(1).step_by(2) {
                // `.bypass` after `network.proxy.url` means `network.proxy.bypass`.
                let key = match name.strip_prefix('.') {
                    Some(short) => format!("{prefix}.{short}"),
                    None => name.to_owned(),
                };
                prefix = key.rsplit_once('.').unwrap().0.to_owned();
                documented.push(key);
            }
        }
        let ours: Vec<&str> = Key::ALL.iter().map(|key| key.as_str()).collect();
        assert_eq!(documented, ours);
        for key in Key::ALL {
            assert_eq!(Key::parse(key.as_str()), Some(key));
        }
        assert_eq!(Key::parse("ui.unknown"), None);
    }

    #[test]
    fn first_values_are_those_of_the_document() {
        let settings = Settings::default();
        let stored: Vec<(Key, String)> = Key::ALL
            .into_iter()
            .map(|key| (key, settings.stored_text(key)))
            .collect();
        let expected = [
            (Key::RequestTimeoutMs, "0"),
            (Key::RequestMaxResponseMb, "50"),
            (Key::RequestHttpVersion, r#""auto""#),
            (Key::RequestVerifySsl, "true"),
            (Key::RequestFollowRedirects, "true"),
            (Key::RequestMaxRedirects, "10"),
            (Key::RequestEncodeUrl, "true"),
            (Key::RequestUseCookieJar, "true"),
            (Key::RequestAllowOldTls, "false"),
            (Key::RequestAllowUnsafeRenegotiation, "false"),
            (Key::NetworkProxyMode, r#""system""#),
            (Key::NetworkProxyUrl, r#""""#),
            (Key::NetworkProxyBypass, r#""""#),
            (Key::NetworkProxyUseEnvironment, "false"),
            (Key::NetworkProxyUsername, r#""""#),
            (Key::NetworkProxyPassword, "null"),
            (Key::NetworkExtraCaPath, "null"),
            (Key::ScriptTimeoutMs, "10000"),
            (Key::ScriptMemoryMb, "512"),
            (Key::HistorySaveResponses, "false"),
            (Key::HistoryMaxEntries, "5000"),
            (Key::UiTheme, r#""system""#),
            (Key::UiResponsePosition, r#""bottom""#),
            (
                Key::UiLayout,
                r#"{"sidebar":{"view":"items","open":true,"width":264},"right":{"view":null,"open":false,"width":300},"console":{"open":false,"height":240},"split":{"bottom":0.6,"right":0.5},"window":{"width":1280,"height":800}}"#,
            ),
            (Key::UiActiveWorkspaceId, "null"),
            (Key::UiSnippet, "{}"),
            (Key::UiShortcuts, "{}"),
            (Key::FilesWorkingDirectory, "null"),
        ];
        for ((key, text), (expected_key, expected_text)) in stored.iter().zip(expected) {
            assert_eq!((*key, text.as_str()), (expected_key, expected_text));
        }
        assert_eq!(stored.len(), expected.len());

        // The layout block of the document, number for number.
        let doc = data_model();
        let section = section_13(&doc);
        let start = section.find("```json\n").unwrap() + 8;
        let block = &section[start..start + section[start..].find("```").unwrap()];
        let documented = parse(block).unwrap();
        assert_eq!(Layout::from_json(&documented), Layout::default());
        let shape = |value: &Value| {
            to_string(value)
                .replace("0.60", "0.6")
                .replace("0.50", "0.5")
        };
        assert_eq!(shape(&documented), shape(&Layout::default().to_json()));

        let data = Path::new("/data");
        assert_eq!(settings.working_directory(data), Path::new("/data/files"));
    }

    #[test]
    fn every_setting_survives_storing() {
        let request = RequestSettings {
            timeout_ms: 30_000,
            max_response_mb: 5,
            http_version: HttpVersion::Http2,
            verify_ssl: false,
            follow_redirects: false,
            max_redirects: 3,
            encode_url: false,
            use_cookie_jar: false,
            allow_old_tls: true,
            allow_unsafe_renegotiation: true,
        };
        let network = NetworkSettings {
            proxy: ProxySettings {
                mode: ProxyMode::Manual,
                url: "http://proxy.example:3128".into(),
                bypass: "localhost, *.internal".into(),
                use_environment: true,
                username: "me".into(),
                password: Some(SecretRef("row-1".into())),
            },
            extra_ca_path: Some("/etc/ca.pem".into()),
        };
        let script = ScriptSettings {
            timeout_ms: 1,
            memory_mb: 64,
        };
        let history = HistorySettings {
            save_responses: true,
            max_entries: 10,
        };
        let ui = UiSettings {
            theme: Theme::Dark,
            response_position: ResponsePosition::Right,
            layout: Layout {
                sidebar: SidebarLayout {
                    view: SidebarView::History,
                    open: false,
                    width: 301.5,
                },
                right: RightLayout {
                    view: Some(RightView::Variables),
                    open: true,
                    width: 420.0,
                },
                console: ConsoleLayout {
                    open: true,
                    height: 180.0,
                },
                split: SplitLayout {
                    bottom: 0.333,
                    right: 0.71,
                },
                window: WindowLayout {
                    width: 1440.0,
                    height: 900.0,
                },
            },
            active_workspace_id: Some("w-2".into()),
            snippet: parse(r#"{"language":"php/Guzzle"}"#)
                .unwrap()
                .as_object()
                .cloned()
                .unwrap(),
            shortcuts: parse(r#"{"tab.new":null}"#)
                .unwrap()
                .as_object()
                .cloned()
                .unwrap(),
        };
        let files = FileSettings {
            working_directory: Some("/work".into()),
        };
        let settings = Settings {
            request,
            network,
            script,
            history,
            ui,
            files,
        };

        let first = Settings::default();
        assert_eq!(settings.changed_keys(&first), Key::ALL);
        let rows: Vec<(Key, String)> = Key::ALL
            .into_iter()
            .map(|key| (key, settings.stored_text(key)))
            .collect();
        let read = Settings::from_stored(rows.iter().map(|(key, text)| (key.as_str(), &**text)));
        assert_eq!(read, settings);
        assert_eq!(read.changed_keys(&settings), []);
        assert_eq!(
            settings.stored_text(Key::NetworkProxyPassword),
            r#"{"$secret":"row-1"}"#
        );
        assert_eq!(
            settings.working_directory(Path::new("/data")),
            Path::new("/work")
        );
    }

    #[test]
    fn odd_stored_values_read_as_the_first_value() {
        let rows = [
            ("ui.theme", r#""blue""#),
            ("ui.responsePosition", "1"),
            ("request.timeoutMs", "-5"),
            ("request.maxRedirects", "99999999999"),
            ("request.verifySsl", r#""yes""#),
            ("request.maxResponseMb", "1.5"),
            ("network.proxy.password", r#""plain text""#),
            ("network.proxy.mode", "{not json"),
            ("history.maxEntries", "null"),
            ("ui.layout", "[]"),
            ("from.a.newer.version", "true"),
            ("ui.activeWorkspaceId", r#""""#),
        ];
        assert_eq!(Settings::from_stored(rows), Settings::default());

        let mut settings = Settings::default();
        assert!(!settings.set(Key::UiTheme, &parse("null").unwrap()));
        assert!(settings.set(Key::UiTheme, &parse(r#""light""#).unwrap()));
        assert_eq!(settings.ui.theme, Theme::Light);
        assert_eq!(settings.changed_keys(&Settings::default()), [Key::UiTheme]);
    }

    #[test]
    fn a_layout_is_read_field_by_field() {
        let stored = parse(
            r#"{"sidebar":{"view":"files","open":false,"width":"wide"},"right":{"view":"comments","open":true,"width":1E3},
                "console":{"height":90},"split":{"bottom":7,"right":null},"window":{"width":300,"height":2000},"later":{}}"#,
        )
        .unwrap();
        let layout = Layout::from_json(&stored);
        // A view from a newer version: `items` on the left, closed on the right.
        assert_eq!(layout.sidebar.view, SidebarView::Items);
        assert!(!layout.sidebar.open);
        assert_eq!(layout.sidebar.width, 264.0);
        assert_eq!((layout.right.view, layout.right.open), (None, false));
        assert_eq!(layout.right.width, 1000.0);
        assert_eq!((layout.console.open, layout.console.height), (false, 90.0));
        assert_eq!((layout.split.bottom, layout.split.right), (7.0, 0.5));

        // Limits are applied to a copy; what was read stays as it is.
        let shown = layout.clamped();
        assert_eq!(shown.right.width, 560.0);
        assert_eq!(shown.console.height, 120.0);
        assert_eq!(shown.split.bottom, 1.0);
        assert_eq!((shown.window.width, shown.window.height), (960.0, 2000.0));
        assert_eq!(layout.window.width, 300.0);
        let tall_console = Layout {
            console: ConsoleLayout {
                open: true,
                height: 5000.0,
            },
            ..Layout::default()
        };
        assert_eq!(tall_console.clamped().console.height, 800.0 - 456.0);
        assert_eq!(Layout::default().clamped(), Layout::default());

        // A size that cannot be written as JSON is written as the first value.
        let mut broken = Layout::default();
        broken.sidebar.width = f32::NAN;
        broken.window.height = f32::INFINITY;
        assert_eq!(Layout::from_json(&broken.to_json()), Layout::default());
        // And it is never what the window is built from.
        broken.console.height = f32::NEG_INFINITY;
        broken.split.right = f32::NAN;
        broken.right.width = f32::NAN;
        assert_eq!(broken.clamped(), Layout::default());
    }

    /// Whatever numbers are stored, the layout that the window is built from is inside the
    /// limits of UI spec section 2, and reading never panics.
    #[test]
    fn any_stored_layout_is_shown_inside_the_limits() {
        let numbers = [
            "0",
            "-1",
            "1e400",
            "-1e400",
            "1E-400",
            "0.5",
            "119.99",
            "120",
            "219",
            "220",
            "480",
            "481",
            "279",
            "280",
            "560",
            "561",
            "959",
            "960",
            "599",
            "600",
            "1e39",
            "100000",
            "340282350000000000000000000000000000000",
            "-0",
            "0.0000001",
        ];
        for (n, first) in numbers.iter().enumerate() {
            for (m, second) in numbers.iter().enumerate() {
                let third = numbers[(n + m) % numbers.len()];
                let text = format!(
                    r#"{{"sidebar":{{"width":{first}}},"right":{{"width":{second}}},"console":{{"height":{third}}},
                        "split":{{"bottom":{second},"right":{first}}},"window":{{"width":{third},"height":{first}}}}}"#
                );
                let shown = Layout::from_json(&parse(&text).unwrap()).clamped();
                let inside =
                    |value: f32, (least, most): (f32, f32)| value >= least && value <= most;
                assert!(inside(shown.sidebar.width, Layout::SIDEBAR_WIDTH), "{text}");
                assert!(inside(shown.right.width, Layout::RIGHT_WIDTH), "{text}");
                assert!(shown.window.width >= Layout::MIN_WINDOW.0, "{text}");
                assert!(shown.window.height >= Layout::MIN_WINDOW.1, "{text}");
                assert!(shown.window.width.is_finite() && shown.window.height.is_finite());
                let most = (shown.window.height - Layout::CONSOLE_KEEPS_FREE)
                    .max(Layout::MIN_CONSOLE_HEIGHT);
                assert!(
                    inside(shown.console.height, (Layout::MIN_CONSOLE_HEIGHT, most)),
                    "{text}"
                );
                assert!(inside(shown.split.bottom, (0.0, 1.0)), "{text}");
                assert!(inside(shown.split.right, (0.0, 1.0)), "{text}");
                // What is shown can be stored and read again without a change.
                assert_eq!(Layout::from_json(&shown.to_json()), shown, "{text}");
            }
        }
    }

    #[test]
    fn the_biggest_numbers_survive_storing() {
        let mut settings = Settings::default();
        settings.request.timeout_ms = u64::MAX;
        settings.history.max_entries = u64::MAX - 1;
        settings.request.max_redirects = u32::MAX;
        let rows: Vec<(Key, String)> = Key::ALL
            .into_iter()
            .map(|key| (key, settings.stored_text(key)))
            .collect();
        let read = Settings::from_stored(rows.iter().map(|(key, text)| (key.as_str(), &**text)));
        assert_eq!(read, settings);
    }

    #[test]
    fn debug_output_shows_no_proxy_address() {
        let mut settings = Settings::default();
        settings.network.proxy.url = "http://me:hunter2@proxy.example".into();
        settings.network.proxy.username = "hunter2".into();
        let text = format!("{settings:?}");
        assert!(
            !text.contains("hunter2") && !text.contains("proxy.example"),
            "{text}"
        );
    }

    fn stored_value() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        let number = prop_oneof![
            any::<i64>().prop_map(|n| n.to_string()),
            any::<u64>().prop_map(|n| n.to_string()),
            any::<f64>()
                .prop_filter("finite", |f| f.is_finite())
                .prop_map(|f| format!("{f:e}")),
            "-?[0-9]{1,45}(\\.[0-9]{1,5})?(e-?[0-9]{1,4})?",
        ];
        let word = prop::sample::select(vec![
            "auto",
            "http1",
            "http2",
            "system",
            "manual",
            "none",
            "light",
            "dark",
            "bottom",
            "right",
            "items",
            "environments",
            "history",
            "code",
            "",
            "x",
            "{",
            "[1,",
            "nul",
        ]);
        let simple = prop_oneof![
            3 => number,
            2 => word.clone().prop_map(|word| format!("\"{word}\"")),
            1 => word.prop_map(str::to_owned),
            1 => prop::sample::select(vec!["true", "false", "null", "[]", "{}"]).prop_map(str::to_owned),
        ];
        let names = vec![
            "sidebar", "right", "console", "split", "window", "view", "open", "width", "height",
            "bottom", "other",
        ];
        simple.prop_recursive(3, 24, 5, move |inner| {
            prop::collection::vec((prop::sample::select(names.clone()), inner), 0..5).prop_map(
                |members| {
                    let members: Vec<String> = members
                        .iter()
                        .map(|(name, value)| format!("\"{name}\":{value}"))
                        .collect();
                    format!("{{{}}}", members.join(","))
                },
            )
        })
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig {
            cases: std::env::var("CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(2_000),
            failure_persistence: None,
            ..proptest::prelude::ProptestConfig::default()
        })]

        /// Whatever stands in the table, the app starts with settings it can use: reading
        /// does not panic, and what was read is stored and read again as the same.
        #[test]
        fn any_stored_rows_give_settings_that_can_be_used(
            rows in proptest::collection::vec((0..=Key::ALL.len(), stored_value()), 0..40),
        ) {
            let rows: Vec<(&str, String)> = rows
                .into_iter()
                .map(|(key, text)| (Key::ALL.get(key).map_or("no.such.key", |key| key.as_str()), text))
                .collect();
            let read = Settings::from_stored(rows.iter().map(|(key, text)| (*key, &**text)));
            let _ = format!("{read:?}");
            let stored: Vec<(Key, String)> = Key::ALL
                .into_iter()
                .map(|key| (key, read.stored_text(key)))
                .collect();
            let again =
                Settings::from_stored(stored.iter().map(|(key, text)| (key.as_str(), &**text)));
            proptest::prop_assert_eq!(&again, &read);
            let shown = read.ui.layout.clamped();
            proptest::prop_assert_eq!(shown.clamped(), shown);
            let sizes = [
                shown.sidebar.width,
                shown.right.width,
                shown.console.height,
                shown.window.width,
                shown.window.height,
                shown.split.bottom,
                shown.split.right,
            ];
            proptest::prop_assert!(sizes.iter().all(|size| size.is_finite() && *size >= 0.0));
        }
    }
}
