//! Signing out a program's own sign-in folder: `POST
//! /v1/sign-ins/agents/{program}/sign-out`.
//!
//! The one sign-out the daemon runs; every other stays a command the app
//! shows. What `claude auth logout` ends is only the login of the
//! configuration folder it is given (real run R4), so it is never run
//! without the daemon's own folder in its environment.
//!
//! The daemon's log says of a sign-out nothing beyond the program's name and
//! one word, never what the program printed.

use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::SignInChoice;

use super::{SignInError, SignInService};

impl SignInService {
    /// Signs `program` out of the daemon's own sign-in folder, then checks
    /// its row again at once as a person's (the check reads the signed-out
    /// folder, and a program whose check reads that under an assignment is
    /// held `signed_out`).
    ///
    /// Takes the settings lock, as an assignment does, so the two are one at
    /// a time; never the intent service's `starts` mutex. It takes **no quiet
    /// window**: the record's choice and the folder do not change, so the
    /// reasons an assignment has for the window do not hold. A turn of the
    /// program that runs meanwhile goes on (its login ends under it, and it
    /// ends as the program says); a turn that ends refused afterwards never
    /// replaces the more specific `signed_out` with a plain `refused`
    /// ([`found::hold_for`](super::found::hold_for)).
    ///
    /// # Errors
    /// [`SignInError::NotOwnFolder`] unless the choice is `own_folder`;
    /// then whatever [`SignInSources::sign_out`](super::SignInSources::sign_out)
    /// refuses or ends with.
    pub async fn sign_out(&self, program: AgentProgram) -> Result<(), SignInError> {
        let _one_change = self.inner.settings.lock().await;
        let record = self.inner.record().await;
        if record.assignment(program).choice != SignInChoice::OwnFolder {
            return Err(SignInError::NotOwnFolder);
        }
        self.inner.sources.sign_out(program).await?;
        tracing::info!(
            program = program.name(),
            "a program's own folder was signed out"
        );
        self.check_as_a_person(program).await;
        Ok(())
    }
}
