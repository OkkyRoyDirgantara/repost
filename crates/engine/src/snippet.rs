//! The request for the Code panel (FR-GEN-01): what a send would write now, made by the same
//! code, in the form that the snippets of `api_scripts` are made from.

use std::path::Path;
use std::sync::Arc;

use api_core::error::AppError;
use api_core::vars::{Scopes, Variable};
use api_scripts::snippets::{
    Login, LoginKind, SnippetBody, SnippetPart, SnippetPartValue, SnippetRequest,
};
use bytes::Bytes;

use crate::auth::AuthParams;
use crate::auth::ntlm::Account;
use crate::context::ExecutionContext;
use crate::failure::{app_error, without_secrets};
use crate::http::body::{Body, FormPart, PartValue, Segment, guess_type};
use crate::http::builder::{Hop, is_pruned};
use crate::http::error::{EngineError, ErrorKind, Stage};
use crate::http::header::{Field, Origin};
use crate::http::{self, Request};
use crate::mask::{MASK, Masker};
use crate::plan::{self, Around};
use crate::send::{Engine, is_login};

/// The switch "Show secret values".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowSecrets {
    /// Dots stand in place of every secret, as in the Console.
    /// [`SnippetRequest::has_hidden_values`] tells whether there are any.
    Masked,
    Shown,
}

impl Engine {
    /// The request that [`Engine::send`] would send now, for `api_scripts::snippets::Snippets`.
    /// Nothing is sent and no script runs.
    ///
    /// Its headers are those of the user, of the authorization and of the cookie jar, and the
    /// automatic `Content-Type`. The other automatic headers, such as `User-Agent`, are the
    /// business of the program that runs the snippet. Digest and NTLM answer a question of the
    /// server, so they are in [`SnippetRequest::login`].
    pub async fn snippet_request(
        &self,
        ctx: &ExecutionContext,
        secrets: ShowSecrets,
    ) -> Result<SnippetRequest, AppError> {
        let plan = plan::plan(ctx, &Around::default()).map_err(|e| app_error(&e))?;
        let request = &plan.request;
        let hide = |e: EngineError| app_error(&without_secrets(e, &Masker::new(&plan.secrets)));
        let (hop, _) = self.http().prepare(request).await.map_err(hide)?;
        let login = plan.auth.as_ref().and_then(|(kind, p)| login(kind, p));
        let is_kept = |field: &&Field| match field.origin {
            Origin::User => true,
            Origin::Auth => login.is_none() || !field.is("authorization"),
            Origin::Automatic => {
                ["content-type", "cookie", "authorization"].contains(&&*field.name.to_lowercase())
            }
        };
        let fields: Vec<&Field> = hop.headers.iter().filter(is_kept).collect();
        let headers = fields.iter().map(|f| (f.name.clone(), f.text()));
        let mut out = SnippetRequest {
            method: hop.method.clone(),
            url: hop.target.absolute(),
            headers: headers.collect(),
            body: body(request, &hop).map_err(hide)?,
            login,
        };
        if secrets == ShowSecrets::Shown {
            return Ok(out);
        }

        let masker = Masker::new(plan.secrets.iter().chain(&hop.signed.values));
        let keys = [&hop.signed.query_keys[..], &plan.known.query_keys].concat();
        out.url = masker.url(&out.url, &keys);
        for ((name, value), field) in out.headers.iter_mut().zip(&fields) {
            let is_known = is_login(field) || plan.known.header(name);
            *value = masker.header(name, value, is_known);
        }
        let has_short = |text: &str| {
            let mut short = plan.secrets.iter().filter(|s| Masker::is_short(s));
            short.any(|secret| text.contains(secret.as_str()))
        };
        if let Some(login) = &mut out.login {
            login.password = MASK.to_owned();
            for text in [&mut login.username, &mut login.domain] {
                if has_short(text) {
                    *text = MASK.to_owned();
                }
            }
        }
        if let (SnippetBody::UrlEncoded(rows), Some(_)) = (&mut out.body, &hop.signed.form) {
            let keys = [&hop.signed.form_keys[..], &plan.known.form_keys].concat();
            for (_, value) in rows.iter_mut().filter(|(key, _)| keys.contains(key)) {
                *value = MASK.to_owned();
            }
        } else if !matches!(out.body, SnippetBody::None | SnippetBody::File(_))
            && plan.secrets.iter().any(|secret| Masker::is_short(secret))
        {
            // Nobody searches for these, so the body is filled in again without them.
            let again = Request {
                body: plan::plan(&without_values(ctx), &Around::default())
                    .map_err(|e| app_error(&e))?
                    .request
                    .body,
                auth: None,
                ..request.clone()
            };
            let (hop, _) = self.http().prepare(&again).await.map_err(hide)?;
            out.body = body(&again, &hop).map_err(hide)?;
        }
        Ok(out.hide(|text| masker.text(text)))
    }
}

