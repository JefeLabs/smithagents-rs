//! Bundles of the daemon and their tar stream, on scratch folders only:
//! nothing here runs `ssh` or reaches another machine, and the app's real
//! home and daemons folder are never read (a test's are scratch folders).
//! `/usr/bin/tar` unpacks a stream as the other machine does; `mkfifo` makes
//! a pipe.

use std::env::consts::{ARCH, OS};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use smithagents_client::remote::{
    megabytes, tar_len, write_tar, Bundle, BundleError, BundleFile, BundleRoots, OwnDaemon,
};
use tar::{Archive, EntryType};
use tempfile::TempDir;

/// The largest size ustar's size field holds: eleven octal digits.
const USTAR_MAX_SIZE: u64 = 0o77_777_777_777;

/// Writes `bytes` at `path` with `mode`, making the folders it is in.
fn put(path: &Path, bytes: &[u8], mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A bundle in `folder`: a smithagentsd, and `plugins/a/` with `lib.so`
/// (0755, as `cargo plugins pack` makes a library) and `plugin.toml` (0644).
fn bundle_in(folder: &Path) {
    put(
        &folder.join("smithagentsd"),
        b"#!/bin/sh\necho daemon\n",
        0o755,
    );
    put(
        &folder.join("plugins/a/lib.so"),
        b"\x7fELF a library",
        0o755,
    );
    put(
        &folder.join("plugins/a/plugin.toml"),
        b"id = \"a\"\n",
        0o644,
    );
}

fn own(folder: &Path) -> OwnDaemon {
    OwnDaemon {
        os: OS.into(),
        arch: ARCH.into(),
        folder: folder.to_path_buf(),
    }
}

fn entry(path: &str, dir: bool, size: u64, mode: u32) -> BundleFile {
    BundleFile {
        path: PathBuf::from(path),
        dir,
        size,
        mode,
    }
}

/// Two kinds of machine that are not this one's, in the order the tests use
/// them: the brief's `linux-x86_64` and `linux-aarch64` unless this machine
/// is one of them.
fn two_other_kinds() -> [(&'static str, &'static str); 2] {
    let mut others = [
        ("linux", "x86_64"),
        ("linux", "aarch64"),
        ("macos", "x86_64"),
    ]
    .into_iter()
    .filter(|&kind| kind != (OS, ARCH));
    [others.next().unwrap(), others.next().unwrap()]
}

/// `write_tar`'s stream for `bundle`, which must succeed.
fn stream(bundle: &Bundle) -> Vec<u8> {
    let mut out = Vec::new();
    write_tar(bundle, &mut out).unwrap();
    out
}

/// What a refusal says, for every kind but `NoBundle`: its kind, its folder
/// and its file.
fn refusal(err: &BundleError) -> (&'static str, &Path, &Path) {
    match err {
        BundleError::NotAFile { folder, file } => ("NotAFile", folder, file),
        BundleError::TooLong { folder, file } => ("TooLong", folder, file),
        BundleError::Io { folder, file, .. } => ("Io", folder, file),
        BundleError::BadName { folder, file } => ("BadName", folder, file),
        BundleError::TooLarge { folder, file } => ("TooLarge", folder, file),
        BundleError::NoBundle { .. } => panic!("not a refusal: {err:?}"),
    }
}

/// `err`'s text names no path: not the scratch folder, not the bundle's
/// folder, not the file it is about.
fn names_no_path(err: &BundleError, scratch: &Path) {
    let text = err.to_string();
    assert!(!text.contains(&*scratch.to_string_lossy()), "{text}");
    let (_, folder, file) = refusal(err);
    assert!(!text.contains(&*folder.to_string_lossy()), "{text}");
    assert!(!text.contains(&*file.to_string_lossy()), "{text}");
}

#[test]
fn the_first_bundle_wins_and_a_missing_one_names_its_folder() {
    let scratch = TempDir::new().unwrap();
    let [(found_os, found_arch), (missing_os, missing_arch)] = two_other_kinds();
    let a = scratch.path().join("own");
    bundle_in(&a);
    let d = scratch.path().join("daemons");
    bundle_in(&d.join(format!("{found_os}-{found_arch}")));
    // A bundle of this machine's kind in the daemons folder too: the app's
    // own comes first.
    bundle_in(&d.join(format!("{OS}-{ARCH}")));
    let roots = BundleRoots {
        own: Some(own(&a)),
        daemons_dir: d.clone(),
    };

    assert_eq!(roots.find(OS, ARCH).unwrap().folder, a);
    assert_eq!(
        roots.find(found_os, found_arch).unwrap().folder,
        d.join(format!("{found_os}-{found_arch}"))
    );
    let missing = d.join(format!("{missing_os}-{missing_arch}"));
    assert!(
        matches!(roots.find(missing_os, missing_arch),
                 Err(BundleError::NoBundle { folder: Some(ref f) }) if *f == missing),
        "{:?}",
        roots.find(missing_os, missing_arch)
    );
    // A 32-character word is a kind of machine too.
    let long = "a".repeat(32);
    assert!(matches!(roots.find("linux", &long),
                     Err(BundleError::NoBundle { folder: Some(f) }) if f == d.join(format!("linux-{long}"))));

    // The app's own folder without a smithagentsd: the daemons folder's
    // bundle of this kind, and without that, the daemons folder is named.
    let empty = scratch.path().join("empty-own");
    fs::create_dir_all(empty.join("plugins")).unwrap();
    let roots = BundleRoots {
        own: Some(own(&empty)),
        daemons_dir: d.clone(),
    };
    assert_eq!(
        roots.find(OS, ARCH).unwrap().folder,
        d.join(format!("{OS}-{ARCH}"))
    );
    let roots = BundleRoots {
        own: Some(own(&empty)),
        daemons_dir: scratch.path().join("no-daemons"),
    };
    assert!(matches!(roots.find(OS, ARCH),
                     Err(BundleError::NoBundle { folder: Some(f) })
                         if f == scratch.path().join("no-daemons").join(format!("{OS}-{ARCH}"))));
    // No own daemon at all: the daemons folder only.
    let roots = BundleRoots {
        own: None,
        daemons_dir: d.clone(),
    };
    assert_eq!(
        roots.find(OS, ARCH).unwrap().folder,
        d.join(format!("{OS}-{ARCH}"))
    );

    let home = scratch.path().join("home");
    let bin = scratch.path().join("app").join("smithagentsd");
    let for_app = BundleRoots::for_app(&home, &bin, Some("/path/to/elsewhere".into()));
    assert_eq!(for_app.daemons_dir, PathBuf::from("/path/to/elsewhere"));
    assert_eq!(for_app.own, Some(own(&scratch.path().join("app"))));
    assert_eq!(
        BundleRoots::for_app(&home, &bin, Some("".into())).daemons_dir,
        home.join("daemons")
    );
    assert_eq!(
        BundleRoots::for_app(&home, &bin, None).daemons_dir,
        home.join("daemons")
    );
}

#[test]
fn a_kind_that_cannot_name_a_folder_finds_nothing() {
    let scratch = TempDir::new().unwrap();
    let d = scratch.path().join("daemons");
    // Where such words would lead if they were joined: a bundle in each, so a
    // word that steered the path would find one.
    bundle_in(&d);
    bundle_in(&scratch.path().join("x-x86_64"));
    bundle_in(&d.join("linux-x86_64"));
    let roots = BundleRoots {
        own: Some(own(&d)),
        daemons_dir: d.clone(),
    };
    let long = "a".repeat(33);
    let upper_os = OS.to_uppercase();
    let words = [
        ("../x", "x86_64"),
        ("linux", "x86_64/.."),
        ("..", "x86_64"),
        ("linux", ".."),
        ("/", "x86_64"),
        ("linux", "/x86_64"),
        ("linux/x86_64", "x"),
        ("Linux", "x86_64"),
        ("linux", "X86_64"),
        (upper_os.as_str(), ARCH),
        ("", "x86_64"),
        ("linux", ""),
        ("linux", long.as_str()),
        (long.as_str(), "x86_64"),
        ("linux\n", "x86_64"),
        ("linux", "x86_64\n"),
        ("linux", "x86_64\r"),
        ("linux", "x86-64"),
        ("linux", "x86_64 "),
        ("linux", "x86\u{0}64"),
        ("lin\u{1b}ux", "x86_64"),
        ("linüx", "x86_64"),
    ];
    for (os, arch) in words {
        assert!(
            matches!(
                roots.find(os, arch),
                Err(BundleError::NoBundle { folder: None })
            ),
            "{os:?} {arch:?}: {:?}",
            roots.find(os, arch)
        );
    }
}

#[test]
fn only_the_daemon_and_its_plugins_are_taken() {
    let scratch = TempDir::new().unwrap();
    let a = scratch.path().join("MacOS");
    bundle_in(&a);
    // The rest of the app's own folder is never taken.
    put(&a.join("host-desktop"), b"the app", 0o755);
    put(&a.join("deps/libother.so"), b"other", 0o755);
    put(&a.join(".hidden"), b"x", 0o644);
    let roots = BundleRoots {
        own: Some(own(&a)),
        daemons_dir: scratch.path().join("daemons"),
    };

    let bundle = roots.find(OS, ARCH).unwrap();

    let daemon = b"#!/bin/sh\necho daemon\n".len() as u64;
    let lib = b"\x7fELF a library".len() as u64;
    let toml = b"id = \"a\"\n".len() as u64;
    assert_eq!(
        bundle,
        Bundle {
            folder: a.clone(),
            files: vec![
                entry("smithagentsd", false, daemon, 0o700),
                entry("plugins", true, 0, 0o700),
                entry("plugins/a", true, 0, 0o700),
                entry("plugins/a/lib.so", false, lib, 0o700),
                entry("plugins/a/plugin.toml", false, toml, 0o600),
            ],
            size: daemon + lib + toml,
        }
    );
    assert_eq!(Bundle::read(&a).unwrap(), bundle);

    // Without plugins/, the bundle is its smithagentsd alone.
    let bare = scratch.path().join("bare");
    put(&bare.join("smithagentsd"), b"d", 0o755);
    assert_eq!(
        Bundle::read(&bare).unwrap().files,
        [entry("smithagentsd", false, 1, 0o700)]
    );
}

#[test]
fn modes_are_sent_by_one_rule_and_names_in_order() {
    let scratch = TempDir::new().unwrap();
    let b = scratch.path().join("b");
    // On disk: set-user-id, a sticky folder, group- and other-writable files,
    // a daemon that is not executable there.
    put(&b.join("smithagentsd"), b"d", 0o644);
    put(&b.join("plugins/z.so"), b"z", 0o4775);
    put(&b.join("plugins/b/x"), b"x", 0o666);
    put(&b.join("plugins/b.txt"), b"t", 0o604);
    put(&b.join("plugins/c/owner-only"), b"o", 0o100);
    put(&b.join("plugins/c/group-only"), b"g", 0o650);
    put(&b.join("plugins/c/read-only"), b"r", 0o400);
    fs::set_permissions(b.join("plugins"), fs::Permissions::from_mode(0o1777)).unwrap();
    fs::set_permissions(b.join("plugins/b"), fs::Permissions::from_mode(0o777)).unwrap();

    let bundle = Bundle::read(&b).unwrap();

    // Each folder before what it holds, each folder's names in byte order.
    assert_eq!(
        bundle.files,
        [
            entry("smithagentsd", false, 1, 0o700),
            entry("plugins", true, 0, 0o700),
            entry("plugins/b", true, 0, 0o700),
            entry("plugins/b/x", false, 1, 0o600),
            entry("plugins/b.txt", false, 1, 0o600),
            entry("plugins/c", true, 0, 0o700),
            entry("plugins/c/group-only", false, 1, 0o700),
            entry("plugins/c/owner-only", false, 1, 0o700),
            entry("plugins/c/read-only", false, 1, 0o600),
            entry("plugins/z.so", false, 1, 0o700),
        ]
    );
    assert_eq!(bundle.size, 7);
}

#[test]
fn a_link_or_special_file_in_a_bundle_is_refused() {
    let scratch = TempDir::new().unwrap();
    let outside = scratch.path().join("outside");
    put(&outside.join("secret"), b"outside the bundle", 0o644);

    type Spoil = fn(&Path, &Path);
    let cases: [(&str, Spoil, &str); 11] = [
        (
            "a link to a folder outside",
            |b, outside| symlink(outside, b.join("plugins/x")).unwrap(),
            "plugins/x",
        ),
        (
            "a link to a file outside",
            |b, outside| symlink(outside.join("secret"), b.join("plugins/a/secret")).unwrap(),
            "plugins/a/secret",
        ),
        (
            "a link to a file inside",
            |b, _| symlink("plugin.toml", b.join("plugins/a/same.toml")).unwrap(),
            "plugins/a/same.toml",
        ),
        (
            "a dangling link",
            |b, _| symlink("nothing-here", b.join("plugins/a/gone")).unwrap(),
            "plugins/a/gone",
        ),
        (
            "a link up and out",
            |b, _| symlink("../../..", b.join("plugins/a/up")).unwrap(),
            "plugins/a/up",
        ),
        (
            "smithagentsd a link",
            |b, outside| {
                fs::remove_file(b.join("smithagentsd")).unwrap();
                symlink(outside.join("secret"), b.join("smithagentsd")).unwrap();
            },
            "smithagentsd",
        ),
        (
            "smithagentsd a folder",
            |b, _| {
                fs::remove_file(b.join("smithagentsd")).unwrap();
                fs::create_dir(b.join("smithagentsd")).unwrap();
            },
            "smithagentsd",
        ),
        (
            "plugins a link",
            |b, outside| {
                fs::remove_dir_all(b.join("plugins")).unwrap();
                symlink(outside, b.join("plugins")).unwrap();
            },
            "plugins",
        ),
        (
            "plugins a file",
            |b, _| {
                fs::remove_dir_all(b.join("plugins")).unwrap();
                put(&b.join("plugins"), b"not a folder", 0o644);
            },
            "plugins",
        ),
        (
            "a pipe",
            |b, _| {
                let made = Command::new("mkfifo")
                    .arg(b.join("plugins/a/pipe"))
                    .status()
                    .unwrap();
                assert!(made.success());
            },
            "plugins/a/pipe",
        ),
        (
            "a socket",
            |b, _| {
                // Bound and dropped: the socket file stays.
                drop(UnixListener::bind(b.join("plugins/a/sock")).unwrap());
            },
            "plugins/a/sock",
        ),
    ];
    for (i, (what, spoil, file)) in cases.into_iter().enumerate() {
        let b = scratch.path().join(format!("b{i}"));
        bundle_in(&b);
        spoil(&b, &outside);
        let err = Bundle::read(&b).unwrap_err();
        assert_eq!(
            refusal(&err),
            ("NotAFile", b.as_path(), Path::new(file)),
            "{what}"
        );
        names_no_path(&err, scratch.path());
        // `find` reads the same and refuses the same.
        let roots = BundleRoots {
            own: None,
            daemons_dir: scratch.path().to_path_buf(),
        };
        fs::rename(&b, scratch.path().join("linux-x86_64")).unwrap();
        let err = roots.find("linux", "x86_64").unwrap_err();
        let moved = scratch.path().join("linux-x86_64");
        assert_eq!(
            refusal(&err),
            ("NotAFile", moved.as_path(), Path::new(file)),
            "{what}"
        );
        fs::rename(&moved, &b).unwrap();
    }
}

#[test]
fn a_hard_link_is_sent_as_the_file_it_is() {
    let scratch = TempDir::new().unwrap();
    let b = scratch.path().join("b");
    bundle_in(&b);
    // As cargo's target/debug/smithagentsd is a second name of a file in
    // deps/: a hard link is a regular file, whatever its other name.
    put(
        &scratch.path().join("elsewhere.so"),
        b"one file, two names",
        0o755,
    );
    fs::hard_link(
        scratch.path().join("elsewhere.so"),
        b.join("plugins/a/linked.so"),
    )
    .unwrap();

    let bundle = Bundle::read(&b).unwrap();
    assert!(bundle
        .files
        .contains(&entry("plugins/a/linked.so", false, 19, 0o700)));

    let out = stream(&bundle);
    let mut archive = Archive::new(&out[..]);
    let mut seen = false;
    for e in archive.entries().unwrap() {
        let mut e = e.unwrap();
        assert!(matches!(
            e.header().entry_type(),
            EntryType::Regular | EntryType::Directory
        ));
        assert_eq!(e.header().link_name_bytes(), None);
        if e.path().unwrap() == Path::new("plugins/a/linked.so") {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut e, &mut bytes).unwrap();
            assert_eq!(bytes, b"one file, two names");
            seen = true;
        }
    }
    assert!(seen);
}

