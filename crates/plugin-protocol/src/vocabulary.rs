//! The vocabulary the host owns. Plugins never map onto each other: each maps
//! its own fields onto these words, so that a feature of the product can work
//! on any plugin's records without knowing the plugin.
//!
//! A manifest names roles, shapes and categories as text, and one this build
//! does not know still loads, with a note: a plugin can so use a word a newer
//! daemon knows. A tone is different: an unknown one refuses the manifest.

use serde::{Deserialize, Serialize};

use crate::fields::FieldType;

/// Declares a list of words: the enum, `ALL`, and `name` and `parse` from one
/// list of names, so the three cannot drift apart.
macro_rules! words {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident = $text:literal,)+
        }
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        $(#[$meta])*
        #[non_exhaustive]
        pub enum $name {
            $($(#[$variant_meta])* $variant,)+
        }

        impl $name {
            /// Every one this build knows, in the order they are declared.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The one a manifest names `name`, if this build knows it.
            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|w| w.name() == name)
            }

            /// The name as a manifest writes it.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)+
                }
            }
        }
    };
}

words! {
    /// What a field is. A role is optional and appears at most once in a
    /// resource; a later build may know more.
    pub enum Role {
        /// Where a piece of work stands. Its values carry a [`Category`].
        Status = "status",
        /// Whether something is well. Its values' tone carries the meaning.
        Health = "health",
        /// What people call the record: `#123`, `PROJ-12`.
        Reference = "reference",
        /// The long description.
        Body = "body",
        /// A person, by the service's own name.
        Author = "author",
        /// People, by the service's own names.
        Assignee = "assignee",
        Labels = "labels",
        /// A repository's identity: `<host>/<owner>/<name>` in lower case,
        /// with no scheme and no `.git`.
        Repository = "repository",
        Branch = "branch",
        BaseBranch = "base_branch",
        /// An absolute path on the daemon's host.
        Worktree = "worktree",
        CreatedAt = "created_at",
        ClosedAt = "closed_at",
        /// An address `git clone` takes over HTTPS for this repository.
        CloneUrl = "clone_url",
    }
}

impl Role {
    /// The field types that may carry this role.
    pub fn types(self) -> &'static [FieldType] {
        use FieldType as T;
        match self {
            Role::Status | Role::Health => &[T::Enum],
            Role::Reference
            | Role::Body
            | Role::Branch
            | Role::BaseBranch
            | Role::Worktree
            | Role::CloneUrl => &[T::Text],
            Role::Author | Role::Assignee => &[T::Text, T::Tags],
            Role::Labels => &[T::Tags],
            Role::Repository => &[T::Text, T::Ref],
            Role::CreatedAt | Role::ClosedAt => &[T::Datetime],
        }
    }

    /// Whether a field of type `ty` may carry this role.
    pub fn accepts(self, ty: FieldType) -> bool {
        self.types().contains(&ty)
    }
}

words! {
    /// What a resource is, and so which roles its fields must have. A later
    /// build may know more.
    pub enum Shape {
        /// A GitHub issue, a Jira ticket.
        Ticket = "ticket",
        /// A pull request.
        Change = "change",
        Repository = "repository",
        Branch = "branch",
        /// A Datadog monitor, a build.
        Monitor = "monitor",
    }
}

impl Shape {
    /// The roles a resource of this shape must give its fields.
    pub fn needs(self) -> &'static [Role] {
        match self {
            Shape::Ticket => &[Role::Status],
            Shape::Change => &[Role::Status, Role::Repository, Role::Branch],
            Shape::Repository => &[Role::Repository],
            Shape::Branch => &[Role::Repository, Role::Branch],
            Shape::Monitor => &[Role::Health],
        }
    }
}

words! {
    /// Where a `status` value stands, in words every plugin shares. A later
    /// build may know more.
    pub enum Category {
        Todo = "todo",
        Doing = "doing",
        Done = "done",
        Dropped = "dropped",
    }
}

words! {
    /// How an enum value reads. A plugin names a tone and the theme maps it
    /// to a colour: a plugin never names a colour. Serialised in snake_case;
    /// an unknown one refuses the manifest.
    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Tone {
        Ok = "ok",
        Warn = "warn",
        Error = "error",
        Info = "info",
        Neutral = "neutral",
    }
}
