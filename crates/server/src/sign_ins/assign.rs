//! Assigning a sign-in to a program's agents: `PUT /v1/sign-ins/agents/{program}`.
//!
//! The service must not hold the agent service, so the route lends it a small
//! trait ([`AgentSessions`]) that answers the one thing a change of a
//! program's sign-in folder needs of the agents: a quiet window.
//!
//! The daemon's log says of an assignment a program and one fixed sentence,
//! never a label, a folder or a variable's value.

use async_trait::async_trait;
use chrono::{NaiveDate, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::AgentId;
use smithagents_core::sign_ins::{SignInAgentsRequest, SignInChoice, SignInKind};

use super::assignment::{validate_date, validate_label, Assignment};
use super::record::SignInsRecord;
use super::{SignInError, SignInService, Trigger};
use crate::store::StoreError;

/// Why no quiet window was given.
#[derive(Debug)]
pub enum AgentsBusy {
    /// A turn, a start or a polish pass of the program is in flight.
    InFlight,
    /// The program's open agents could not be read.
    Unreadable(StoreError),
}

/// What the route lends the sign-in service: the agent service's side of a
/// change of a program's sign-in folder.
#[async_trait]
pub trait AgentSessions: Send + Sync {
    /// Closes the program's start gate, then reserves every open agent of
    /// `program`, so none of its turns, starts or polish passes reads the
    /// agents' environment or tells the service of a turn until the window is
    /// dropped. Takes nothing when a start of the program is in flight or a
    /// turn of one of its agents is.
    ///
    /// # Errors
    /// [`AgentsBusy`], with nothing taken.
    async fn quiet(&self, program: AgentProgram) -> Result<Box<dyn QuietAgents>, AgentsBusy>;
}

/// A program's quiet window. Dropping it (on success, on an error, on a
/// panic or when the caller's future is dropped) gives every slot back.
pub trait QuietAgents: Send {
    /// The agents the window reserved: the ones whose sessions a change of
    /// the program's sign-in folder forgets.
    fn agents(&self) -> &[AgentId];
}

/// The body's label and date, checked: the label trimmed, the date as given.
fn checked_fields(
    request: &SignInAgentsRequest,
    today: NaiveDate,
) -> Result<(Option<String>, Option<NaiveDate>), SignInError> {
    let label = request
        .label
        .as_deref()
        .map(validate_label)
        .transpose()
        .map_err(SignInError::InvalidLabel)?
        .flatten();
    let given = request
        .assigned_on
        .as_deref()
        .map(|raw| validate_date(raw, today))
        .transpose()
        .map_err(|_| SignInError::InvalidDate)?;
    Ok((label, given))
}

impl SignInService {
    /// Keeps what the person assigned to `program`'s agents: validate, refuse,
    /// keep, make the folder, forget the sessions, check again.
    ///
    /// Takes the settings lock, as an interval change does, so none races it.
    /// It never takes the intent service's `starts` mutex, directly or
    /// through anything it calls: a start waiting at a closed gate holds that
    /// mutex, and taking it inside the window would deadlock.
    ///
    /// The order: the body's label and date; own folder refused for a
    /// program with none and, when the choice MOVES to it, while
    /// `[agent_env]` names one of the program's sign-in variables (a change
    /// that keeps the choice `own_folder` refuses nothing for the folder: the
    /// Sign-ins row reports a file that has since named a variable, and
    /// refusing a label edit would not fix it); when the choice changes to
    /// or from `own_folder`, the quiet window (nothing changed when it is
    /// refused); the folder made (`own_folder` only); the record kept and
    /// the open agents' sessions forgotten in one step; the window given
    /// back; then what the secrets path does (the `gone` rule for every
    /// agents row) and the program's row checked at once as a person's. A
    /// failure before the save changes nothing: the window is given back,
    /// and a folder made stays (it holds nothing). A change of the label or
    /// the date alone forgets nothing and refuses nothing.
    ///
    /// The window is taken only to or from `own_folder`, so that is the one
    /// change the saved record and a turn's environment can never disagree
    /// on. For a switch between `machine` and `secrets` a turn in flight
    /// may still read the new record in `note_turn` with an environment of
    /// the old one. That is accepted: a hold such a turn makes, under either
    /// digest, is lifted by a person's check that reads `signed_in`, the
    /// hold's own sentence asks for Check now, and this method begins that
    /// check at once.
    ///
    /// # Errors
    /// [`SignInError::InvalidLabel`], [`SignInError::InvalidDate`],
    /// [`SignInError::OwnFolderNotOffered`], [`SignInError::AssignedInFile`],
    /// [`SignInError::TurnInProgress`], [`SignInError::FolderNotMade`] and
    /// [`SignInError::Save`] (also when the agents cannot be read).
    pub async fn assign(
        &self,
        program: AgentProgram,
        request: &SignInAgentsRequest,
        sessions: &dyn AgentSessions,
    ) -> Result<(), SignInError> {
        let today = Utc::now().date_naive();
        let (label, given) = checked_fields(request, today)?;
        let _one_change = self.inner.settings.lock().await;
        let record = self.inner.record().await;
        let old = record.assignment(program);
        let before = old.choice;
        let own = request.choice == SignInChoice::OwnFolder;
        let was_own = before == SignInChoice::OwnFolder;
        if own && !was_own {
            self.refuse_own_folder(&record, program).await?;
        }
        let quiet = if own != was_own {
            Some(quiet(sessions, program).await?)
        } else {
            None
        };
        if own {
            // Logged once, by the kind alone, where the error becomes an
            // answer (`From<SignInError> for ApiError`).
            self.inner
                .sources
                .make_own_folder(program)
                .map_err(SignInError::FolderNotMade)?;
        }
        let assignment = Assignment {
            choice: request.choice,
            label,
            // A date given is kept as given; `null` keeps the stored date
            // for the same choice and is today for another.
            assigned_on: given.or_else(|| {
                if before == request.choice {
                    old.assigned_on
                } else {
                    Some(today)
                }
            }),
        };
        let mut next = record;
        next.set_assignment(program, &assignment);
        // The record is saved only while the window holds the program (a
        // change of folder), so no turn, start or polish pass of it runs
        // then, and no `note_turn` can read the record once at its top and
        // pair the old choice with the new variables (Task 9's M5). The
        // sessions the old folder made are forgotten in the same step: a
        // failure keeps the record and the sessions as they were.
        let ids = quiet.as_ref().map_or(&[][..], |window| window.agents());
        self.inner
            .sources
            .save_forgetting(&next, ids)
            .await
            .map_err(SignInError::Save)?;
        // What a start that waits at the gate reads when it wakes.
        self.inner.lock().record = Some(next);
        drop(quiet);
        self.after_assignment(program).await;
        Ok(())
    }

    /// An own folder is not for a program with none, and not while the file
    /// names one of the program's sign-in variables (names only, from the
    /// overview's row).
    async fn refuse_own_folder(
        &self,
        record: &SignInsRecord,
        program: AgentProgram,
    ) -> Result<(), SignInError> {
        if !self.inner.sources.offers_own_folder(program) {
            return Err(SignInError::OwnFolderNotOffered);
        }
        let rows = self.inner.sources.rows(record).await;
        let named = rows
            .iter()
            .filter(|plan| plan.row.kind == SignInKind::Agents && plan.row.program == Some(program))
            .filter_map(|plan| plan.row.agents.as_ref())
            .find_map(|agents| agents.variables.first());
        match named {
            Some(name) => Err(SignInError::AssignedInFile {
                program,
                name: name.clone(),
            }),
            None => Ok(()),
        }
    }

    /// What follows a kept assignment: the rows are marked changed and the
    /// `gone` rule is read for every agents row (as when Secrets are heard
    /// from, but awaited, and with one difference: the assigned program's
    /// `gone` hold is lifted at once only when nothing is assigned to it any
    /// more, or when no check ever reads it; otherwise it waits for the
    /// check that follows), then the program's row is checked at once as a
    /// person's, which also raises the row's asked count so a check under
    /// way is run once more. That check's reading lifts `gone` (`signed_in`,
    /// `unknown`) or replaces it (`signed_out`, `other_sign_in`).
    async fn after_assignment(&self, program: AgentProgram) {
        self.inner.changed();
        self.inner.reconcile_every_row(Some(program)).await;
        self.check_as_a_person(program).await;
    }

    /// The program's row is checked at once as a person's, which also raises
    /// the row's asked count so a check under way is run once more. It is
    /// not awaited: the answer of the route that asked comes first, and
    /// `sign_ins_updated` follows what the check finds.
    pub(super) async fn check_as_a_person(&self, program: AgentProgram) {
        let id = format!("agents:{}", program.adapter());
        *self.inner.lock().asked.entry(id.clone()).or_insert(0) += 1;
        if self.inner.begin(Some(&id), Trigger::Request).await.is_err() {
            // No row: the program is not in use; nothing to check.
            tracing::debug!(program = program.name(), "an assigned program has no row");
        }
        self.inner.current().await;
    }
}

/// The quiet window of `program`, or why not, as the service's error.
async fn quiet(
    sessions: &dyn AgentSessions,
    program: AgentProgram,
) -> Result<Box<dyn QuietAgents>, SignInError> {
    sessions.quiet(program).await.map_err(|busy| match busy {
        AgentsBusy::InFlight => SignInError::TurnInProgress { program },
        AgentsBusy::Unreadable(e) => SignInError::Save(e),
    })
}