#[test]
fn a_name_that_is_not_plain_text_is_refused() {
    let scratch = TempDir::new().unwrap();
    // Each name, and how the error carries it: as shown text, never its own
    // characters.
    let names = [
        ("line\nbreak.so", "line break.so"),
        ("tab\there", "tab here"),
        ("esc\u{1b}[31m", "esc [31m"),
        ("\u{202e}os.txt", " os.txt"),
        ("zero\u{200b}width", "zero width"),
        ("both\n\u{202e}kinds.so", "both kinds.so"),
    ];
    for (i, (name, shown)) in names.into_iter().enumerate() {
        let b = scratch.path().join(format!("b{i}"));
        bundle_in(&b);
        put(&b.join("plugins/a").join(name), b"x", 0o644);
        let err = Bundle::read(&b).unwrap_err();
        let file = PathBuf::from(format!("plugins/a/{shown}"));
        assert_eq!(
            refusal(&err),
            ("BadName", b.as_path(), file.as_path()),
            "{name:?}"
        );
        names_no_path(&err, scratch.path());
        // Neither its Debug nor its Display holds one of the name's hidden
        // characters, nor an escape that spells one out.
        let (debug, display) = (format!("{err:?}"), err.to_string());
        for raw in [
            "\n", "\t", "\u{1b}", "\u{202e}", "\u{200b}", "\\n", "\\t", "\\u{",
        ] {
            assert!(!debug.contains(raw), "{name:?}: {raw:?} in {debug}");
            assert!(!display.contains(raw), "{name:?}: {raw:?} in {display}");
        }
        // A folder of such a name is refused before anything in it is read
        // (a link there would be NotAFile).
        let c = scratch.path().join(format!("c{i}"));
        bundle_in(&c);
        fs::create_dir(c.join("plugins").join(name)).unwrap();
        symlink("nothing", c.join("plugins").join(name).join("link")).unwrap();
        let err = Bundle::read(&c).unwrap_err();
        let file = PathBuf::from(format!("plugins/{shown}"));
        assert_eq!(
            refusal(&err),
            ("BadName", c.as_path(), file.as_path()),
            "{name:?}"
        );
    }

    // A long one is carried in 128 characters at most.
    let b = scratch.path().join("long");
    bundle_in(&b);
    put(
        &b.join("plugins/a").join(format!("{}\n", "x".repeat(150))),
        b"x",
        0o644,
    );
    let err = Bundle::read(&b).unwrap_err();
    let (kind, _, file) = refusal(&err);
    let file = file.to_str().unwrap();
    assert_eq!(kind, "BadName");
    assert_eq!(file.chars().count(), 128, "{file}");
    assert!(
        file.starts_with("plugins/a/xxx") && file.ends_with('…'),
        "{file}"
    );

    // A name that is not UTF-8, where the file system can hold one (macOS's
    // cannot: bundle.rs's own tests cover it there).
    let b = scratch.path().join("not-utf8");
    bundle_in(&b);
    let name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff.so");
    if fs::write(b.join("plugins/a").join(name), b"x").is_ok() {
        let err = Bundle::read(&b).unwrap_err();
        assert_eq!(
            refusal(&err),
            ("BadName", b.as_path(), Path::new("plugins/a/\u{fffd}.so"))
        );
    }
}

