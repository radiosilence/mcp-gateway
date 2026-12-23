//! A setting: a field whose choices come from the backend, such as the
//! calendar new events go to. Offered once credentials are stored, outside
//! the credential form, and saved on its own as soon as it changes.

use askamastar::{Action, Changes, Said, post, said, view};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Result;
use koan_kit_web as kit;

use super::{Reader, Stored};
use crate::auth::extract::FragmentSession;
use crate::backend::choices::{self, Choice};
use crate::backend::sync::sync;
use crate::config::{CredentialField, Mcp};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::store::{CredentialSet, Saving};
use crate::web::asked::Saved;

/// Where a change to one is saved.
#[post("/dashboard/{mcp}/settings/{field}")]
pub(in crate::web) struct Choose {
    mcp: String,
    field: String,
    value: String,
}

#[view("dashboard/setting.html")]
pub(super) struct Setting {
    mcp: String,
    field: String,
    label: String,
    state: SettingState,
}

pub(super) enum SettingState {
    /// The backend is being asked.
    Loading,
    /// The choices, as `(value, label)`, the first the backend's own default.
    Ready {
        options: Vec<(String, String)>,
        selected: String,
    },
    /// The backend gave no choices: its reason, in the control's place.
    Failed(String),
}

impl Setting {
    /// The region's id. Each kind of region has its own prefix, and `.`, which
    /// no MCP or field id may hold, parts the MCP from the field, so no two
    /// regions' ids can meet.
    pub(super) fn id_of(mcp: &str, field: &str) -> String {
        format!("setting-{mcp}.{field}")
    }

    fn id(&self) -> String {
        Self::id_of(&self.mcp, &self.field)
    }

    /// The settings of `mcp`, with the choices the backend has given for what
    /// is `saved`, and those of them that are `stored`.
    pub(super) fn all(
        cx: &Reader,
        mcp: &Mcp,
        saved: &Saved,
        stored: Option<&CredentialSet>,
    ) -> Vec<Self> {
        let of = |(field, _): (&CredentialField, _)| {
            let answer = || {
                let choices = &cx.state.questions.choices;
                choices.answer(&(saved.clone(), field.id.clone()))
            };
            let state = match stored {
                None => SettingState::Failed("Connect the account first".into()),
                Some(values) => match answer() {
                    Some(answer) => SettingState::of(answer, values.get(&field.id)),
                    None => SettingState::Loading,
                },
            };
            Self {
                mcp: mcp.id.clone(),
                field: field.id.clone(),
                label: field.label.clone(),
                state,
            }
        };
        settings(mcp).map(of).collect()
    }

    fn save(&self) -> Action {
        Choose::at(self.mcp.as_str(), self.field.as_str())
    }
}

/// The fields of `mcp` that are settings, each with the query for its choices.
fn settings(mcp: &Mcp) -> impl Iterator<Item = (&CredentialField, &str)> {
    let fields = mcp.fields.iter();
    fields.filter_map(|field| Some((field, field.options_query.as_deref()?)))
}

/// Asks the backend for the choices of each setting, once there are
/// credentials to ask with. Returns the sum of which asking each is.
pub(super) fn ask(cx: &Reader, mcp: &Mcp, saved: &Saved, stored: Option<&Stored>) -> u64 {
    let Some((values, _)) = stored else {
        return 0;
    };
    let ask = |(field, query): (&CredentialField, &str)| {
        let question = (saved.clone(), field.id.clone());
        cx.state.questions.choices.ask(question, cx.opens(), || {
            let (state, mcp) = (cx.state.clone(), mcp.clone());
            let (values, query) = (values.clone(), query.to_string());
            async move {
                let choices = choices::fetch(&state, &mcp, &values, &query).await;
                choices.map_err(|e| e.to_string())
            }
        })
    };
    settings(mcp).map(ask).sum()
}

/// Says so as the choices of each setting land.
pub(super) fn landing(cx: &Reader, mcp: &Mcp, saved: &Saved) -> Changes {
    let choices = &cx.state.questions.choices;
    let landing =
        |(field, _): (&CredentialField, _)| choices.landing(&(saved.clone(), field.id.clone()));
    settings(mcp)
        .map(landing)
        .fold(Changes::default(), Changes::or)
}

