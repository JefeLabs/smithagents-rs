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
    // A local reference is refused too, by its attribute: nothing an icon
    // may hold needs one.
    assert_eq!(
        check_svg(svg(r##"<g><path id="p" d="M0 0"/></g><path d="M0 0" href="#p"/>"##).as_bytes()),
        Err(IconError::Attribute("href".into()))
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
fn elements_nest_at_most_16_deep() {
    // `svg` and `levels - 1` groups inside it.
    let nested = |levels: usize| {
        svg(&format!(
            "{}{}",
            "<g>".repeat(levels - 1),
            "</g>".repeat(levels - 1)
        ))
    };
    assert_eq!(check_svg(nested(16).as_bytes()), Ok(()));
    assert_eq!(check_svg(nested(17).as_bytes()), Err(IconError::TooDeep));
    assert_eq!(
        IconError::TooDeep.to_string(),
        "it nests elements more than 16 deep"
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

/// `attrs` on a path, in [`svg`].
fn path_with(attrs: &str) -> Vec<u8> {
    svg(&format!(r#"<path d="M0 0h1" {attrs}/>"#)).into_bytes()
}

#[test]
fn only_a_plain_shapes_attributes_are_allowed() {
    for attr in [
        r#"style="fill:red""#,
        r#"filter="blur(9) blur(9)""#,
        r#"mask="none""#,
        r#"clip-path="none""#,
        r#"font="9px serif""#,
        r#"font-size="9""#,
        r#"stroke-dasharray="1 1""#,
        r#"stroke-dashoffset="1""#,
        r#"mix-blend-mode="multiply""#,
        r#"isolation="isolate""#,
        r#"xml:base="x""#,
        r#"data-x="1""#,
    ] {
        let name = attr.split('=').next().unwrap();
        let local = name.rsplit(':').next().unwrap();
        assert_eq!(
            check_svg(&path_with(attr)),
            Err(IconError::Attribute(local.into())),
            "{attr}"
        );
    }
    // The existing rules still answer first, as they did.
    assert_eq!(
        check_svg(&path_with(r#"onclick="x()""#)),
        Err(IconError::Script)
    );
    assert_eq!(
        check_svg(&path_with(r#"href="https://example.com""#)),
        Err(IconError::Reference)
    );
    assert_eq!(
        check_svg(&path_with(r#"style="fill:url(https://example.com/x)""#)),
        Err(IconError::Reference)
    );
    // An attribute's name is kept short, and nothing else of it is quoted.
    let long = "a".repeat(200);
    assert_eq!(
        check_svg(&path_with(&format!(r#"{long}="1""#))),
        Err(IconError::Attribute("a".repeat(32)))
    );
    assert_eq!(
        IconError::Attribute("style".into()).to_string(),
        "it holds a style attribute, and only a plain shape's attributes are allowed"
    );
}

#[test]
fn a_plain_shapes_attributes_pass_in_any_case() {
    let all = r##"<svg xmlns="http://www.w3.org/2000/svg" id="i" class="c" version="1.1" viewBox="0 0 24 24" width="24" height="24" preserveAspectRatio="xMidYMid meet" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" stroke-miterlimit="4" stroke-opacity="0.5" fill-opacity="0.5" fill-rule="evenodd" clip-rule="evenodd" color="#123456" role="img" focusable="false" aria-hidden="true" aria-label="An icon" xml:space="preserve" xml:lang="en"><g transform="translate(1 1) rotate(45 12 12)" fill-opacity="0.5"><path d="M0 0h1" opacity="0.5"/><circle cx="12" cy="12" r="3"/><ellipse cx="12" cy="12" rx="3" ry="2"/><rect x="1" y="1" width="2" height="2" rx="1" ry="1"/><line x1="0" y1="0" x2="1" y2="1"/><polyline points="0 0 1 1"/><polygon points="0,0 1,1 1,0"/></g></svg>"##;
    assert_eq!(check_svg(all.as_bytes()), Ok(()));
    let shouted = r#"<svg xmlns="http://www.w3.org/2000/svg" VIEWBOX="0 0 24 24"><path D="M0 0h1" Stroke-Width="2"/></svg>"#;
    assert_eq!(check_svg(shouted.as_bytes()), Ok(()));
}

#[test]
fn every_number_is_at_most_a_million() {
    for d in [
        "M1000000 0",
        "M-1000000 0",
        "M1e6 0",
        "M10e5 0",
        "M.1e7 0",
        "M1000000.000 0",
        "M999999.999 0",
        "M0.000001 0",
        "M1e-99 0",
        "M12 .297c-6.63 0-12 5.373-12 12 11.385.6.113.82-.258",
    ] {
        let file = svg(&format!(r#"<path d="{d}"/>"#));
        assert_eq!(check_svg(file.as_bytes()), Ok(()), "{d}");
    }
    for d in [
        "M1000001 0",
        "M-1000001 0",
        "M1000000.1 0",
        "M1e7 0",
        "M1e70 0",
        "M1e999999 0",
        "M1e-100 0",
        "M3e38 0",
        "M0 0A1e70 1e70 0 1 1 1e70 0",
    ] {
        let file = svg(&format!(r#"<path d="{d}"/>"#));
        assert_eq!(check_svg(file.as_bytes()), Err(IconError::Number), "{d}");
    }
    // A number of thirty thousand digits is refused, without a float parse.
    let long = format!("M{} 0", "9".repeat(30_000));
    let file = svg(&format!(r#"<path d="{long}"/>"#));
    assert!(file.len() <= MAX_ICON_BYTES);
    assert_eq!(check_svg(file.as_bytes()), Err(IconError::Number));
    // In any attribute.
    assert_eq!(
        check_svg(svg(r#"<circle r="3e38"/>"#).as_bytes()),
        Err(IconError::Number)
    );
    assert_eq!(
        check_svg(svg(r#"<g transform="scale(1e7)"><path d="M0 0h1"/></g>"#).as_bytes()),
        Err(IconError::Number)
    );
    // A colour or a word is no number.
    assert_eq!(
        check_svg(&path_with(r##"fill="#9e9e9e" stroke="currentColor""##)),
        Ok(())
    );
    assert_eq!(
        IconError::Number.to_string(),
        "it holds a number larger than 1,000,000"
    );
}

#[test]
fn the_picture_is_not_a_strip() {
    let with_root = |attrs: &str| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {attrs}><path d="M0 0h1"/></svg>"#)
    };
    for attrs in [
        r#"viewBox="0 0 96 24""#,
        r#"viewBox="0,0,24,96""#,
        r#"viewBox="0 0 1e6 25e4""#,
        r#"viewBox="-1e6-1e6 .4e6 1E5""#,
        r#"width="96" height="24""#,
        r#"width=" 24 ""#,
    ] {
        assert_eq!(check_svg(with_root(attrs).as_bytes()), Ok(()), "{attrs}");
    }
    for attrs in [
        r#"viewBox="0 0 98.4 24""#,
        r#"viewBox="0 0 24 98.4""#,
        r#"viewBox="0 0 1e6 24e4""#,
        r#"viewBox="0 0 0 24""#,
        r#"viewBox="0 0 -24 24""#,
        r#"viewBox="0 0 24""#,
        r#"width="100" height="24""#,
        r#"width="0" height="24""#,
        // With a unit or a percentage the sides cannot be compared.
        r#"width="24px" height="2400px""#,
        r#"width="24px" height="24px""#,
        r#"width="100%""#,
        r#"height="1in""#,
    ] {
        assert_eq!(
            check_svg(with_root(attrs).as_bytes()),
            Err(IconError::Proportions),
            "{attrs}"
        );
    }
}

#[test]
fn opacity_is_only_on_a_shape() {
    assert_eq!(
        check_svg(svg(r#"<g opacity="0.5"><path d="M0 0h1"/></g>"#).as_bytes()),
        Err(IconError::GroupOpacity)
    );
    let root = r#"<svg xmlns="http://www.w3.org/2000/svg" opacity="0.5"><path d="M0 0h1"/></svg>"#;
    assert_eq!(check_svg(root.as_bytes()), Err(IconError::GroupOpacity));
    assert_eq!(check_svg(&path_with(r#"opacity="0.5""#)), Ok(()));
    assert_eq!(
        check_svg(
            svg(r#"<g fill-opacity="0.5" stroke-opacity="0.5"><path d="M0 0h1"/></g>"#).as_bytes()
        ),
        Ok(())
    );
}

#[test]
fn an_icon_holds_at_most_512_elements() {
    // `svg` and `count - 1` paths.
    let with = |count: usize| svg(&r#"<path d="M0 0h1"/>"#.repeat(count - 1));
    assert_eq!(check_svg(with(512).as_bytes()), Ok(()));
    assert_eq!(check_svg(with(513).as_bytes()), Err(IconError::TooMany));
    assert_eq!(
        IconError::TooMany.to_string(),
        "it holds more than 512 elements"
    );
}

/// Six icons of the app's catalog, as `gpui-kit-assets` 0.11 bundles them
/// (Lucide's, ISC; the license is in `crates/app/licenses/LICENSE-LUCIDE`):
/// `check`, `x`, `plus`, `circle-dot`, `git-branch`, `git-pull-request`.
const CATALOG: [&str; 6] = [
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5" /></svg>"#,
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18" /><path d="m6 6 12 12" /></svg>"#,
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14" /><path d="M12 5v14" /></svg>"#,
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="1" /><circle cx="12" cy="12" r="10" /></svg>"#,
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 6a9 9 0 0 0-9 9V3" /><circle cx="18" cy="6" r="3" /><circle cx="6" cy="18" r="3" /></svg>"#,
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="18" cy="18" r="3" /><circle cx="6" cy="6" r="3" /><path d="M13 6h3a2 2 0 0 1 2 2v7" /><line x1="6" x2="6" y1="9" y2="21" /></svg>"#,
];

#[test]
fn the_catalogs_icons_and_the_shipped_ones_pass() {
    for (i, icon) in CATALOG.iter().enumerate() {
        assert_eq!(check_svg(icon.as_bytes()), Ok(()), "catalog icon {i}");
    }
    // Every icon file the repository ships for a plugin.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut shipped = Vec::new();
    for dir in ["plugins", "tools/plugins/tests/fixtures"] {
        svg_files(&root.join(dir), &mut shipped);
    }
    assert!(!shipped.is_empty(), "the pack tool's fixture ships one");
    for file in shipped {
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(check_svg(&bytes), Ok(()), "{}", file.display());
    }
}

/// Every `.svg` file under `dir`, into `found`.
fn svg_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            svg_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "svg") {
            found.push(path);
        }
    }
}

#[test]
fn what_the_parser_would_choke_on_is_refused() {
    // An arc split into some 10^11 curves, a circle into millions, filter
    // passes with no count, a style sheet, dashes, a layer.
    for (file, refusal) in [
        (
            svg(r#"<path d="M0 0A1e70 1e70 0 1 1 1e70 0"/>"#),
            IconError::Number,
        ),
        (svg(r#"<circle r="3e38"/>"#), IconError::Number),
        (
            svg(r#"<path d="M0 0h1" filter="blur(9) blur(9)"/>"#),
            IconError::Attribute("filter".into()),
        ),
        (
            svg(r#"<path d="M0 0h1" style="fill:red"/>"#),
            IconError::Attribute("style".into()),
        ),
        (
            svg(r#"<path d="M0 0h1" stroke-dasharray="1 1"/>"#),
            IconError::Attribute("stroke-dasharray".into()),
        ),
        (
            svg(r#"<g opacity="0.5"><path d="M0 0h1"/></g>"#),
            IconError::GroupOpacity,
        ),
    ] {
        assert_eq!(check_svg(file.as_bytes()), Err(refusal), "{file}");
    }
}

#[test]
fn the_size_is_read_as_a_parser_reads_it_and_given_once() {
    let root = |attrs: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:s="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {attrs}><path d="M0 0h1"/></svg>"#
        )
    };
    for attrs in [
        // A decoy in another case before the real one.
        r#"viewbox="0 0 24 24" viewBox="0 0 1 128""#,
        r#"viewBox="0 0 24 24" VIEWBOX="0 0 24 24""#,
        r#"width="24" Width="24" height="24""#,
        r#"height="24" s:height="24""#,
        // The real one under a prefix a parser reads.
        r#"s:viewBox="0 0 1 128""#,
        r#"xlink:viewBox="0 0 1 128""#,
        r#"s:width="1" height="128""#,
    ] {
        assert_eq!(
            check_svg(root(attrs).as_bytes()),
            Err(IconError::Proportions),
            "{attrs}"
        );
    }
    // A name in another case alone is no size: a parser does not read it.
    assert_eq!(check_svg(root(r#"viewbox="0 0 1 128""#).as_bytes()), Ok(()));
    assert_eq!(
        check_svg(root(r#"s:viewBox="0 0 24 24" width="24" height="24""#).as_bytes()),
        Ok(())
    );
}

#[test]
fn the_root_is_the_only_svg() {
    assert_eq!(
        check_svg(svg(r#"<svg viewBox="0 0 24 24"><path d="M0 0h1"/></svg>"#).as_bytes()),
        Err(IconError::Element("svg".into()))
    );
    assert_eq!(
        check_svg(svg(r#"<g><svg width="24" height="24"/></g>"#).as_bytes()),
        Err(IconError::Element("svg".into()))
    );
}