#[test]
fn a_name_ustar_cannot_hold_is_refused_and_not_walked_into() {
    let scratch = TempDir::new().unwrap();

    // 100 bytes is ustar's name, with plugins/ in its prefix: taken.
    let b = scratch.path().join("hundred");
    bundle_in(&b);
    put(&b.join("plugins").join("n".repeat(100)), b"x", 0o644);
    assert!(Bundle::read(&b).is_ok());

    // 101 bytes after plugins/ fits nowhere.
    let b = scratch.path().join("long-name");
    bundle_in(&b);
    put(&b.join("plugins").join("n".repeat(101)), b"x", 0o644);
    let err = Bundle::read(&b).unwrap_err();
    let file = Path::new("plugins").join("n".repeat(101));
    assert_eq!(refusal(&err), ("TooLong", b.as_path(), file.as_path()));
    names_no_path(&err, scratch.path());

    // Three folders of 90 bytes: the third cannot be split into a prefix of
    // 155 bytes and a name of 100, and what it holds is never looked at (a
    // link there would be NotAFile).
    let b = scratch.path().join("long-path");
    bundle_in(&b);
    let n90 = "f".repeat(90);
    let third = Path::new("plugins").join(&n90).join(&n90).join(&n90);
    fs::create_dir_all(b.join(&third)).unwrap();
    symlink("nothing", b.join(&third).join("link")).unwrap();
    let err = Bundle::read(&b).unwrap_err();
    assert_eq!(refusal(&err), ("TooLong", b.as_path(), third.as_path()));
}