impl SettingState {
    /// The usable choices, with the stored value chosen. A stored value the
    /// backend no longer offers chooses nothing rather than something else.
    fn of(answer: Result<Vec<Choice>, String>, current: Option<&String>) -> Self {
        let choices = match answer {
            Ok(choices) => choices,
            Err(reason) => return Self::Failed(reason),
        };
        let default = choices.iter().find(|c| c.is_default).map(Choice::label);
        let mut options = vec![(
            String::new(),
            match default {
                Some(label) => format!("account default ({label})"),
                None => "account default".into(),
            },
        )];
        let mut selected = String::new();
        for c in choices.iter().filter(|c| c.usable()) {
            if current.is_some_and(|v| *v == c.value || v == c.label()) {
                selected = c.value.clone();
            }
            let label = match c.is_default {
                true => format!("{} — account default", c.label()),
                false => c.label().to_string(),
            };
            options.push((c.value.clone(), label));
        }
        Self::Ready { options, selected }
    }
}

fn setting<'a>(mcp: &'a Mcp, id: &str) -> AppResult<&'a CredentialField> {
    let mut settings = settings(mcp).map(|(field, _)| field);
    settings
        .find(|field| field.id == id)
        .ok_or(AppError::NotFound)
}

/// Save one setting, then tell the backend. The select already shows the
/// choice, so the answer only says how it went.
pub(in crate::web) async fn save(
    State(s): State<AppState>,
    FragmentSession(session): FragmentSession,
    Choose { mcp, field, value }: Choose,
) -> Result<(Said, StatusCode)> {
    let mcp = super::mcp(&s, &mcp)?;
    let field = setting(mcp, &field)?;
    let value = value.trim();
    if value.chars().any(char::is_control) {
        let complaint = format!("{} contains characters that can't be sent", field.label);
        return Err(AppError::BadRequest(complaint).into());
    }
    let saved = s
        .store
        .update_credentials(&session.sub, &mcp.id, Saving::Setting, |stored| {
            let mut values = stored.cloned().ok_or("Connect the account first")?;
            match value.is_empty() {
                true => values.remove(&field.id),
                false => values.insert(field.id.clone(), value.to_string()),
            };
            Ok::<_, &str>(values)
        });
    let saved = saved.await.map_err(AppError::from)?;
    let (stored, values) = saved.map_err(|complaint| AppError::BadRequest(complaint.into()))?;
    if let Some(refused) = sync(&s, mcp, &values, stored.as_ref()).await {
        return Err((StatusCode::BAD_GATEWAY, refused).into());
    }
    Ok((
        said(format!("{} saved", field.label)),
        StatusCode::NO_CONTENT,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(value: &str, label: &str) -> Choice {
        Choice {
            value: value.into(),
            label: Some(label.into()),
            is_default: false,
            disabled: false,
            supports_events: true,
        }
    }

    fn ready(state: SettingState) -> (Vec<(String, String)>, String) {
        match state {
            SettingState::Ready { options, selected } => (options, selected),
            _ => panic!("not ready"),
        }
    }

    #[test]
    fn choices_are_filtered_labelled_and_chosen() {
        let choices = vec![
            Choice {
                is_default: true,
                ..choice("work", "Work")
            },
            Choice {
                disabled: true,
                ..choice("ro", "Read only")
            },
            Choice {
                supports_events: false,
                ..choice("tasks", "Tasks")
            },
            choice("home", "Home"),
        ];
        let (options, selected) = ready(SettingState::of(Ok(choices), Some(&"home".into())));
        let offered: Vec<&str> = options.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(
            offered,
            ["", "work", "home"],
            "read-only and task-only dropped"
        );
        assert_eq!(options[0].1, "account default (Work)");
        assert_eq!(options[1].1, "Work — account default");
        assert_eq!(selected, "home");
    }

    /// A stored value that no longer exists upstream must not silently choose
    /// something else.
    #[test]
    fn nothing_is_chosen_when_the_stored_value_is_gone() {
        let (_, selected) = ready(SettingState::of(
            Ok(vec![choice("home", "Home")]),
            Some(&"deleted".into()),
        ));
        assert_eq!(selected, "");
    }

    fn setting(state: SettingState) -> String {
        Setting {
            mcp: "caldav".into(),
            field: "calendar".into(),
            label: "Calendar".into(),
            state,
        }
        .to_string()
    }

    /// A patch aimed at an id nothing carries fails silently.
    #[test]
    fn every_state_carries_the_id_the_panel_places() {
        let id = format!(r#"id="{}""#, Setting::id_of("caldav", "calendar"));
        for state in [
            SettingState::Loading,
            SettingState::Failed("no".into()),
            SettingState::Ready {
                options: vec![],
                selected: String::new(),
            },
        ] {
            assert!(setting(state).contains(&id));
        }
    }

    #[test]
    fn only_a_loading_setting_is_busy() {
        let loading = setting(SettingState::Loading);
        assert!(loading.contains(r#"aria-busy="true""#));
        assert!(!setting(SettingState::Failed("no".into())).contains("aria-busy"));
    }
}
