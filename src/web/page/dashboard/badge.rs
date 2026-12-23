//! One MCP's connection badge: whether its backend accepts what is stored.

use koan_kit_web as kit;

use super::{Reader, Stored};
use crate::backend::verify::{Verified, verify};
use crate::config::Mcp;
use crate::web::asked::Saved;

pub(super) struct Badge {
    mcp: String,
    state: BadgeState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BadgeState {
    /// The backend is being asked.
    Checking,
    NotConfigured,
    /// The backend accepted the credentials, or no check is declared, so there
    /// is nothing to doubt.
    Connected,
    /// The backend said they are wrong. For an MCP that takes no credentials,
    /// the backend's own account is what it refused.
    Rejected {
        no_auth: bool,
    },
    /// Stored, or taking none, but the backend could not say whether it works.
    Unknown {
        no_auth: bool,
    },
}

impl Badge {
    pub(super) fn id_of(mcp: &str) -> String {
        format!("badge-{mcp}")
    }

    /// The badge of `mcp`, by what the backend has said of what is `saved`.
    pub(super) fn of(cx: &Reader, mcp: &Mcp, saved: &Saved) -> Self {
        let state = match (mcp.no_auth || saved.at.is_some(), mcp.verify.is_some()) {
            (false, _) => BadgeState::NotConfigured,
            (true, false) => BadgeState::Connected,
            (true, true) => match cx.state.questions.verdicts.answer(saved) {
                Some(verdict) => BadgeState::settled(mcp, verdict),
                None => BadgeState::Checking,
            },
        };
        Self {
            mcp: mcp.id.clone(),
            state,
        }
    }

    fn id(&self) -> String {
        Self::id_of(&self.mcp)
    }

    pub(super) fn status(&self) -> kit::Status<'static> {
        let status = match self.state {
            BadgeState::Checking => kit::Status::wait("Checking…").busy(true),
            BadgeState::NotConfigured => kit::Status::warn("Not configured"),
            BadgeState::Connected => kit::Status::ok("Connected"),
            BadgeState::Rejected { no_auth: true } => kit::Status::bad("Backend signed out"),
            BadgeState::Rejected { no_auth: false } => kit::Status::bad("Credentials rejected"),
            BadgeState::Unknown { no_auth: true } => kit::Status::neutral("Status unknown"),
            BadgeState::Unknown { no_auth: false } => kit::Status::neutral("Configured"),
        };
        status.id(self.id())
    }
}

impl BadgeState {
    fn settled(mcp: &Mcp, verdict: Verified) -> Self {
        let no_auth = mcp.no_auth;
        match verdict {
            Verified::Yes => Self::Connected,
            Verified::Rejected => Self::Rejected { no_auth },
            Verified::Unknown => Self::Unknown { no_auth },
        }
    }
}

/// Asks whether the backend accepts what is `stored`, if there is anything to
/// ask. Returns which asking it is, or nought.
pub(super) fn ask(cx: &Reader, mcp: &Mcp, saved: &Saved, stored: Option<&Stored>) -> u64 {
    if mcp.verify.is_none() || !(mcp.no_auth || stored.is_some()) {
        return 0;
    }
    let verdicts = &cx.state.questions.verdicts;
    verdicts.ask(saved.clone(), cx.opens(), || {
        let values = stored.map(|(values, _)| values.clone());
        let (state, mcp) = (cx.state.clone(), mcp.clone());
        async move { verify(&state, &mcp, values.as_ref()).await }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn badge(state: BadgeState) -> String {
        Badge {
            mcp: "caldav".into(),
            state,
        }
        .status()
        .to_string()
    }

    const SETTLED: [BadgeState; 6] = [
        BadgeState::NotConfigured,
        BadgeState::Connected,
        BadgeState::Rejected { no_auth: false },
        BadgeState::Rejected { no_auth: true },
        BadgeState::Unknown { no_auth: false },
        BadgeState::Unknown { no_auth: true },
    ];

    #[test]
    fn only_a_checking_badge_is_busy() {
        assert!(badge(BadgeState::Checking).contains("busy"));
        for state in SETTLED {
            assert!(!badge(state).contains("busy"), "{state:?}");
        }
    }

    /// A patch aimed at an id nothing carries fails silently.
    #[test]
    fn every_state_carries_the_id_the_panel_places() {
        let id = format!(r#"id="{}""#, Badge::id_of("caldav"));
        for state in SETTLED.into_iter().chain([BadgeState::Checking]) {
            assert!(badge(state).contains(&id), "{state:?}");
        }
    }

    #[test]
    fn a_verdict_reads_as_the_badge_it_should() {
        assert!(badge(BadgeState::Connected).contains("Connected"));
        assert!(badge(BadgeState::Rejected { no_auth: false }).contains("Credentials rejected"));
        // Asked, and the backend could not say: not green, which would be a
        // claim there are no grounds for.
        let unknown = badge(BadgeState::Unknown { no_auth: false });
        assert!(unknown.contains("Configured") && unknown.contains("neutral"));
        assert!(!badge(BadgeState::Checking).contains("Not configured"));
    }

    /// A refusal for an MCP that takes no credentials names the backend, not
    /// the user.
    #[test]
    fn a_no_auth_check_reads_as_the_backend() {
        assert!(badge(BadgeState::Rejected { no_auth: true }).contains("Backend signed out"));
        let unknown = badge(BadgeState::Unknown { no_auth: true });
        assert!(unknown.contains("Status unknown") && !unknown.contains("Connected"));
    }
}