#[test]
fn a_folder_nested_deeper_than_ustar_holds_is_refused_where_it_stops_fitting() {
    let scratch = TempDir::new().unwrap();
    let b = scratch.path().join("deep");
    bundle_in(&b);
    let mut deepest = PathBuf::from("plugins");
    for _ in 0..200 {
        deepest.push("d");
    }
    fs::create_dir_all(b.join(&deepest)).unwrap();
    symlink("nothing", b.join(&deepest).join("link")).unwrap();

    let err = Bundle::read(&b).unwrap_err();

    // plugins/ and k folders `d/` are 8 + 2k bytes; the longest prefix that
    // fits (155 bytes) holds plugins and 74 of them, and the 100-byte name
    // the next 50: the 125th folder is the first that does not fit, and the
    // walk goes no deeper.
    let mut first_too_deep = PathBuf::from("plugins");
    for _ in 0..125 {
        first_too_deep.push("d");
    }
    assert_eq!(
        refusal(&err),
        ("TooLong", b.as_path(), first_too_deep.as_path())
    );
}

#[test]
fn a_file_ustar_cannot_size_is_refused_and_a_bundle_has_no_limit_of_its_own() {
    let scratch = TempDir::new().unwrap();
    let b = scratch.path().join("b");
    bundle_in(&b);
    // Sparse files: no room is taken on disk. Where the file system took
    // room for the first all the same (it has no sparse files), the test
    // stops there: it never writes a second 8 GiB.
    let largest = fs::File::create(b.join("plugins/a/largest.bin")).unwrap();
    largest.set_len(USTAR_MAX_SIZE).unwrap();
    let taken = fs::metadata(b.join("plugins/a/largest.bin"))
        .unwrap()
        .blocks()
        * 512;
    if taken > 1024 * 1024 {
        drop(largest);
        fs::remove_file(b.join("plugins/a/largest.bin")).unwrap();
        eprintln!("skipped: this file system wrote {taken} bytes for a sparse file");
        return;
    }
    let second = fs::File::create(b.join("plugins/a/second.bin")).unwrap();
    second.set_len(USTAR_MAX_SIZE).unwrap();

    let bundle = Bundle::read(&b).unwrap();
    assert!(bundle.size > 2 * USTAR_MAX_SIZE);
    // A header and a block of data each for smithagentsd, lib.so and
    // plugin.toml; a header each for plugins/ and plugins/a/; a header and
    // the data padded to whole blocks for each large file; two end blocks.
    let large = 512 + USTAR_MAX_SIZE.div_ceil(512) * 512;
    assert_eq!(tar_len(&bundle), 3 * 1024 + 2 * 512 + 2 * large + 1024);

    // One byte more than ustar's size field holds.
    second.set_len(USTAR_MAX_SIZE + 1).unwrap();
    let err = Bundle::read(&b).unwrap_err();
    assert_eq!(
        refusal(&err),
        ("TooLarge", b.as_path(), Path::new("plugins/a/second.bin"))
    );
    names_no_path(&err, scratch.path());
}

