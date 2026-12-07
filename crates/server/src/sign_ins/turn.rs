//! What one turn of an agent's program tells the sign-in service: the
//! readings the turn's stream carried, as a signal handed on at the turn's
//! end. Pure: no clock, no store, no tasks, no logging. Nothing here holds
//! anything: a signal only says what was seen.

use chrono::{DateTime, Utc};

use crate::harness::{KeySource, Refusal};

/// The strongest category of sign-in refusal a turn showed. A turn's refusal
/// shows in two lines (the message's and the result's): the more specific
/// category wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRefusal {
    /// The program refused the sign-in: a key or token it refused, a 401, or
    /// no sign-in at all.
    Refused,
    /// The account is on hold.
    AccountOnHold,
    /// The account's organization does not allow the sign-in.
    Organization,
}

impl TurnRefusal {
    /// Whether this category says more than `other`: an account on hold and
    /// an organization that does not allow it beat the plain refusal.
    pub fn beats(self, other: TurnRefusal) -> bool {
        self.rank() > other.rank()
    }

    fn rank(self) -> u8 {
        match self {
            TurnRefusal::Refused => 0,
            TurnRefusal::AccountOnHold | TurnRefusal::Organization => 1,
        }
    }
}

impl From<Refusal> for TurnRefusal {
    fn from(refusal: Refusal) -> TurnRefusal {
        match refusal {
            Refusal::AuthenticationFailed | Refusal::Unauthorized | Refusal::NotSignedIn => {
                TurnRefusal::Refused
            }
            Refusal::AccountOnHold => TurnRefusal::AccountOnHold,
            Refusal::OrganizationNotAllowed => TurnRefusal::Organization,
        }
    }
}

/// How a turn ended, as far as its sign-in is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnded {
    /// The program answered (a result that is no error was seen).
    Completed,
    /// It did not. `status_key` is whether its error result carried an
    /// `api_error_status` member: Claude Code's own failure, as opposed to
    /// one that never reached its API.
    Failed { status_key: bool },
}

/// What one turn (or one polish pass) of an agent's program read of its
/// sign-in. Text-free: nothing here is a program's own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnSignal {
    /// Where the program said its key came from.
    pub key_source: Option<KeySource>,
    /// The strongest refusal the turn showed, if any.
    pub refusal: Option<TurnRefusal>,
    pub ended: TurnEnded,
    /// When the program said the login it ran under ends.
    pub credential_expires_at: Option<DateTime<Utc>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_categories_of_refusal_map_as_the_design_says() {
        for refusal in [
            Refusal::AuthenticationFailed,
            Refusal::Unauthorized,
            Refusal::NotSignedIn,
        ] {
            assert_eq!(TurnRefusal::from(refusal), TurnRefusal::Refused);
        }
        assert_eq!(
            TurnRefusal::from(Refusal::AccountOnHold),
            TurnRefusal::AccountOnHold
        );
        assert_eq!(
            TurnRefusal::from(Refusal::OrganizationNotAllowed),
            TurnRefusal::Organization
        );
    }

    #[test]
    fn the_specific_categories_beat_the_plain_refusal_and_not_each_other() {
        use TurnRefusal::*;
        assert!(AccountOnHold.beats(Refused));
        assert!(Organization.beats(Refused));
        assert!(!Refused.beats(AccountOnHold));
        assert!(!Refused.beats(Refused));
        assert!(!AccountOnHold.beats(Organization));
        assert!(!Organization.beats(AccountOnHold));
    }

    #[test]
    fn a_signal_prints_no_text() {
        let signal = TurnSignal {
            key_source: Some(KeySource::ApiKeyHelper),
            refusal: Some(TurnRefusal::Organization),
            ended: TurnEnded::Failed { status_key: true },
            credential_expires_at: None,
        };
        assert_eq!(
            format!("{signal:?}"),
            "TurnSignal { key_source: Some(ApiKeyHelper), refusal: Some(Organization), \
             ended: Failed { status_key: true }, credential_expires_at: None }"
        );
    }
}
