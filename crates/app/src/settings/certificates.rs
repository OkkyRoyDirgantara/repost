//! The page Certificates of Settings: more certificate authorities, and the client certificates
//! that servers ask for, one for each host.
//!
//! The app keeps the places of the files and reads them for every connection. It takes a place
//! only from the file dialog.

use std::path::{Path, PathBuf};
use std::time::Instant;

use api_core::error::AppError;
use api_core::json::Value;
use api_core::settings::{Key, Settings};
use api_store::{Certificate, CertificateFiles, CertificateInput, Passphrase, SecretText};
use api_ui_kit::focus::Move;
use api_ui_kit::icon;
use api_ui_kit::layout::{Center, Element, Fill, boxed, column, row};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{icon_button, line, link, primary, secondary, segmented, toggle};
use api_ui_kit::widget::dialog::{form, form_heading, form_row, form_row_with_help};
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::tooltip::tooltip;
use iced::Task;
use iced::advanced::widget::Id;

use super::{setting, shown_place};
use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::grant::Picked;
use crate::private::Hidden;
use crate::store::{self, Bridge};
use crate::toasts;

pub const CHOOSE_CA: &str = "settings-ca-choose";
pub const FORGET_CA: &str = "settings-ca-forget";
pub const ADD: &str = "settings-certificate-add";
pub const HOST: &str = "settings-certificate-host";
pub const PORT: &str = "settings-certificate-port";
pub const KIND: &str = "settings-certificate-kind";
pub const PASSPHRASE: &str = "settings-certificate-passphrase";
pub const FORGET: &str = "settings-certificate-forget";
pub const CANCEL: &str = "settings-certificate-cancel";
pub const SAVE: &str = "settings-certificate-save";

const NONE: &str = "No client certificates";
const NO_HOST: &str = "Enter the name of the host";
const NO_PORT: &str = "The port is a number from 1 to 65535";
const NO_FILES: &str = "Choose the certificate and its key";
const NO_PFX: &str = "Choose the PFX file";
const TWICE: &str = "There is a certificate for this host and port already";

/// What a chosen file is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum File {
    Ca,
    Certificate,
    Key,
    Pfx,
}

impl File {
    /// The title of the file dialog.
    pub fn title(self) -> &'static str {
        match self {
            Self::Ca => "Choose CA certificates",
            Self::Certificate => "Choose a certificate",
            Self::Key => "Choose the key of the certificate",
            Self::Pfx => "Choose a PFX file",
        }
    }
}

/// The ID of the button that chooses this file.
pub fn choose_id(file: File) -> String {
    match file {
        File::Ca => CHOOSE_CA.to_owned(),
        other => format!("settings-certificate-choose-{other:?}"),
    }
}

pub fn enable_id(id: &str) -> String {
    format!("settings-certificate-enable-{id}")
}

pub fn edit_id(id: &str) -> String {
    format!("settings-certificate-edit-{id}")
}

pub fn remove_id(id: &str) -> String {
    format!("settings-certificate-remove-{id}")
}

type All = Result<Hidden<Vec<Certificate>>, AppError>;

#[derive(Debug, Clone)]
pub enum Msg {
    Read(All),
    Choose(File),
    Picked(File, Hidden<Picked>),
    ForgetCa,
    Add,
    Edit(String),
    Enable(String, bool),
    /// Ask whether to remove this one.
    Remove(String),
    /// The answer was yes.
    Removed(String),
    Host(Hidden<Action>),
    Port(Hidden<Action>),
    Passphrase(Hidden<Action>),
    /// Save without the stored passphrase.
    Forget,
    /// Whether the certificate and the key are in one file.
    Pfx(bool),
    Cancel,
    Save,
    Saved(All),
}

#[derive(Debug, Default)]
pub struct State {
    /// `None` until the store has answered.
    all: Option<Hidden<Vec<Certificate>>>,
    /// The certificate that is being entered.
    form: Option<Form>,
}

#[derive(Default)]
struct Form {
    /// `None` for a new one.
    id: Option<String>,
    host: Field,
    port: Field,
    is_pfx: bool,
    certificate: Option<PathBuf>,
    key: Option<PathBuf>,
    pfx: Option<PathBuf>,
    /// Only what is typed now. A stored passphrase is never shown.
    passphrase: Field,
    has_passphrase: bool,
    enabled: bool,
    problem: Option<&'static str>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form").finish_non_exhaustive()
    }
}

/// What was typed as the host. It may be a whole address, which can name the port as well.
fn host_and_port(text: &str) -> (&str, Option<&str>) {
    let text = text.trim();
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    let text = text.split(['/', '?', '#']).next().unwrap_or_default();
    let text = text.rsplit_once('@').map_or(text, |(_, rest)| rest);
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']').unwrap_or((rest, ""));
        return (host, after.strip_prefix(':'));
    }
    match text.split_once(':') {
        Some((host, port)) if !port.contains(':') => (host, Some(port)),
        _ => (text, None),
    }
}

