//! Icon files a plugin ships. The app draws them and the daemon serves their
//! bytes, so a file is checked to hold plain shapes only: nothing that runs,
//! loads something else, or styles the shapes.

use std::hash::{DefaultHasher, Hasher};

use roxmltree::{Document, Node, ParsingOptions};

/// The largest icon file.
pub const MAX_ICON_BYTES: usize = 32 * 1024;

/// The most characters of an element's name an [`IconError::Element`] keeps.
const MAX_NAME_CHARS: usize = 32;

/// The elements an icon may hold: shapes, groups of them, and text that
/// describes them.
const PLAIN_ELEMENTS: [&str; 11] = [
    "svg", "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon", "title", "desc",
];

/// Why an icon file is refused. The text names the kind of problem and
/// quotes nothing from the file but an element's name, cut to 32 characters.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum IconError {
    #[error("the file is larger than 32 KiB")]
    TooLarge,
    #[error("the file is not an SVG document")]
    NotSvg,
    /// An element that is not a plain shape, by its local name.
    #[error("it holds a {0} element, and only plain shapes are allowed")]
    Element(String),
    #[error("it refers to something outside the file")]
    Reference,
    #[error("it holds a script or an event handler")]
    Script,
}

/// Plain shapes only. The file must be UTF-8 XML of at most
/// [`MAX_ICON_BYTES`], with no DTD (so no entity is ever expanded) and an
/// `svg` root; every element must be `svg`, `g`, `path`, `circle`,
/// `ellipse`, `rect`, `line`, `polyline`, `polygon`, `title` or `desc`; no
/// attribute may be an event handler (`on…`), an `href` that does not start
/// with `#`, or hold a `url(` that does not go on with `#`; and no style
/// sheet may be named before the document. Names are compared without their
/// namespace, and `on`, `href` and `url(` in any case, as HTML and CSS read
/// them.
pub fn check_svg(bytes: &[u8]) -> Result<(), IconError> {
    if bytes.len() > MAX_ICON_BYTES {
        return Err(IconError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| IconError::NotSvg)?;
    // The default options refuse a DTD.
    let doc = Document::parse_with_options(text, ParsingOptions::default())
        .map_err(|_| IconError::NotSvg)?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err(IconError::NotSvg);
    }
    for node in doc.descendants() {
        if node.pi().is_some_and(|pi| pi.target == "xml-stylesheet") {
            return Err(IconError::Reference);
        }
        if node.is_element() {
            check_element(node)?;
        }
    }
    Ok(())
}

/// One element and its attributes.
fn check_element(node: Node) -> Result<(), IconError> {
    let name = node.tag_name().name();
    if name == "script" {
        return Err(IconError::Script);
    }
    if !PLAIN_ELEMENTS.contains(&name) {
        return Err(IconError::Element(
            name.chars().take(MAX_NAME_CHARS).collect(),
        ));
    }
    for attr in node.attributes() {
        let name = attr.name();
        if name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("on")) {
            return Err(IconError::Script);
        }
        let value = attr.value();
        if name.eq_ignore_ascii_case("href") && !value.starts_with('#') {
            return Err(IconError::Reference);
        }
        if refers_outside(value) {
            return Err(IconError::Reference);
        }
    }
    Ok(())
}

/// Whether `value` holds a `url(`, in any case, that does not go on with
/// `#`.
fn refers_outside(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value
        .match_indices("url(")
        .any(|(at, url)| !value[at + url.len()..].starts_with('#'))
}

/// 16 hex digits that change when the bytes do.
pub fn icon_version(bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    format!("{:016x}", hasher.finish())
}
