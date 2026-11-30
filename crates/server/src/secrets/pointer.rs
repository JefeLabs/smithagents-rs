//! A pointer: where a secret's value is found, never the value.

use std::fmt;

use smithagents_core::secrets::{PointerInput, SecretOrigin};
use smithagents_plugin_protocol::{CommandDecl, PluginId, SecretsCommand};

/// The route's sentence for a command pointer the app sent.
pub(crate) const COMMAND_BY_HAND: &str =
    "A command pointer is written in secrets.toml on the daemon's machine.";
/// The route's sentence for a variable's name that breaks [`is_variable_name`].
pub(crate) const BAD_VARIABLE_NAME: &str =
    "A variable's name is a letter or _, then up to 127 letters, digits or _.";
/// The route's sentence for a reference that breaks [`is_reference`].
pub(crate) const BAD_REFERENCE: &str =
    "A reference is 1 to 1024 characters, holds no control character and does not begin with -.";
/// The route's sentence for a provider that is not named by a plugin id.
pub(crate) const BAD_PROVIDER: &str = "A provider is named by its plugin id.";
/// The route's sentence for a provider pointer asked for a provider's own
/// secret: a provider's first credential comes from the machine.
pub(crate) const PROVIDER_OWN_SECRET: &str = "A provider's own secret cannot point at a provider.";

/// Where a secret's value is found: one entry of `secrets.toml`, or what the
/// app asked for. A command's arguments may hold a pasted token, so they are
/// counted wherever a pointer is shown, never printed; a reference is shown
/// only on the wire, never in a `Debug` print. Never log one, nor its
/// `Debug`: it names a variable, a program or a provider as the owner wrote
/// it in `secrets.toml`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Pointer {
    /// A variable of the daemon's environment, by name.
    Env(String),
    /// A program and its arguments; what it prints is the value.
    Command(Vec<String>),
    /// A reference a provider plugin resolves.
    Provider {
        provider: PluginId,
        reference: String,
    },
}

/// Names and counts only: `Env("NAME")`,
/// `Command { program: "/opt/homebrew/bin/gh", args: 2 }`,
/// `Provider { provider: "fake-vault", reference: 15 }` (the reference's
/// length in characters). Never a command's arguments or a reference's text,
/// which a log must not name; [`Pointer::origin`] carries the reference to
/// the wire.
impl fmt::Debug for Pointer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Pointer::Env(name) => f.debug_tuple("Env").field(name).finish(),
            Pointer::Command(argv) => {
                let (program, args) = program_and_count(argv);
                f.debug_struct("Command")
                    .field("program", &program)
                    .field("args", &args)
                    .finish()
            }
            Pointer::Provider {
                provider,
                reference,
            } => f
                .debug_struct("Provider")
                .field("provider", &provider.as_ref())
                .field("reference", &reference.chars().count())
                .finish(),
        }
    }
}

impl Pointer {
    /// The pointer as the wire shows it, a command's arguments counted.
    pub(crate) fn origin(&self) -> SecretOrigin {
        match self {
            Pointer::Env(name) => SecretOrigin::Env { name: name.clone() },
            Pointer::Command(argv) => {
                let (program, args) = program_and_count(argv);
                SecretOrigin::Command {
                    program: program.to_string(),
                    args,
                }
            }
            Pointer::Provider {
                provider,
                reference,
            } => SecretOrigin::Provider {
                provider: provider.to_string(),
                reference: reference.clone(),
            },
        }
    }

    /// The pointer the app asked for, or the route's `invalid_pointer` sentence.
    pub(crate) fn from_input(input: &PointerInput) -> Result<Pointer, &'static str> {
        match input {
            PointerInput::Env { name } if is_variable_name(name) => Ok(Pointer::Env(name.clone())),
            PointerInput::Env { .. } => Err(BAD_VARIABLE_NAME),
            PointerInput::Provider {
                provider,
                reference,
            } => {
                let provider = provider.parse().map_err(|_| BAD_PROVIDER)?;
                if !is_reference(reference) {
                    return Err(BAD_REFERENCE);
                }
                Ok(Pointer::Provider {
                    provider,
                    reference: reference.clone(),
                })
            }
        }
    }
}