impl Form {
    fn of(stored: &Certificate) -> Self {
        let mut form = Self {
            id: Some(stored.id.clone()),
            host: Field::new(&*stored.host),
            port: Field::new(stored.port.map(|p| p.to_string()).unwrap_or_default()),
            has_passphrase: stored.passphrase.is_some(),
            enabled: stored.enabled,
            ..Self::default()
        };
        match stored.files.clone() {
            CertificateFiles::Pem { certificate, key } => {
                (form.certificate, form.key) = (Some(certificate), Some(key));
            }
            CertificateFiles::Pfx(file) => (form.is_pfx, form.pfx) = (true, Some(file)),
        }
        form
    }

    /// What goes to the store, or what is missing.
    fn input(&self, all: &[Certificate]) -> Result<CertificateInput, &'static str> {
        let (host, port_there) = host_and_port(self.host.value());
        if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err(NO_HOST);
        }
        let port = match self.port.value().trim() {
            "" => port_there.unwrap_or_default(),
            typed => typed,
        };
        let port: Option<u16> = match port {
            "" => None,
            typed => Some(typed.parse().ok().filter(|p| *p > 0).ok_or(NO_PORT)?),
        };
        let files = if self.is_pfx {
            CertificateFiles::Pfx(self.pfx.clone().ok_or(NO_PFX)?)
        } else {
            match (self.certificate.clone(), self.key.clone()) {
                (Some(certificate), Some(key)) => CertificateFiles::Pem { certificate, key },
                _ => return Err(NO_FILES),
            }
        };
        let is_same = |other: &Certificate| {
            other.host.eq_ignore_ascii_case(host)
                && other.port.unwrap_or(443) == port.unwrap_or(443)
        };
        if all
            .iter()
            .any(|c| Some(&c.id) != self.id.as_ref() && is_same(c))
        {
            return Err(TWICE);
        }
        let passphrase = match self.passphrase.value() {
            "" if self.has_passphrase => Passphrase::Keep,
            typed => Passphrase::Set(SecretText::new(typed)),
        };
        Ok(CertificateInput {
            host: host.to_owned(),
            port,
            files,
            passphrase,
            enabled: self.enabled,
        })
    }
}

impl State {
    /// Asks the store for the certificates.
    pub fn read(store: &Bridge) -> Task<Msg> {
        store::ask(store.handle().certificates(), |all| {
            Msg::Read(all.map(Hidden))
        })
    }

    pub fn has_form(&self) -> bool {
        self.form.is_some()
    }

    fn all(&self) -> &[Certificate] {
        self.all.as_ref().map_or(&[], |all| all.0.as_slice())
    }

    fn find(&self, id: &str) -> Option<&Certificate> {
        self.all().iter().find(|certificate| certificate.id == id)
    }

    /// Closes the form. The keyboard goes back to the button that opened it.
    fn leave(&mut self) -> Step<Msg> {
        let Some(form) = self.form.take() else {
            return Step::none();
        };
        let from = form.id.map_or(ADD.to_owned(), |id| edit_id(&id));
        Step::effect(Effect::Focus(Move::To(Id::from(from))))
    }

    fn open(&mut self, form: Form) -> Step<Msg> {
        self.form = Some(form);
        Step::effect(Effect::Focus(Move::To(Id::from(HOST))))
    }

