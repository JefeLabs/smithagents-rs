//! Icon files a plugin ships. The app draws them and the daemon serves their
//! bytes, so a file is checked to hold plain shapes only: no script or event
//! handler, no reference to anything outside the file, and no style sheet.
//! The daemon checks a file as it loads it, and the app checks the bytes it
//! is served again, before anything parses them as an SVG.

use std::hash::{DefaultHasher, Hasher};

use roxmltree::{Document, Node, NodeType, ParsingOptions};

/// The largest icon file.
pub const MAX_ICON_BYTES: usize = 32 * 1024;

/// The most characters of an element's name an [`IconError::Element`] keeps.
const MAX_NAME_CHARS: usize = 32;

/// The deepest elements may nest, the root being the first level.
const MAX_DEPTH: usize = 64;

/// The namespace every element must be in.
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";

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
    /// An element that is not a plain shape, or not in the SVG namespace, by
    /// its local name.
    #[error("it holds a {0} element, and only plain shapes are allowed")]
    Element(String),
    #[error("it refers to something outside the file")]
    Reference,
    #[error("it holds a script or an event handler")]
    Script,
    #[error("it nests elements more than 64 deep")]
    TooDeep,
}

/// Plain shapes only. The file must be UTF-8 XML of at most
/// [`MAX_ICON_BYTES`], with no DTD (so no entity is ever expanded) and an
/// `svg` root, with elements nested at most 64 deep. Every element must be
/// in the SVG namespace and be `svg`, `g`, `path`, `circle`, `ellipse`,
/// `rect`, `line`, `polyline`, `polygon`, `title` or `desc`. No attribute
/// may be an event handler (`on…`) or an `href` that does not start with
/// `#`, and no attribute's value may hold a backslash or a quote (with which
/// CSS can name an address without `url(`) or a `url(` that does not go on
/// with `#`. No text, comment or processing instruction may hold `<`, which
/// would be markup once the bytes are put into an HTML page (whose parser
/// ends a comment or an instruction sooner than XML does), and no style
/// sheet may be named before the document. Names are compared without their
/// namespace prefix, and `on`, `href` and `url(` in any case, as HTML and
/// CSS read them.
pub fn check_svg(bytes: &[u8]) -> Result<(), IconError> {
    if bytes.len() > MAX_ICON_BYTES {
        return Err(IconError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| IconError::NotSvg)?;
    // The default options refuse a DTD.
    let doc = Document::parse_with_options(text, ParsingOptions::default())
        .map_err(|_| IconError::NotSvg)?;
    let root = doc.root_element().tag_name();
    if root.name() != "svg" || root.namespace() != Some(SVG_NAMESPACE) {
        return Err(IconError::NotSvg);
    }
    doc.root()
        .children()
        .try_for_each(|node| check_node(node, 1))
}

/// `node`, at `depth` elements deep if it is an element, and what it holds.
/// Recurses at most [`MAX_DEPTH`] deep.
fn check_node(node: Node, depth: usize) -> Result<(), IconError> {
    match node.node_type() {
        NodeType::Element => {
            if depth > MAX_DEPTH {
                return Err(IconError::TooDeep);
            }
            check_element(node)?;
            node.children()
                .try_for_each(|child| check_node(child, depth + 1))
        }
        // A comment's text is its content.
        NodeType::Text | NodeType::Comment
            if node.text().is_some_and(|text| text.contains('<')) =>
        {
            Err(IconError::Script)
        }
        NodeType::PI => match node.pi() {
            Some(pi) if pi.target == "xml-stylesheet" => Err(IconError::Reference),
            Some(pi) if pi.value.is_some_and(|value| value.contains('<')) => Err(IconError::Script),
            _ => Ok(()),
        },
        NodeType::Root | NodeType::Text | NodeType::Comment => Ok(()),
    }
}

/// One element and its attributes.
fn check_element(node: Node) -> Result<(), IconError> {
    let name = node.tag_name();
    if name.name() == "script" {
        return Err(IconError::Script);
    }
    if name.namespace() != Some(SVG_NAMESPACE) || !PLAIN_ELEMENTS.contains(&name.name()) {
        return Err(IconError::Element(
            name.name().chars().take(MAX_NAME_CHARS).collect(),
        ));
    }
    for attr in node.attributes() {
        let name = attr.name();
        if name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("on")) {
            return Err(IconError::Script);
        }
        // As the parser decoded it: entities and character references are
        // already what they stand for.
        let value = attr.value();
        if name.eq_ignore_ascii_case("href") && !value.starts_with('#') {
            return Err(IconError::Reference);
        }
        if value.contains(['\\', '\'', '"']) || refers_outside(value) {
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
