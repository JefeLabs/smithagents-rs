//! Icon files: plain shapes pass, and anything that could run, load or draw
//! something else is refused.

use smithagents_plugin_host::{check_svg, icon_version, IconError, MAX_ICON_BYTES};

const PLAIN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g><path d="M4 4h16v16H4z"/><circle cx="12" cy="12" r="3"/></g></svg>"#;

fn svg(inner: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">{inner}</svg>"#
    )
}

#[test]
fn plain_shapes_pass() {
    assert_eq!(check_svg(PLAIN.as_bytes()), Ok(()));
}

#[test]
fn everything_else_is_refused() {
    // Review Focus 5
    assert_eq!(
        check_svg(svg("<script>alert(1)</script>").as_bytes()),
        Err(IconError::Script)
    );
    assert_eq!(
        check_svg(svg(r#"<path d="M0 0" onclick="x()"/>"#).as_bytes()),
        Err(IconError::Script)
    );
    assert_eq!(
        check_svg(svg("<foreignObject/>").as_bytes()),
        Err(IconError::Element("foreignObject".into()))
    );
    assert_eq!(
        check_svg(svg(r#"<image href="https://example.com/a.png"/>"#).as_bytes()),
        Err(IconError::Element("image".into()))
    );
    assert_eq!(
        check_svg(svg("<style>path{fill:red}</style>").as_bytes()),
        Err(IconError::Element("style".into()))
    );
    assert_eq!(
        check_svg(svg(r#"<path d="M0 0" xlink:href="https://example.com"/>"#).as_bytes()),
        Err(IconError::Reference)
    );
    assert_eq!(
        check_svg(svg(r#"<path d="M0 0" fill="url(https://example.com/x)"/>"#).as_bytes()),
        Err(IconError::Reference)
    );
    assert_eq!(
        check_svg(svg(r##"<path d="M0 0" fill="url(#g)"/>"##).as_bytes()),
        Ok(())
    );
    assert_eq!(
        check_svg(br#"<!DOCTYPE svg [<!ENTITY x "y">]><svg xmlns="http://www.w3.org/2000/svg"/>"#),
        Err(IconError::NotSvg)
    );
    assert_eq!(check_svg(b"<html/>"), Err(IconError::NotSvg));
    assert_eq!(check_svg(&[0xff, 0xfe]), Err(IconError::NotSvg));
    assert_eq!(
        check_svg(&vec![b' '; MAX_ICON_BYTES + 1]),
        Err(IconError::TooLarge)
    );
}

#[test]
fn a_reference_is_found_however_it_is_written() {
    // CSS reads `url(` in any case; HTML reads attribute names in any case.
    assert_eq!(
        check_svg(svg(r#"<path d="M0 0" style="fill: URL(https://example.com/x)"/>"#).as_bytes()),
        Err(IconError::Reference)
    );
    assert_eq!(
        check_svg(
            svg(r##"<path d="M0 0" fill="url(#a) url(https://example.com/x)"/>"##).as_bytes()
        ),
        Err(IconError::Reference)
    );
    assert_eq!(
        check_svg(svg(r#"<path d="M0 0" HREF="https://example.com"/>"#).as_bytes()),
        Err(IconError::Reference)
    );
    assert_eq!(
        check_svg(svg(r#"<path d="M0 0" ONLOAD="x()"/>"#).as_bytes()),
        Err(IconError::Script)
    );
    // A script in another namespace is still a script.
    assert_eq!(
        check_svg(
            svg(r#"<h:script xmlns:h="http://www.w3.org/1999/xhtml">x()</h:script>"#).as_bytes()
        ),
        Err(IconError::Script)
    );
    // A style sheet named before the document is a reference too.
    let linked = format!(
        r#"<?xml-stylesheet href="https://example.com/a.css"?>{}"#,
        svg("")
    );
    assert_eq!(check_svg(linked.as_bytes()), Err(IconError::Reference));
    // A local reference is fine.
    assert_eq!(
        check_svg(svg(r##"<g><path id="p" d="M0 0"/></g><path d="M0 0" href="#p"/>"##).as_bytes()),
        Ok(())
    );
}

#[test]
fn css_cannot_name_an_outside_resource_without_url() {
    // A CSS escape spells `url(` without the text, and these functions take
    // a quoted address: no plain shape needs a backslash or a quote.
    for attr in [
        r#"fill="\75 rl(https://example.com/x)""#,
        r#"style="mask-image:u\rl(https://example.com/x)""#,
        r#"style="mask-image:image-set('https://example.com/x' 1x)""#,
        r#"style="mask-image:src(&quot;https://example.com/x&quot;)""#,
        r#"style='mask-image:image("https://example.com/x")'"#,
    ] {
        assert_eq!(
            check_svg(svg(&format!(r#"<path d="M0 0" {attr}/>"#)).as_bytes()),
            Err(IconError::Reference),
            "{attr}"
        );
    }
}

#[test]
fn markup_in_text_is_refused() {
    // Markup once the bytes are put into an HTML page.
    assert_eq!(
        check_svg(
            svg("<title><![CDATA[</title><img src=x onerror=alert(1)>]]></title>").as_bytes()
        ),
        Err(IconError::Script)
    );
    assert_eq!(
        check_svg(
            svg("<title>Branches</title><desc>A branch &amp; its parent</desc><path d=\"M0 0\"/>")
                .as_bytes()
        ),
        Ok(())
    );
}

#[test]
fn markup_in_a_comment_or_an_instruction_is_refused() {
    // An HTML parser ends `<!-->`, `<!--->` and `<?` at the first `>`, so
    // what XML reads as their content would be markup.
    for inner in [
        "<title><!--></title><img src=x onerror=alert(1)>--></title>",
        "<title><!---></title><img src=x onerror=alert(1)>--></title>",
        "<?x ><img src=x onerror=alert(1)>?>",
        "<title><?x ><img src=x onerror=alert(1)>?></title>",
    ] {
        assert_eq!(
            check_svg(svg(inner).as_bytes()),
            Err(IconError::Script),
            "{inner}"
        );
    }
    // Before the document too.
    let before = format!("<!-- <img src=x onerror=alert(1)> -->{}", svg(""));
    assert_eq!(check_svg(before.as_bytes()), Err(IconError::Script));
    // What an editor leaves passes.
    let generated = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- Generator: Some Editor 1.0, SVG Export -->\n{}",
        svg("<!-- the outline --><path d=\"M0 0\"/><?editor keep?>")
    );
    assert_eq!(check_svg(generated.as_bytes()), Ok(()));
}

#[test]
fn every_element_is_an_svg_element() {
    assert_eq!(
        check_svg(br#"<svg><path d="M0 0"/></svg>"#),
        Err(IconError::NotSvg)
    );
    assert_eq!(
        check_svg(br#"<svg xmlns="https://example.com/ns"><path d="M0 0"/></svg>"#),
        Err(IconError::NotSvg)
    );
    assert_eq!(
        check_svg(svg(r#"<x:path xmlns:x="https://example.com/ns" d="M0 0"/>"#).as_bytes()),
        Err(IconError::Element("path".into()))
    );
    assert_eq!(
        check_svg(svg(r#"<g xmlns=""><path d="M0 0"/></g>"#).as_bytes()),
        Err(IconError::Element("g".into()))
    );
}

#[test]
fn elements_nest_at_most_64_deep() {
    // `svg` and `levels - 1` groups inside it.
    let nested = |levels: usize| {
        svg(&format!(
            "{}{}",
            "<g>".repeat(levels - 1),
            "</g>".repeat(levels - 1)
        ))
    };
    assert_eq!(check_svg(nested(64).as_bytes()), Ok(()));
    assert_eq!(check_svg(nested(65).as_bytes()), Err(IconError::TooDeep));
    assert_eq!(
        IconError::TooDeep.to_string(),
        "it nests elements more than 64 deep"
    );
    // As deep as the size limit allows.
    let deepest = nested(4_500);
    assert!(deepest.len() <= MAX_ICON_BYTES);
    assert_eq!(check_svg(deepest.as_bytes()), Err(IconError::TooDeep));
}

#[test]
fn an_element_name_is_kept_short() {
    let long = "a".repeat(200);
    let err = check_svg(svg(&format!("<{long}/>")).as_bytes()).unwrap_err();
    assert_eq!(err, IconError::Element("a".repeat(32)));
    assert_eq!(
        err.to_string(),
        format!(
            "it holds a {} element, and only plain shapes are allowed",
            "a".repeat(32)
        )
    );
}

#[test]
fn the_version_follows_the_bytes() {
    assert_eq!(icon_version(b"a"), icon_version(b"a"));
    assert_ne!(icon_version(b"a"), icon_version(b"b"));
    assert_eq!(icon_version(b"a").len(), 16);
    assert!(icon_version(b"a").chars().all(|c| c.is_ascii_hexdigit()));
}