    fn picked(&mut self, file: File, picked: Picked) -> Step<Msg> {
        let path = match picked {
            Picked::Granted(path) => path.real_path().to_owned(),
            Picked::Refused(why) => {
                return Step::effect(Effect::Toast(toasts::New::danger(why.message())));
            }
            Picked::Cancelled => return Step::none(),
        };
        if file == File::Ca {
            let Some(path) = path.to_str() else {
                return Step::effect(Effect::Toast(toasts::New::danger(
                    "The name of this file can't be stored",
                )));
            };
            let path = Hidden(Value::string(path));
            return Step::effect(Effect::Setting(Key::NetworkExtraCaPath, path));
        }
        if let Some(form) = &mut self.form {
            let place = match file {
                File::Certificate => &mut form.certificate,
                File::Key => &mut form.key,
                File::Pfx | File::Ca => &mut form.pfx,
            };
            *place = Some(path);
            form.problem = None;
        }
        Step::none()
    }
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge, now: Instant) -> Step<Msg> {
    let read = |all: Result<Vec<Certificate>, AppError>| Msg::Read(all.map(Hidden));
    match msg {
        Msg::Read(Ok(all)) => state.all = Some(all),
        Msg::Read(Err(error)) | Msg::Saved(Err(error)) => {
            return Step::effect(Effect::Failed(error));
        }
        Msg::Choose(file) => return Step::effect(Effect::ChooseCertificate(file)),
        Msg::Picked(file, picked) => return state.picked(file, picked.into_inner()),
        Msg::ForgetCa => {
            let none = Hidden(Value::Null);
            return Step::effect(Effect::Setting(Key::NetworkExtraCaPath, none));
        }
        Msg::Add => {
            return state.open(Form {
                enabled: true,
                ..Form::default()
            });
        }
        Msg::Edit(id) => {
            if let Some(form) = state.find(&id).map(Form::of) {
                return state.open(form);
            }
        }
        Msg::Enable(id, on) => {
            let changed = store.handle().enable_certificate(id, on);
            return Step::task(store::ask(changed, read));
        }
        Msg::Remove(id) => {
            if let Some(certificate) = state.find(&id) {
                let host = Hidden(certificate.host.clone());
                return Step::effect(Effect::Dialog(Dialog::RemoveCertificate { id, host }));
            }
        }
        Msg::Removed(id) => {
            let removed = store.handle().remove_certificate(id);
            return Step::task(store::ask(removed, read))
                .with(Effect::Focus(Move::To(Id::from(ADD))));
        }
        Msg::Cancel => return state.leave(),
        Msg::Save => {
            let Some(form) = &state.form else {
                return Step::none();
            };
            match form.input(state.all()) {
                Ok(input) => {
                    let saved = store.handle().save_certificate(form.id.clone(), input);
                    return Step::task(store::ask(saved, |all| Msg::Saved(all.map(Hidden))));
                }
                Err(problem) => {
                    if let Some(form) = &mut state.form {
                        form.problem = Some(problem);
                    }
                    let to = match problem {
                        NO_PORT => Id::new(PORT),
                        NO_FILES => Id::from(choose_id(File::Certificate)),
                        NO_PFX => Id::from(choose_id(File::Pfx)),
                        _ => Id::new(HOST),
                    };
                    return Step::effect(Effect::Focus(Move::To(to)));
                }
            }
        }
        Msg::Saved(Ok(all)) => {
            state.all = Some(all);
            return state.leave();
        }
        Msg::Host(_) | Msg::Port(_) | Msg::Passphrase(_) | Msg::Forget | Msg::Pfx(_) => {
            if let Some(form) = &mut state.form {
                form.problem = None;
                match msg {
                    Msg::Host(action) => _ = form.host.perform(&action, now),
                    Msg::Port(action) => _ = form.port.perform(&action, now),
                    Msg::Passphrase(action) => _ = form.passphrase.perform(&action, now),
                    Msg::Pfx(is_pfx) => form.is_pfx = is_pfx,
                    _ => form.has_passphrase = false,
                }
            }
        }
    }
    Step::none()
}

pub fn view<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, super::Msg> {
    let page = match &state.form {
        Some(form) => form_view(form),
        None => list(state, settings),
    };
    super::scrolled("settings-certificates", page.map(super::Msg::Certificates))
}

/// The buttons of the dialog while a certificate is being entered.
pub fn buttons<'a>() -> [Element<'a, super::Msg>; 2] {
    let send = |msg| super::Msg::Certificates(msg);
    [
        secondary("Cancel")
            .id(CANCEL)
            .on_press(send(Msg::Cancel))
            .into(),
        primary("Save").id(SAVE).on_press(send(Msg::Save)).into(),
    ]
}

