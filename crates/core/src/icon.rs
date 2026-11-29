//! Icon files a plugin ships. The daemon serves their bytes, so a file is
//! checked, as the daemon loads it, to hold small line art only: plain
//! shapes with plain attributes and small numbers, no script or event
//! handler, no reference to anything outside the file, no style sheet,
//! filter, layer or nested viewport. That bounds what the file itself can
//! ask for, not what an SVG parser makes of it: the parser's work grows with
//! multipliers that compose (an arc's radius, the `viewBox`'s scale,
//! transforms, the stroker's tolerance), so passing this check does not make
//! a file safe to parse or draw, and the app draws no icon file for now.

use std::hash::{DefaultHasher, Hasher};

use roxmltree::{Document, Node, NodeType, ParsingOptions};

/// The largest icon file.
pub const MAX_ICON_BYTES: usize = 32 * 1024;

/// The most characters of an element's or an attribute's name an
/// [`IconError::Element`] or an [`IconError::Attribute`] keeps.
const MAX_NAME_CHARS: usize = 32;

/// The deepest elements may nest, the root being the first level.
const MAX_DEPTH: usize = 16;

/// The most elements an icon holds, the root among them.
const MAX_ELEMENTS: usize = 512;

/// The largest number an attribute may hold, in size, is 1,000,000: ten to
/// this power.
const MAX_NUMBER_PLACE: i64 = 6;

/// The most digits a number's exponent may have.
const MAX_EXPONENT_DIGITS: usize = 2;

/// The significant digits kept of a number to tell its value.
const KEPT_DIGITS: usize = 17;

/// How many times the picture's one side may be the other.
const MAX_SIDE_RATIO: f64 = 4.0;

/// The namespace of the `xml:` attributes.
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// The namespace of the `xlink:` attributes.
const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";

/// The namespace every element must be in.
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";

/// The elements an icon may hold: shapes, groups of them, and text that
/// describes them.
const PLAIN_ELEMENTS: [&str; 11] = [
    "svg", "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon", "title", "desc",
];

/// The elements that draw: the only ones that may have `opacity`.
const SHAPES: [&str; 7] = [
    "path", "circle", "ellipse", "rect", "line", "polyline", "polygon",
];

/// The attributes an element may have, by local name in any ASCII case,
/// besides `xml:space` and `xml:lang`.
const PLAIN_ATTRIBUTES: [&str; 37] = [
    "id",
    "class",
    "version",
    "viewBox",
    "width",
    "height",
    "preserveAspectRatio",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "d",
    "points",
    "transform",
    "fill",
    "fill-rule",
    "fill-opacity",
    "clip-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "color",
    "opacity",
    "role",
    "focusable",
    "aria-hidden",
    "aria-label",
];

/// Why an icon file is refused. The text names the kind of problem and
/// quotes nothing from the file but an element's or an attribute's name, cut
/// to 32 characters.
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
    #[error("it nests elements more than 16 deep")]
    TooDeep,
    /// An attribute that is not one of a plain shape's, by its local name.
    #[error("it holds a {0} attribute, and only a plain shape's attributes are allowed")]
    Attribute(String),
    /// A number over 1,000,000 in size, or with an exponent of more than
    /// two digits.
    #[error("it holds a number larger than 1,000,000")]
    Number,
    /// The root's `viewBox`, `width` or `height` is given twice (in any case
    /// or namespace), a `width` or `height` is not a plain number, or the
    /// `viewBox`, or the `width` and `height`, give a side that is not above
    /// 0 or is more than 4 times the other.
    #[error(
        "its picture's size is given twice or with a unit, or one side is not above 0 or is \
         more than 4 times the other"
    )]
    Proportions,
    #[error("it puts opacity on a group, and only a shape may have it")]
    GroupOpacity,
    #[error("it holds more than 512 elements")]
    TooMany,
}

