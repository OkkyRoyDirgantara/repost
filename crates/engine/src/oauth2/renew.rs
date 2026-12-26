//! Renews a token that has expired before the request that uses it is sent (FR-AUTH-04).
//!
//! Many requests can use one token. Only one of them renews it, the others wait for that one:
//! many servers take a refresh token once, and lock the user out when it comes again.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use api_core::json::{self, Object, Value};
use api_core::model::parts::set_attribute;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{Client, NewToken, TokenError, token_item};
use crate::context::ExecutionContext;
use crate::event::{EngineEvent, TokenEvent};
use crate::plan::{self, ExtraParam};
use crate::send::{Engine, now_ms};

/// A token that ends this soon could be too old when it arrives.
const MARGIN_MS: i64 = 10_000;
/// The request of the user waits meanwhile.
const LIMIT_MS: u64 = 30_000;

/// What is needed to renew a token, next to its refresh token. The variables in it had their
/// values when the token was given, so another environment changes nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct Renewal {
    pub(super) url: String,
    pub(super) client_id: String,
    pub(super) client_secret: String,
    pub(super) in_body: bool,
    pub(super) extra: Vec<ExtraParam>,
}

/// The token of a request, when it can be renewed.
#[derive(Clone, PartialEq, Eq)]
pub struct RenewableToken {
    /// The same for every request that uses this token.
    pub id: String,
    /// For messages.
    pub name: String,
    pub refresh_token: String,
    pub renewal: Renewal,
    /// Unix times in milliseconds.
    pub expires_at: i64,
    pub obtained_at: i64,
}

impl fmt::Debug for Renewal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Renewal(..)")
    }
}

impl fmt::Debug for RenewableToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenewableToken")
            .field("id", &self.id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

fn members<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (name, value) in members {
        object.set(name, value);
    }
    Value::Object(object)
}

impl Renewal {
    /// To keep it next to the token. It holds the secret of the client.
    pub fn to_json(&self) -> String {
        let extra = self.extra.iter().map(|row| {
            members([
                ("key", Value::string(&*row.key)),
                ("value", Value::string(&*row.value)),
                ("sendAs", Value::string(&*row.send_as)),
            ])
        });
        json::to_string(&members([
            ("url", Value::string(&*self.url)),
            ("clientId", Value::string(&*self.client_id)),
            ("clientSecret", Value::string(&*self.client_secret)),
            ("inBody", Value::Bool(self.in_body)),
            ("params", Value::Array(extra.collect())),
        ]))
    }

    /// `None` for a text that is not from [`Self::to_json`].
    pub fn from_json(text: &str) -> Option<Self> {
        let value = json::parse(text).ok()?;
        let text = |value: &Value, key: &str| Some(value.get(key)?.as_str()?.to_owned());
        let extra = value.get("params")?.as_array()?.iter().map(|row| {
            Some(ExtraParam {
                key: text(row, "key")?,
                value: text(row, "value")?,
                send_as: text(row, "sendAs")?,
            })
        });
        Some(Self {
            url: text(&value, "url")?,
            client_id: text(&value, "clientId")?,
            client_secret: text(&value, "clientSecret")?,
            in_body: value.get("inBody")?.as_bool()?,
            extra: extra.collect::<Option<_>>()?,
        })
    }
}

/// The newest of a token that this process knows. The store may still be writing it.
struct Newest {
    access_token: String,
    token_type: String,
    refresh_token: String,
    expires_at: Option<i64>,
    obtained_at: i64,
}

/// One place for each token. Whoever renews it holds the lock.
#[derive(Default)]
pub(crate) struct Renewed(HashMap<String, Arc<tokio::sync::Mutex<Option<Newest>>>>);

fn has_expired(expires_at: Option<i64>, now: i64) -> bool {
    expires_at.is_some_and(|end| end.saturating_sub(MARGIN_MS) <= now)
}

fn put(ctx: &mut ExecutionContext, access_token: &str, token_type: &str) {
    if let Some(block) = plan::auth_object_mut(ctx) {
        set_attribute(block, "oauth2", "accessToken", Value::string(access_token));
        if !token_type.is_empty() {
            set_attribute(block, "oauth2", "tokenType", Value::string(token_type));
        }
    }
}

