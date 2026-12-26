//! The OAuth 2.0 tokens that are kept (FR-AUTH-04): the list that the form of an authorization
//! offers, and the dialog "Manage tokens".

use api_core::error::AppError;
use api_store::{SavedToken, SecretText, StoreEvent, now_ms};
use api_ui_kit::focus::Move;
use api_ui_kit::icon;
use api_ui_kit::layout::{Center, Element, boxed, column, row, scroll};
use api_ui_kit::widget::button::{icon_button, line, primary};
use api_ui_kit::widget::dialog::dialog;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::tooltip::tooltip;
use iced::Task;
use iced::advanced::widget::Id;

use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::settings::setting;
use crate::store::{self, Bridge};
use crate::toasts::New;
use crate::words;

pub const DONE: &str = "tokens-done";
const LIST: &str = "tokens-list";
const WIDTH: f32 = 560.0;
/// More tokens than fit in this height scroll.
const HEIGHT: f32 = 320.0;

pub fn copy_id(id: &str) -> String {
    format!("tokens-copy-{id}")
}

pub fn delete_id(id: &str) -> String {
    format!("tokens-delete-{id}")
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// `None` until the store has answered.
    all: Option<Vec<SavedToken>>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Read(Result<Vec<SavedToken>, AppError>),
    Open,
    Close,
    Copy(String),
    Copied(Result<Hidden<SecretText>, AppError>),
    Delete(String),
    /// The user said yes.
    Deleted(String),
    /// A change has reached the store, or not. Its event brings the new list.
    Kept(Result<(), AppError>),
}

/// How long a token is still good for, and what comes then.
pub fn lifetime(token: &SavedToken, now: i64) -> String {
    match token.expires_at {
        None => "No end given".to_owned(),
        Some(end) if end > now => {
            let seconds = u64::try_from((end - now) / 1_000).unwrap_or_default();
            format!("Expires in {}", words::time_span(seconds))
        }
        Some(_) if token.renews => "Expired, renewed with the next request".to_owned(),
        Some(_) => "Expired".to_owned(),
    }
}

impl State {
    pub fn first_focus(&self) -> Move {
        Move::To(Id::from(DONE))
    }

    pub fn all(&self) -> Option<&[SavedToken]> {
        self.all.as_deref()
    }

    pub fn read(&self, store: &Bridge) -> Task<Msg> {
        store::ask(store.handle().tokens(store.workspace()), Msg::Read)
    }

    pub fn on_event(&self, event: &StoreEvent, store: &Bridge) -> Task<Msg> {
        let is_news = match event {
            StoreEvent::TokensChanged { workspace_id } => workspace_id == store.workspace(),
            // A reset of the secrets deletes the tokens too.
            StoreEvent::SecretsChanged(_) | StoreEvent::Restarted => true,
            _ => false,
        };
        match is_news {
            true => self.read(store),
            false => Task::none(),
        }
    }
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge) -> Step<Msg> {
    match msg {
        Msg::Read(Ok(all)) => state.all = Some(all),
        Msg::Open => state.open = true,
        Msg::Close => state.open = false,
        Msg::Copy(id) => {
            let text = store.handle().token_text(id);
            return Step::task(store::ask(text, |text| Msg::Copied(text.map(Hidden))));
        }
        Msg::Copied(Ok(text)) => {
            let text = text.into_inner().as_str().to_owned();
            return Step::task(iced::clipboard::write(text))
                .with(Effect::Toast(New::info("Copied")));
        }
        Msg::Delete(id) => {
            let token = state.all().unwrap_or_default().iter().find(|t| t.id == id);
            if let Some(token) = token {
                let name = Hidden(token.name.clone());
                return Step::effect(Effect::Dialog(Dialog::DeleteToken { id, name }));
            }
        }
        Msg::Deleted(id) => {
            let deleted = store.handle().remove_token(id);
            return Step::task(store::ask(deleted, Msg::Kept))
                .with(Effect::Focus(state.first_focus()));
        }
        Msg::Kept(Ok(())) => {}
        Msg::Read(Err(error)) | Msg::Copied(Err(error)) | Msg::Kept(Err(error)) => {
            return Step::effect(Effect::Failed(error));
        }
    }
    Step::none()
}

fn entry(token: &SavedToken, now: i64) -> Element<'_, Msg> {
    let facts = [
        lifetime(token, now),
        token.token_type.clone(),
        token.scope.clone().unwrap_or_default(),
    ];
    let facts: Vec<String> = facts.into_iter().filter(|text| !text.is_empty()).collect();
    let copy = icon_button(icon::COPY, 14.0, false)
        .id(copy_id(&token.id))
        .on_press(Msg::Copy(token.id.clone()));
    let delete = icon_button(icon::TRASH_2, 14.0, false)
        .id(delete_id(&token.id))
        .on_press(Msg::Delete(token.id.clone()));
    let controls = row![tooltip(copy, "Copy token"), tooltip(delete, "Delete")]
        .spacing(4)
        .align_y(Center);
    setting(token.name.clone(), facts.join(" · "), controls)
}

pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    if !state.open {
        return None;
    }
    let now = now_ms();
    let body: Element<'_, Msg> = match state.all() {
        None => column![].into(),
        Some([]) => empty_note("No saved tokens", []),
        Some(all) => {
            let mut rows = column![];
            for (index, token) in all.iter().enumerate() {
                if index > 0 {
                    rows = rows.push(line(false));
                }
                rows = rows.push(entry(token, now));
            }
            let rows = boxed(rows).padding(api_ui_kit::layout::Padding::ZERO.right(14));
            boxed(scroll(LIST, rows)).max_height(HEIGHT).into()
        }
    };
    let shown = dialog("Manage tokens", Msg::Close)
        .width(WIDTH)
        .body(body)
        .button(primary("Done").id(DONE).on_press(Msg::Close));
    Some(shown.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_says_what_becomes_of_it() {
        let token = |expires_at, renews| SavedToken {
            id: "1".into(),
            name: "CRM".into(),
            token_type: String::new(),
            scope: None,
            expires_at,
            obtained_at: 0,
            renews,
        };
        let now = 1_000_000;
        assert_eq!(lifetime(&token(None, false), now), "No end given");
        let good = token(Some(now + 1_800_000), true);
        assert_eq!(lifetime(&good, now), "Expires in 30 minutes");
        assert_eq!(lifetime(&token(Some(now), false), now), "Expired");
        let renews = "Expired, renewed with the next request";
        assert_eq!(lifetime(&token(Some(1), true), now), renews);
    }
}