/// Dots in place of the value of every secret variable.
fn without_values(ctx: &ExecutionContext) -> ExecutionContext {
    let hide = |rows: &Arc<[Variable]>| -> Arc<[Variable]> {
        let hide = |row: &Variable| Variable {
            value: if row.secret { MASK } else { &row.value }.to_owned(),
            ..row.clone()
        };
        rows.iter().map(hide).collect()
    };
    let mut ctx = ctx.clone();
    ctx.scopes = Scopes {
        local: hide(&ctx.scopes.local),
        data: hide(&ctx.scopes.data),
        environment: hide(&ctx.scopes.environment),
        collection: hide(&ctx.scopes.collection),
        globals: hide(&ctx.scopes.globals),
    };
    ctx
}

/// The logins that begin with a refusal of the server. Without a second request there is none.
fn login(kind: &str, params: &AuthParams) -> Option<Login> {
    if params.is_set("disableRetryRequest") {
        return None;
    }
    match kind {
        "digest" if params.is_set("username") => Some(Login {
            kind: LoginKind::Digest,
            username: params.text("username").into_owned(),
            password: params.text("password").into_owned(),
            domain: String::new(),
        }),
        "ntlm" => {
            let account = Account::from_params(params);
            Some(Login {
                kind: LoginKind::Ntlm,
                username: account.username,
                password: account.password,
                domain: account.domain,
            })
        }
        _ => None,
    }
}

/// `hop` is made from `request`. A text goes on as it is sent. A file is only named, so it can
/// be missing on this computer.
fn body(request: &Request, hop: &Hop) -> http::Result<SnippetBody> {
    if is_pruned(request) {
        return Ok(SnippetBody::None);
    }
    Ok(match &request.body {
        Body::None => SnippetBody::None,
        Body::UrlEncoded(rows) => {
            SnippetBody::UrlEncoded(hop.signed.form.as_ref().unwrap_or(rows).clone())
        }
        Body::FormData(parts) => {
            let parts: http::Result<Vec<_>> = parts.iter().map(part).collect();
            SnippetBody::FormData(parts?)
        }
        Body::File(path) => SnippetBody::File(path.clone()),
        Body::GraphQl {
            query: Some(query),
            operation_name,
            variables,
        } => SnippetBody::GraphQl {
            query: query.clone(),
            operation_name: operation_name.clone(),
            variables: variables.clone(),
        },
        Body::Raw { .. } | Body::Bytes(_) | Body::GraphQl { .. } => {
            let mut all = Vec::new();
            for segment in &hop.body.segments {
                if let Segment::Bytes(bytes) = segment {
                    all.extend_from_slice(bytes);
                }
            }
            SnippetBody::Raw(utf8(all.into())?)
        }
    })
}

fn part(part: &FormPart) -> http::Result<SnippetPart> {
    let guess = |path: &Path| guess_type(&path.to_string_lossy());
    let binary = "application/octet-stream";
    let (value, guess) = match &part.value {
        PartValue::Text(text) => (SnippetPartValue::Text(text.clone()), None),
        PartValue::Bytes(bytes) => (SnippetPartValue::Text(utf8(bytes.clone())?), Some(binary)),
        PartValue::Files(paths) => {
            let guess = paths.first().and_then(|path| guess(path));
            (SnippetPartValue::Files(paths.clone()), guess)
        }
    };
    Ok(SnippetPart {
        name: part.name.clone(),
        value,
        content_type: part.content_type.clone().or(guess.map(str::to_owned)),
    })
}

fn utf8(bytes: Bytes) -> http::Result<String> {
    String::from_utf8(bytes.into()).map_err(|_| {
        EngineError::new(
            Stage::Prepare,
            ErrorKind::InvalidInput,
            "The body of this request has binary data in it, which a snippet can't show. Choose \
             a file instead.",
        )
    })
}