#[test]
fn the_bundles_own_folder_may_be_a_link() {
    let scratch = TempDir::new().unwrap();
    // The owner points the daemons folder's entry at a build's output.
    let built = scratch.path().join("build-output");
    bundle_in(&built);
    let d = scratch.path().join("daemons");
    fs::create_dir(&d).unwrap();
    symlink(&built, d.join("linux-x86_64")).unwrap();
    let roots = BundleRoots {
        own: None,
        daemons_dir: d.clone(),
    };

    let bundle = roots.find("linux", "x86_64").unwrap();

    assert_eq!(bundle.folder, d.join("linux-x86_64"));
    assert_eq!(bundle.files, Bundle::read(&built).unwrap().files);
    let out = stream(&bundle);
    assert_eq!(out, stream(&Bundle::read(&built).unwrap()));
    // What is inside it is still refused through a link.
    symlink(scratch.path(), built.join("plugins/up")).unwrap();
    let err = roots.find("linux", "x86_64").unwrap_err();
    let in_link = d.join("linux-x86_64");
    assert_eq!(
        refusal(&err),
        ("NotAFile", in_link.as_path(), Path::new("plugins/up"))
    );
}

#[test]
fn the_tar_stream_has_the_modes_and_nothing_else() {
    let scratch = TempDir::new().unwrap();
    let b = scratch.path().join("b");
    put(&b.join("smithagentsd"), b"#!/bin/sh\necho daemon\n", 0o755);
    for size in [0usize, 1, 511, 512, 513] {
        let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        put(&b.join(format!("plugins/sizes/f{size}")), &bytes, 0o644);
    }
    put(&b.join("plugins/a/lib.so"), b"\x7fELF a library", 0o4755);
    fs::create_dir_all(b.join("plugins/empty")).unwrap();
    fs::set_permissions(b.join("plugins/a"), fs::Permissions::from_mode(0o1777)).unwrap();
    let bundle = Bundle::read(&b).unwrap();

    let out = stream(&bundle);

    assert_eq!(out.len() as u64, tar_len(&bundle));
    assert_eq!(out, stream(&bundle), "the same bundle makes the same bytes");
    assert!(out.ends_with(&[0; 1024]));
    let scratch_text = scratch.path().to_string_lossy();
    assert!(!out
        .windows(scratch_text.len())
        .any(|w| w == scratch_text.as_bytes()));

    // Read back: exactly the bundle's entries, in its order, each a ustar
    // header with nothing of this computer in it.
    let mut archive = Archive::new(&out[..]);
    let mut listed = Vec::new();
    for e in archive.entries().unwrap() {
        let mut e = e.unwrap();
        let header = e.header().clone();
        let name = String::from_utf8(header.path_bytes().into_owned()).unwrap();
        assert!(header.as_ustar().is_some(), "{name}: not a ustar header");
        assert!(
            !name.starts_with('/') && !name.split('/').any(|part| part == ".."),
            "{name}"
        );
        assert_eq!(header.uid().unwrap(), 0, "{name}");
        assert_eq!(header.gid().unwrap(), 0, "{name}");
        assert_eq!(header.mtime().unwrap(), 0, "{name}");
        assert_eq!(header.username_bytes(), Some(&b""[..]), "{name}");
        assert_eq!(header.groupname_bytes(), Some(&b""[..]), "{name}");
        assert_eq!(header.device_major().unwrap(), Some(0), "{name}");
        assert_eq!(header.device_minor().unwrap(), Some(0), "{name}");
        assert_eq!(header.link_name_bytes(), None, "{name}");
        let ustar = header.as_ustar().unwrap();
        assert!(
            ustar.uname.iter().chain(&ustar.gname).all(|&b| b == 0),
            "{name}"
        );
        let mode = header.mode().unwrap();
        assert_eq!(mode & 0o7077, 0, "{name}: {mode:o}");
        let dir = match header.entry_type() {
            EntryType::Directory => true,
            EntryType::Regular => false,
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!(name.ends_with('/'), dir, "{name}");
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut e, &mut bytes).unwrap();
        listed.push((
            name.trim_end_matches('/').to_owned(),
            dir,
            bytes.len() as u64,
            mode,
        ));
    }
    let expected: Vec<_> = bundle
        .files
        .iter()
        .map(|f| (f.path.to_str().unwrap().to_owned(), f.dir, f.size, f.mode))
        .collect();
    assert_eq!(listed, expected);
    assert!(listed.contains(&("plugins/a/lib.so".into(), false, 14, 0o700)));
    assert!(listed.contains(&("plugins/sizes/f0".into(), false, 0, 0o600)));
    assert!(listed.contains(&("plugins/empty".into(), true, 0, 0o700)));

    // Unpacked as the other machine unpacks it.
    let unpacked = scratch.path().join("unpacked");
    fs::create_dir(&unpacked).unwrap();
    untar(&out, &unpacked);
    for f in &bundle.files {
        let there = unpacked.join(&f.path);
        let meta = fs::symlink_metadata(&there).unwrap();
        assert_eq!(meta.is_dir(), f.dir, "{}", f.path.display());
        assert_eq!(
            meta.permissions().mode() & 0o777,
            f.mode,
            "{}",
            f.path.display()
        );
        if !f.dir {
            assert_eq!(
                fs::read(&there).unwrap(),
                fs::read(b.join(&f.path)).unwrap()
            );
        }
    }
}