/// A command's program and how many arguments follow it.
fn program_and_count(argv: &[String]) -> (&str, usize) {
    match argv.split_first() {
        Some((program, args)) => (program, args.len()),
        None => ("", 0),
    }
}

/// `^[A-Za-z_][A-Za-z0-9_]{0,127}$`: the one rule for a variable's name,
/// a command's `env` names' too ([`CommandDecl::is_valid_env_name`]).
pub(crate) fn is_variable_name(name: &str) -> bool {
    CommandDecl::is_valid_env_name(name)
}

/// 1 to 1024 characters, no control character, not beginning with `-` (a
/// provider's command must never read a reference as an option): the
/// provider binding's own rule ([`SecretsCommand::is_reference`]), which
/// [`SecretsCommand::args_for`] checks again.
pub(crate) fn is_reference(text: &str) -> bool {
    SecretsCommand::is_reference(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn env_input(name: &str) -> PointerInput {
        PointerInput::Env { name: name.into() }
    }

    fn provider_input(provider: &str, reference: &str) -> PointerInput {
        PointerInput::Provider {
            provider: provider.into(),
            reference: reference.into(),
        }
    }

    #[test]
    fn a_pointer_prints_names_and_counts_only() {
        let p = Pointer::Command(argv(&["/opt/homebrew/bin/gh", "--token", "pasted-5ecret"]));
        assert_eq!(
            format!("{p:?}"),
            r#"Command { program: "/opt/homebrew/bin/gh", args: 2 }"#
        );
        assert!(!format!("{p:#?}").contains("5ecret"));
        assert_eq!(
            p.origin(),
            SecretOrigin::Command {
                program: "/opt/homebrew/bin/gh".into(),
                args: 2
            }
        );

        let env = Pointer::Env("NAME".into());
        assert_eq!(format!("{env:?}"), r#"Env("NAME")"#);
        assert_eq!(
            env.origin(),
            SecretOrigin::Env {
                name: "NAME".into()
            }
        );
        // A reference is counted in characters, never printed; the wire's
        // origin carries it.
        let provider = Pointer::Provider {
            provider: "fake-vault".parse().unwrap(),
            reference: "team/jira-token".into(),
        };
        assert_eq!(
            format!("{provider:?}"),
            r#"Provider { provider: "fake-vault", reference: 15 }"#
        );
        assert_eq!(
            format!("{provider:#?}"),
            "Provider {\n    provider: \"fake-vault\",\n    reference: 15,\n}"
        );
        assert_eq!(
            provider.origin(),
            SecretOrigin::Provider {
                provider: "fake-vault".into(),
                reference: "team/jira-token".into()
            }
        );
        let accented = Pointer::Provider {
            provider: "fake-vault".parse().unwrap(),
            reference: "é".repeat(3),
        };
        assert_eq!(
            format!("{accented:?}"),
            r#"Provider { provider: "fake-vault", reference: 3 }"#
        );
    }

    #[test]
    fn the_app_s_pointer_is_checked_with_the_route_s_sentences() {
        assert_eq!(
            Pointer::from_input(&env_input("GH_TOKEN")),
            Ok(Pointer::Env("GH_TOKEN".into()))
        );
        for bad in ["", "1X", "A-B", "É", &"A".repeat(129)] {
            assert_eq!(
                Pointer::from_input(&env_input(bad)),
                Err(BAD_VARIABLE_NAME),
                "{bad:?}"
            );
        }
        assert!(Pointer::from_input(&env_input(&"A".repeat(128))).is_ok());
        assert!(Pointer::from_input(&env_input("_a1")).is_ok());
        for bad in ["", "-x", "a\nb", "a\u{7}b", &"r".repeat(1025)] {
            assert_eq!(
                Pointer::from_input(&provider_input("fake-vault", bad)),
                Err(BAD_REFERENCE),
                "{bad:?}"
            );
        }
        // Characters are counted, not bytes.
        assert_eq!(
            Pointer::from_input(&provider_input("fake-vault", &"é".repeat(1024))),
            Ok(Pointer::Provider {
                provider: "fake-vault".parse().unwrap(),
                reference: "é".repeat(1024)
            })
        );
        assert_eq!(
            Pointer::from_input(&provider_input("Fake_Vault", "a")),
            Err(BAD_PROVIDER)
        );
    }
}