/// Small line art only. The file must be UTF-8 XML of at most
/// [`MAX_ICON_BYTES`], with no DTD (so no entity is ever expanded) and an
/// `svg` root, with at most 512 elements nested at most 16 deep. Every
/// element must be in the SVG namespace and be `svg`, `g`, `path`, `circle`,
/// `ellipse`, `rect`, `line`, `polyline`, `polygon`, `title` or `desc`.
///
/// No attribute may be an event handler (`on…`) or an `href` that does not
/// start with `#`, and no attribute's value may hold a backslash or a quote
/// (with which CSS can name an address without `url(`) or a `url(` that
/// does not go on with `#`. Then every attribute must be one of a plain
/// shape's (the list in `PLAIN_ATTRIBUTES`, `xml:space` and `xml:lang`), so no
/// `style`, `filter`, `mask`, `clip-path`, font, dash, blend or `href` at
/// all; `opacity` may be on a shape only, never on `svg` or `g`, which would
/// make it a layer of its own; and every number in a value, as SVG writes
/// numbers, must be at most 1,000,000 in size once its exponent (of at most
/// two digits) is applied. A `#` and the colour or name after it hold no
/// number.
///
/// No text, comment or processing instruction may hold `<`, which would be
/// markup once the bytes are put into an HTML page (whose parser ends a
/// comment or an instruction sooner than XML does), and no style sheet may
/// be named before the document. The root is the only `svg` element: a
/// nested one is a viewport of its own. Last, the picture is not a strip:
/// the root gives each of `viewBox`, `width` and `height` at most once (in
/// any case or namespace), its `width` and `height` are plain numbers (no
/// unit, no `%`), and its `viewBox`, if it has one, is four numbers whose
/// width and height are above 0 and neither more than 4 times the other,
/// as are its `width` and `height` when it has both. They are read as an
/// SVG parser reads them: in that case exactly, in no namespace or the SVG,
/// XLink or XML one. Names are compared
/// without their namespace prefix, `on`, `href` and `url(` and the
/// attributes in any case, as HTML and CSS read them.
pub fn check_svg(bytes: &[u8]) -> Result<(), IconError> {
    if bytes.len() > MAX_ICON_BYTES {
        return Err(IconError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| IconError::NotSvg)?;
    // The default options refuse a DTD.
    let doc = Document::parse_with_options(text, ParsingOptions::default())
        .map_err(|_| IconError::NotSvg)?;
    let root = doc.root_element();
    let name = root.tag_name();
    if name.name() != "svg" || name.namespace() != Some(SVG_NAMESPACE) {
        return Err(IconError::NotSvg);
    }
    let mut elements = 0;
    doc.root()
        .children()
        .try_for_each(|node| check_node(node, 1, &mut elements))?;
    check_proportions(root)
}

/// `node`, at `depth` elements deep if it is an element, and what it holds,
/// counting the elements seen into `elements`. Recurses at most
/// [`MAX_DEPTH`] deep.
fn check_node(node: Node, depth: usize, elements: &mut usize) -> Result<(), IconError> {
    match node.node_type() {
        NodeType::Element => {
            if depth > MAX_DEPTH {
                return Err(IconError::TooDeep);
            }
            // A nested `svg` is a viewport, and a layer, of its own.
            if depth > 1 && node.tag_name().name() == "svg" {
                return Err(IconError::Element("svg".into()));
            }
            *elements += 1;
            if *elements > MAX_ELEMENTS {
                return Err(IconError::TooMany);
            }
            check_element(node)?;
            node.children()
                .try_for_each(|child| check_node(child, depth + 1, elements))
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
    let element = node.tag_name();
    if element.name() == "script" {
        return Err(IconError::Script);
    }
    if element.namespace() != Some(SVG_NAMESPACE) || !PLAIN_ELEMENTS.contains(&element.name()) {
        return Err(IconError::Element(short(element.name())));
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
        let plain = match attr.namespace() {
            Some(XML_NAMESPACE) => name == "space" || name == "lang",
            _ => PLAIN_ATTRIBUTES
                .iter()
                .any(|plain| plain.eq_ignore_ascii_case(name)),
        };
        if !plain {
            return Err(IconError::Attribute(short(name)));
        }
        if name.eq_ignore_ascii_case("opacity") && !SHAPES.contains(&element.name()) {
            return Err(IconError::GroupOpacity);
        }
        if Numbers::new(value).any(|number| number.is_none()) {
            return Err(IconError::Number);
        }
    }
    Ok(())
}

/// The root's picture: each of its `viewBox`, `width` and `height` given at
/// most once, the `width` and `height` plain numbers, and neither the
/// `viewBox` nor the `width` and `height` a strip.
fn check_proportions(root: Node) -> Result<(), IconError> {
    let within = |width: f64, height: f64| {
        width > 0.0
            && height > 0.0
            && width <= height * MAX_SIDE_RATIO
            && height <= width * MAX_SIDE_RATIO
    };
    let view_box = size_attribute(root, "viewBox")?;
    let plain = |value: Option<&str>| match value {
        Some(value) => plain_number(value).map(Some).ok_or(IconError::Proportions),
        None => Ok(None),
    };
    let width = plain(size_attribute(root, "width")?)?;
    let height = plain(size_attribute(root, "height")?)?;
    if let Some(view_box) = view_box {
        let numbers: Vec<_> = Numbers::new(view_box).take(5).collect();
        let fits = match numbers[..] {
            [Some(_), Some(_), Some(width), Some(height)] => within(width, height),
            _ => false,
        };
        if !fits {
            return Err(IconError::Proportions);
        }
    }
    if let (Some(width), Some(height)) = (width, height) {
        if !within(width, height) {
            return Err(IconError::Proportions);
        }
    }
    Ok(())
}

/// The value of the root's `name` attribute as an SVG parser reads it: in
/// that case exactly, in no namespace or the SVG, XLink or XML one; `None`
/// when it has none. Refused when the root has more than one attribute whose
/// local name is `name` in any case and namespace: which one counted would
/// depend on the reader.
fn size_attribute<'a>(root: Node<'a, '_>, name: &str) -> Result<Option<&'a str>, IconError> {
    let mut named = root
        .attributes()
        .filter(|attr| attr.name().eq_ignore_ascii_case(name));
    let first = named.next();
    if named.next().is_some() {
        return Err(IconError::Proportions);
    }
    let read = |namespace: Option<&str>| {
        matches!(
            namespace,
            None | Some(SVG_NAMESPACE) | Some(XLINK_NAMESPACE) | Some(XML_NAMESPACE)
        )
    };
    Ok(first
        .filter(|attr| attr.name() == name && read(attr.namespace()))
        .map(|attr| attr.value()))
}

/// `value` when it is one number and nothing else but spaces around it.
fn plain_number(value: &str) -> Option<f64> {
    let value = value.trim_matches(|c: char| c.is_ascii_whitespace());
    let mut numbers = Numbers::new(value);
    if !numbers.at_number() {
        return None;
    }
    let number = numbers.number()?;
    (numbers.at == value.len()).then_some(number)
}

/// `name`, cut to [`MAX_NAME_CHARS`].
fn short(name: &str) -> String {
    name.chars().take(MAX_NAME_CHARS).collect()
}

/// The numbers in an attribute's value, in order, as SVG writes numbers: an
/// optional sign, digits with an optional fraction (`1`, `1.5`, `.5`, `1.`),
/// and an optional exponent (`1e6`, `2E-3`). Each is its value when it is at
/// most 1,000,000 in size, else `None`, as is one whose exponent has
/// more than two digits. Anything else between them (spaces, commas, a
/// path's command letters, a word, a unit) is passed over, and a `#` with
/// the colour or name after it holds no number. A number's value is told
/// from its first [`KEPT_DIGITS`] significant digits and the place of the
/// first: no float is parsed from the text, whatever its length.
struct Numbers<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Numbers<'a> {
    fn new(value: &'a str) -> Self {
        Numbers {
            bytes: value.as_bytes(),
            at: 0,
        }
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.at + ahead).copied()
    }

    fn digit(&self, ahead: usize) -> bool {
        self.peek(ahead).is_some_and(|b| b.is_ascii_digit())
    }

    /// Whether a number starts here.
    fn at_number(&self) -> bool {
        let unsigned =
            |ahead| self.digit(ahead) || (self.peek(ahead) == Some(b'.') && self.digit(ahead + 1));
        match self.peek(0) {
            Some(b'+' | b'-') => unsigned(1),
            Some(_) => unsigned(0),
            None => false,
        }
    }

    /// Skips the digits from here, returning them.
    fn digits(&mut self) -> &'a [u8] {
        let start = self.at;
        while self.digit(0) {
            self.at += 1;
        }
        &self.bytes[start..self.at]
    }

    /// Reads the number that starts here.
    fn number(&mut self) -> Option<f64> {
        let negative = self.peek(0) == Some(b'-');
        if matches!(self.peek(0), Some(b'+' | b'-')) {
            self.at += 1;
        }
        let whole = self.digits();
        let mut fraction: &[u8] = &[];
        if self.peek(0) == Some(b'.') && (!whole.is_empty() || self.digit(1)) {
            self.at += 1;
            fraction = self.digits();
        }
        let mut exponent: i64 = 0;
        let mut long_exponent = false;
        if matches!(self.peek(0), Some(b'e' | b'E')) {
            let signed = matches!(self.peek(1), Some(b'+' | b'-'));
            let first = if signed { 2 } else { 1 };
            if self.digit(first) {
                let below = self.peek(1) == Some(b'-');
                self.at += first;
                let digits = self.digits();
                if digits.len() > MAX_EXPONENT_DIGITS {
                    long_exponent = true;
                } else {
                    let read = digits.iter().fold(0, |n, d| n * 10 + i64::from(d - b'0'));
                    exponent = if below { -read } else { read };
                }
            }
        }
        if long_exponent {
            return None;
        }
        let all = || whole.iter().chain(fraction).copied();
        // The place of the first significant digit: 0 for the units.
        let Some(first) = all().position(|d| d != b'0') else {
            return Some(0.0);
        };
        let place = whole.len() as i64 - 1 - first as i64 + exponent;
        if place > MAX_NUMBER_PLACE {
            return None;
        }
        // At the limit's place, only the limit itself: a one, then zeros.
        if place == MAX_NUMBER_PLACE
            && (all().nth(first) != Some(b'1') || !all().skip(first + 1).all(|d| d == b'0'))
        {
            return None;
        }
        let kept: Vec<u8> = all().skip(first).take(KEPT_DIGITS).collect();
        let mantissa = kept.iter().fold(0u64, |n, d| n * 10 + u64::from(d - b'0'));
        let power = (place - (kept.len() as i64 - 1)).clamp(-400, MAX_NUMBER_PLACE);
        let size = mantissa as f64 * 10f64.powi(power as i32);
        Some(if negative { -size } else { size })
    }
}

impl Iterator for Numbers<'_> {
    type Item = Option<f64>;

    fn next(&mut self) -> Option<Option<f64>> {
        while let Some(b) = self.peek(0) {
            if b == b'#' {
                self.at += 1;
                while self
                    .peek(0)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    self.at += 1;
                }
            } else if self.at_number() {
                return Some(self.number());
            } else {
                self.at += 1;
            }
        }
        None
    }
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