#[test]
fn tar_len_is_the_streams_length_for_every_shape() {
    let scratch = TempDir::new().unwrap();
    // An empty plugins/; no plugins/ at all; files of 0, 1, 511, 512 and 513
    // bytes each alone.
    let empty = scratch.path().join("empty-plugins");
    put(&empty.join("smithagentsd"), b"d", 0o755);
    fs::create_dir(empty.join("plugins")).unwrap();
    let none = scratch.path().join("no-plugins");
    put(&none.join("smithagentsd"), b"", 0o755);
    let mut folders = vec![empty, none];
    for size in [0usize, 1, 511, 512, 513] {
        let b = scratch.path().join(format!("one-{size}"));
        put(&b.join("smithagentsd"), &vec![7; size], 0o755);
        put(&b.join("plugins/f"), &vec![9; size], 0o644);
        folders.push(b);
    }
    for b in folders {
        let bundle = Bundle::read(&b).unwrap();
        let out = stream(&bundle);
        assert_eq!(out.len() as u64, tar_len(&bundle), "{}", b.display());
        assert_eq!(out.len() % 512, 0);
        let unpacked = b.with_extension("unpacked");
        fs::create_dir(&unpacked).unwrap();
        untar(&out, &unpacked);
        assert_eq!(
            fs::read(unpacked.join("smithagentsd")).unwrap(),
            fs::read(b.join("smithagentsd")).unwrap()
        );
    }
}