impl Engine {
    /// Puts the newest token into the request, and renews it before that when it has expired.
    /// Answers with a warning when that did not work: the request is sent all the same, because
    /// only the server knows whether it still takes the old one.
    pub(crate) async fn renew_if_expired(
        &self,
        ctx: &mut ExecutionContext,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
    ) -> Option<String> {
        let mut token = ctx.token.take()?;
        let place = self
            .renewed()
            .0
            .entry(token.id.clone())
            .or_default()
            .clone();
        let mut newest = tokio::select! {
            biased;
            () = cancel.cancelled() => return None,
            newest = place.lock() => newest,
        };
        let mut expires_at = Some(token.expires_at);
        if let Some(newest) = &*newest
            && newest.obtained_at > token.obtained_at
        {
            put(ctx, &newest.access_token, &newest.token_type);
            token.refresh_token.clone_from(&newest.refresh_token);
            token.obtained_at = newest.obtained_at;
            expires_at = newest.expires_at;
        }
        // A clock that was set back must not make the new token look like the older one.
        let now = now_ms();
        let obtained_at = now.max(token.obtained_at.saturating_add(1));
        if !has_expired(expires_at, now) {
            return None;
        }
        let reason = match self.renew(ctx, &token, out, cancel).await {
            Ok(given) => {
                put(ctx, &given.access_token, &given.token_type);
                *newest = Some(Newest {
                    access_token: given.access_token.clone(),
                    token_type: given.token_type.clone(),
                    refresh_token: given.refresh_token.clone().unwrap_or(token.refresh_token),
                    expires_at: given.expires_at(obtained_at),
                    obtained_at,
                });
                let event = TokenEvent::Renewed {
                    id: token.id,
                    token: Box::new(given),
                    obtained_at,
                };
                let _ = out.send(EngineEvent::Token(event)).await;
                return None;
            }
            // Then the request is cancelled too.
            Err(TokenError::Cancelled) => return None,
            Err(TokenError::TimedOut) => "The server did not answer in time.".to_owned(),
            Err(TokenError::Failed(error)) => error.message,
        };
        let warning = format!(
            "The token \"{}\" has expired and could not be renewed, so the request is sent with \
             the old one. {reason}",
            token.name
        );
        let event = TokenEvent::Failed { name: token.name };
        let _ = out.send(EngineEvent::Token(event)).await;
        Some(warning)
    }

    async fn renew(
        &self,
        ctx: &ExecutionContext,
        token: &RenewableToken,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
    ) -> Result<NewToken, TokenError> {
        let renewal = &token.renewal;
        let client = Client {
            id: &renewal.client_id,
            secret: &renewal.client_secret,
            in_body: renewal.in_body,
        };
        let fields = [
            ("grant_type", "refresh_token".to_owned()),
            ("refresh_token", token.refresh_token.clone()),
        ];
        let item = token_item(ctx, &renewal.url, &client, true, &fields, &renewal.extra);
        let mut secrets = vec![token.refresh_token.clone(), renewal.client_secret.clone()];
        secrets.extend(renewal.extra.iter().map(|row| row.value.clone()));
        secrets.retain(|secret| !secret.is_empty());
        let mut ctx = ctx.clone();
        let limit = &mut ctx.settings.request.timeout_ms;
        *limit = match *limit {
            0 => LIMIT_MS,
            shorter => shorter.min(LIMIT_MS),
        };
        self.ask_for_token(&ctx, item, secrets, out, cancel).await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn what_is_kept_is_read_again() {
        let renewal = Renewal {
            url: "https://a/token?x=\"1\"".into(),
            client_id: "id".into(),
            client_secret: "s\u{e4}cret\n".into(),
            in_body: true,
            extra: vec![ExtraParam {
                key: "audience".into(),
                value: "api".into(),
                send_as: "request_header".into(),
            }],
        };
        assert!(Renewal::from_json(&renewal.to_json()) == Some(renewal));
        for other in ["", "{}", "null", r#"{"url":"a"}"#] {
            assert!(Renewal::from_json(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_token_is_renewed_shortly_before_its_end() {
        assert!(!has_expired(None, i64::MAX));
        assert!(!has_expired(Some(100_000), 0));
        assert!(!has_expired(Some(100_000), 89_999));
        assert!(has_expired(Some(100_000), 90_000));
        assert!(has_expired(Some(100_000), 200_000));
        assert!(has_expired(Some(i64::MIN), 0));
    }
}