fn list<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Msg> {
    let ca = settings.network.extra_ca_path.as_deref();
    let choose = secondary("Choose file…")
        .id(CHOOSE_CA)
        .on_press(Msg::Choose(File::Ca));
    let forget = ca.map(|_| link("Reset").id(FORGET_CA).on_press(Msg::ForgetCa));
    // The name and not the whole place, whose end would be cut off.
    let name = ca.map_or_else(
        || "Trusted next to those of this system. A PEM file.".to_owned(),
        |ca| name_of(Path::new(ca)),
    );
    let controls = row![].push(forget).push(choose).spacing(10).align_y(Center);
    let row = setting("CA certificates", name, controls);
    let ca = match ca {
        Some(ca) => tooltip(row, shown_place(Path::new(ca))).into(),
        None => row,
    };
    let add = secondary("Add certificate").id(ADD).on_press(Msg::Add);
    let head = row![
        boxed(form_heading("Client certificates")).width(Fill),
        boxed(add).padding([4, 0])
    ]
    .align_y(Center);
    let rows: Element<'_, Msg> = match &state.all {
        None => column![].into(),
        Some(all) if all.is_empty() => empty_note(NONE, []),
        Some(all) => {
            let mut rows = column![];
            for (index, certificate) in all.iter().enumerate() {
                if index > 0 {
                    rows = rows.push(line(false));
                }
                rows = rows.push(entry(certificate));
            }
            rows.into()
        }
    };
    column![ca, line(false), head, rows].spacing(4).into()
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn entry(certificate: &Certificate) -> Element<'_, Msg> {
    let id = &certificate.id;
    let host = match certificate.port {
        Some(port) if certificate.host.contains(':') => format!("[{}]:{port}", certificate.host),
        Some(port) => format!("{}:{port}", certificate.host),
        None => certificate.host.clone(),
    };
    let files = match &certificate.files {
        CertificateFiles::Pem { certificate, key } => {
            format!("{}, {}", name_of(certificate), name_of(key))
        }
        CertificateFiles::Pfx(file) => name_of(file),
    };
    let on = certificate.enabled;
    let edit = icon_button(icon::PENCIL, 14.0, false)
        .id(edit_id(id))
        .on_press(Msg::Edit(id.clone()));
    let remove = icon_button(icon::TRASH_2, 14.0, false)
        .id(remove_id(id))
        .on_press(Msg::Remove(id.clone()));
    let controls = row![
        tooltip(edit, "Edit"),
        tooltip(remove, "Remove"),
        boxed(toggle(
            enable_id(id),
            on,
            Some(Msg::Enable(id.clone(), !on))
        ))
        .padding([0, 6]),
    ]
    .spacing(4)
    .align_y(Center);
    setting(host, files, controls)
}

fn form_view(form_state: &Form) -> Element<'_, Msg> {
    let title = match form_state.id {
        Some(_) => "Edit client certificate",
        None => "New client certificate",
    };
    let host = text_field(HOST, form_state.host.edit())
        .id(HOST)
        .placeholder("api.example.com")
        .on_action(|action| Msg::Host(Hidden(action)))
        .on_submit(Msg::Save);
    let port = text_field(PORT, form_state.port.edit())
        .id(PORT)
        .placeholder("443")
        .width(110)
        .on_action(|action| Msg::Port(Hidden(action)))
        .on_submit(Msg::Save);
    let kind = segmented(
        KIND,
        &["CRT and KEY", "PFX"],
        usize::from(form_state.is_pfx),
        |index| Msg::Pfx(index == 1),
    );
    let mut rows = vec![
        form_heading(title),
        form_row_with_help("Host", host, "* stands for any text: *.example.com"),
        form_row("Port", port),
        form_row("Files", kind),
    ];
    if form_state.is_pfx {
        rows.push(file_row("PFX file", File::Pfx, form_state.pfx.as_deref()));
    } else {
        let certificate = form_state.certificate.as_deref();
        rows.push(file_row("CRT file", File::Certificate, certificate));
        rows.push(file_row("KEY file", File::Key, form_state.key.as_deref()));
    }
    let has = form_state.has_passphrase;
    let passphrase = text_field(PASSPHRASE, form_state.passphrase.edit())
        .id(PASSPHRASE)
        .placeholder(if has { "Saved" } else { "" })
        .secure(true)
        .on_action(|action| Msg::Passphrase(Hidden(action)))
        .on_submit(Msg::Save);
    let forget = has.then(|| link("Remove").id(FORGET).on_press(Msg::Forget));
    rows.push(form_row(
        "Passphrase",
        row![passphrase].push(forget).spacing(8).align_y(Center),
    ));
    let problem = form_state.problem.unwrap_or_default();
    rows.push(label(problem).size(size::SMALL).color(|t| t.danger).into());
    form(rows)
}

fn file_row<'a>(name: &'a str, file: File, chosen: Option<&Path>) -> Element<'a, Msg> {
    let choose = secondary("Choose file…")
        .id(choose_id(file))
        .on_press(Msg::Choose(file));
    let shown: Element<'_, Msg> = match chosen {
        Some(path) => tooltip(label(name_of(path)), shown_place(path)).into(),
        None => label("No file chosen").muted().into(),
    };
    form_row(
        name,
        row![choose, boxed(shown).width(Fill).clip(true)]
            .spacing(10)
            .align_y(Center),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_may_be_typed_as_an_address() {
        for (text, host, port) in [
            (" a.test ", "a.test", None),
            ("https://me@a.test:8443/x?y#z", "a.test", Some("8443")),
            ("a.test:8443", "a.test", Some("8443")),
            ("*.a.test", "*.a.test", None),
            ("https://[::1]:9/", "::1", Some("9")),
            ("::1", "::1", None),
            ("", "", None),
        ] {
            assert_eq!(host_and_port(text), (host, port), "{text}");
        }
    }
}