#[test]
fn a_file_that_changes_or_vanishes_after_the_read_stops_the_stream() {
    let scratch = TempDir::new().unwrap();
    let outside = scratch.path().join("outside");
    // The same names and sizes as the bundle's plugins/a/, other bytes: a
    // file opened through a link would pass the length check.
    put(&outside.join("lib.so"), b"OUTSIDE librar", 0o755);
    put(&outside.join("plugin.toml"), b"OUTSIDE!\n", 0o644);
    assert_eq!(fs::metadata(outside.join("lib.so")).unwrap().len(), 14);

    type Spoil = fn(&Path, &Path);
    let cases: [(&str, Spoil); 7] = [
        ("grown", |b, _| {
            let mut f = fs::OpenOptions::new()
                .append(true)
                .open(b.join("plugins/a/lib.so"))
                .unwrap();
            f.write_all(b" and more").unwrap();
        }),
        ("shrunk", |b, _| {
            fs::File::options()
                .write(true)
                .open(b.join("plugins/a/lib.so"))
                .unwrap()
                .set_len(3)
                .unwrap();
        }),
        ("gone", |b, _| {
            fs::remove_file(b.join("plugins/a/lib.so")).unwrap()
        }),
        ("now a link to a file outside", |b, outside| {
            fs::remove_file(b.join("plugins/a/lib.so")).unwrap();
            symlink(outside.join("lib.so"), b.join("plugins/a/lib.so")).unwrap();
        }),
        ("its folder now a link to a folder outside", |b, outside| {
            fs::remove_dir_all(b.join("plugins/a")).unwrap();
            symlink(outside, b.join("plugins/a")).unwrap();
        }),
        ("now a pipe", |b, _| {
            fs::remove_file(b.join("plugins/a/lib.so")).unwrap();
            let made = Command::new("mkfifo")
                .arg(b.join("plugins/a/lib.so"))
                .status()
                .unwrap();
            assert!(made.success());
        }),
        ("now a folder", |b, _| {
            fs::remove_file(b.join("plugins/a/lib.so")).unwrap();
            fs::create_dir(b.join("plugins/a/lib.so")).unwrap();
        }),
    ];
    for (i, (what, spoil)) in cases.into_iter().enumerate() {
        let b = scratch.path().join(format!("b{i}"));
        bundle_in(&b);
        let bundle = Bundle::read(&b).unwrap();
        spoil(&b, &outside);

        // On a thread, so that a stream stuck on a pipe fails the test.
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let r = write_tar(&bundle, &mut out);
            done.send((r, out, tar_len(&bundle))).unwrap();
        });
        let (r, out, len) = result
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| {
                panic!("{what}: the stream did not end");
            });
        let err = r.expect_err(what);
        let text = err.to_string();
        assert!(text.contains("plugins/a"), "{what}: {text}");
        assert!(
            !text.contains(&*scratch.path().to_string_lossy()),
            "{what}: {text}"
        );
        // Cut short, with no end blocks, and nothing from outside in it.
        assert!((out.len() as u64) < len, "{what}");
        assert!(!out.ends_with(&[0; 1024]), "{what}");
        assert!(!out.windows(7).any(|w| w == b"OUTSIDE"), "{what}");
        assert!(!out.windows(9).any(|w| w == b" and more"), "{what}");
    }
}

