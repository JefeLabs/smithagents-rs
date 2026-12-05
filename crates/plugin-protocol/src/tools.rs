//! The tools a plugin puts on the app's icon rail, and their icons. A tool
//! opens a view: one the manifest declares, or the default view of a
//! resource. Its full id is `<plugin id>:<tool id>` (`github:pulls`), which
//! is how the app knows it, so a tool's id should never change once shipped.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::manifest::{check_text, is_dashed_name, Manifest, ManifestError, MAX_LABEL_CHARS};

/// The most tools a plugin declares.
pub(crate) const MAX_TOOLS: usize = 16;
/// The most bytes of an icon's catalog name.
const MAX_ICON_NAME_BYTES: usize = 64;
/// The most bytes of an icon file's path, of its parts, and the most parts.
const MAX_ICON_PATH_BYTES: usize = 128;
const MAX_ICON_PART_BYTES: usize = 64;
const MAX_ICON_PARTS: usize = 3;

/// Where the app opens a tool's view. A later build may know more places.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Placement {
    /// The bottom pane, the home of integration tools.
    #[default]
    Bottom,
    /// The right pane, for small tools.
    Right,
}

impl Placement {
    /// The placement as a manifest writes it: `bottom` or `right`.
    pub fn name(self) -> &'static str {
        match self {
            Placement::Bottom => "bottom",
            Placement::Right => "right",
        }
    }
}

/// An icon, in one of two forms; a later build may know more. It is meant
/// to be drawn as one shape in the theme's icon colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum IconDecl {
    /// A name from the app's catalog, in the catalog's own spelling (Lucide,
    /// kebab case): `^[a-z][a-z0-9-]{0,63}$`. The daemon checks only the
    /// form; the app draws its fallback for a name it does not have.
    Name(String),
    /// An SVG file in the plugin's directory. After [`Manifest::parse`], a
    /// relative path of 1 to 3 parts of `[A-Za-z0-9._-]{1,64}`, none of
    /// which starts with `.`, ending in `.svg`, at most 128 bytes in all.
    /// Whether the file exists, and what it holds, is checked when the
    /// plugin loads.
    File { file: String },
}

impl<'de> Deserialize<'de> for IconDecl {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = IconDecl;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an icon catalog name string or a table with `file`")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<IconDecl, E> {
                Ok(IconDecl::Name(v.to_owned()))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<IconDecl, A::Error> {
                let mut file: Option<String> = None;
                let mut has_name = false;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "file" => {
                            if file.is_some() {
                                return Err(serde::de::Error::duplicate_field("file"));
                            }
                            file = Some(map.next_value()?);
                        }
                        "name" => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                            has_name = true;
                        }
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                if has_name {
                    return Err(serde::de::Error::custom(
                        "icon cannot specify both `file` and `name`",
                    ));
                }
                let file = file.ok_or_else(|| serde::de::Error::missing_field("file"))?;
                Ok(IconDecl::File { file })
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

impl IconDecl {
    /// The file's path, for the file form.
    fn file(&self) -> Option<&str> {
        match self {
            IconDecl::File { file } => Some(file),
            IconDecl::Name(_) => None,
        }
    }
}

/// An entry the plugin puts on the app's icon rail. After
/// [`Manifest::parse`], it names exactly one of `view` and `resource`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ToolDecl {
    /// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`, unique in
    /// the plugin.
    pub id: String,
    pub label: String,
    /// Without one, the tool uses the plugin's icon.
    #[serde(default)]
    pub icon: Option<IconDecl>,
    #[serde(default)]
    pub placement: Placement,
    /// The id of one of the manifest's `[[views]]`.
    #[serde(default)]
    pub view: Option<String>,
    /// A resource kind: the tool opens [`Manifest::default_view`] of it.
    #[serde(default)]
    pub resource: Option<String>,
}

impl Manifest {
    /// Every icon file the manifest names: the plugin's own first (with
    /// `None`), then each tool's (with its id), in manifest order. A
    /// catalog name is not a file and is not listed.
    pub fn icon_files(&self) -> Vec<(Option<&str>, &str)> {
        let own = self.icon().and_then(IconDecl::file).map(|f| (None, f));
        let tools = self
            .tools()
            .iter()
            .filter_map(|t| Some((Some(t.id.as_str()), t.icon.as_ref()?.file()?)));
        own.into_iter().chain(tools).collect()
    }
}

/// Checks the plugin's icon and its tools. Runs once the views are checked,
/// since a tool may name one.
pub(crate) fn check_tools(m: &Manifest) -> Result<(), ManifestError> {
    if let Some(icon) = m.icon() {
        check_icon(icon, None)?;
    }
    if m.tools().len() > MAX_TOOLS {
        return Err(ManifestError::TooManyTools);
    }
    let mut seen = HashSet::new();
    for t in m.tools() {
        if !is_tool_id(&t.id) {
            return Err(ManifestError::BadToolId(t.id.clone()));
        }
        if !seen.insert(t.id.as_str()) {
            return Err(ManifestError::DuplicateToolId(t.id.clone()));
        }
        check_text(&t.label, MAX_LABEL_CHARS, || {
            format!("tool {:?} label", t.id)
        })?;
        if let Some(icon) = &t.icon {
            check_icon(icon, Some(&t.id))?;
        }
        match (&t.view, &t.resource) {
            (Some(view), None) => {
                if !m.views().iter().any(|v| &v.id == view) {
                    return Err(ManifestError::UnknownView {
                        tool: t.id.clone(),
                        view: view.clone(),
                    });
                }
            }
            (None, Some(kind)) => {
                if m.resource(kind).is_none() {
                    return Err(ManifestError::UnknownViewResource {
                        at: format!("tool {:?}", t.id),
                        resource: kind.clone(),
                    });
                }
            }
            _ => return Err(ManifestError::ToolNeedsOneTarget(t.id.clone())),
        }
    }
    Ok(())
}

/// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`.
fn is_tool_id(id: &str) -> bool {
    id.len() <= 32 && is_dashed_name(id)
}

/// `Ok` if `icon` is well formed; else the error naming whose it is: the
/// tool `tool`, or the plugin's own with `None`.
fn check_icon(icon: &IconDecl, tool: Option<&str>) -> Result<(), ManifestError> {
    let ok = match icon {
        IconDecl::Name(name) => is_icon_name(name),
        IconDecl::File { file } => is_icon_file(file),
    };
    if ok {
        Ok(())
    } else {
        Err(ManifestError::BadIcon {
            tool: tool.map(str::to_owned),
        })
    }
}

/// `^[a-z][a-z0-9-]{0,63}$`
fn is_icon_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() <= MAX_ICON_NAME_BYTES
        && b.first().is_some_and(u8::is_ascii_lowercase)
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// A path that stays inside the plugin's directory however it is joined:
/// relative, 1 to 3 parts of `[A-Za-z0-9._-]{1,64}`, none starting with `.`
/// (so never `.` or `..`, and never hidden), ending in `.svg`, at most 128
/// bytes in all. A leading `/`, a doubled one and a `\` all fail the parts.
fn is_icon_file(path: &str) -> bool {
    let part_ok = |part: &str| {
        (1..=MAX_ICON_PART_BYTES).contains(&part.len())
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    path.len() <= MAX_ICON_PATH_BYTES
        && path.ends_with(".svg")
        && path.split('/').count() <= MAX_ICON_PARTS
        && path.split('/').all(part_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_sentence_states_the_limit_in_force() {
        let rule = ManifestError::TooManyTools.rule();
        assert!(rule.contains(&format!(" {MAX_TOOLS} ")), "{rule}");
    }
}