#[test]
fn a_bundle_made_by_hand_cannot_send_a_path_out_of_place() {
    let scratch = TempDir::new().unwrap();
    let b = scratch.path().join("b");
    bundle_in(&b);
    put(&scratch.path().join("secret"), b"outside", 0o644);
    let read = Bundle::read(&b).unwrap();
    for path in [
        "../secret",
        "/etc/hosts",
        "plugins/../../secret",
        "./smithagentsd",
        "",
    ] {
        let mut bundle = read.clone();
        bundle.files.push(entry(path, false, 7, 0o600));
        let mut out = Vec::new();
        assert!(write_tar(&bundle, &mut out).is_err(), "{path}");
        // Refused before a byte is written.
        assert!(out.is_empty(), "{path}");
    }
    // A file before its folder, or under a folder the bundle does not list.
    let mut bundle = read.clone();
    bundle.files.swap(1, 3);
    let mut out = Vec::new();
    assert!(write_tar(&bundle, &mut out).is_err());
    assert!(out.is_empty());
    // A mode with more than the owner's bits is sent with the owner's only.
    let mut bundle = read.clone();
    bundle.files[0].mode = 0o4777;
    let out = stream(&bundle);
    let mut archive = Archive::new(&out[..]);
    let first = archive.entries().unwrap().next().unwrap().unwrap();
    assert_eq!(first.header().mode().unwrap(), 0o700);
}

#[test]
fn sizes_read_in_whole_megabytes() {
    assert_eq!(megabytes(48_000_000), 48);
    assert_eq!(megabytes(31_499_999), 31);
    assert_eq!(megabytes(31_500_000), 32);
    assert_eq!(megabytes(1), 1);
    assert_eq!(megabytes(0), 1);
    assert_eq!(megabytes(u64::MAX), u64::MAX / 1_000_000 + 1);
}

/// Unpacks `stream` into `into` with the system's tar, as the other machine
/// does.
fn untar(stream: &[u8], into: &Path) {
    let mut tar = Command::new("/usr/bin/tar")
        .args(["-x", "-f", "-", "-C"])
        .arg(into)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    tar.stdin.take().unwrap().write_all(stream).unwrap();
    let out = tar.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "tar: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
