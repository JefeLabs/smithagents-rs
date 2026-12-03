//! `fake-ssh`: a stand-in for `ssh` in the tests, passed in by path where
//! the real program would be. The "remote machine" is a folder on this
//! computer. Nothing here opens a connection beyond 127.0.0.1, reads `~/.ssh`
//! or any SSH configuration, or runs `ssh`.
//!
//! `FAKE_SSH_DIR` names its control folder; without it the call exits 255
//! with `fake-ssh: FAKE_SSH_DIR is not set`. Each call writes its arguments,
//! each followed by a NUL, to `calls/<6-digit sequence>` (from `000001`) and
//! its pid to `pids/<the same sequence>`, reads its arguments (a call it
//! cannot read exits 255, see below), then does the first of these that
//! applies:
//!
//! - the file `fail` (a code on its first line, a line on its second): that
//!   line to stderr, exit with the code, nothing run;
//! - the file `hang`: write the pid to `hang.pid`, then sleep until killed;
//! - `-G`: print the file `G` (nothing when there is none);
//! - `-N -L <socket>:127.0.0.1:P`: listen on the Unix-domain socket (mode
//!   0600, as `StreamLocalBindMask=0177` makes it) and copy each connection
//!   to 127.0.0.1:P until killed; like ssh, it leaves the socket behind. The
//!   socket must be an absolute path in a folder of this user's that no one
//!   else may enter, inside the system's temporary folder or `/tmp`, without
//!   `\`, `%` or `$`. Any other `-L` is refused (the TCP form too: no caller
//!   makes it), and a socket path that is taken prints OpenSSH's two lines,
//!   `unix_listener: cannot bind to path <socket>: Address already in use`
//!   and `Could not request local forwarding.`; all exit 255;
//! - otherwise the command, the words after the destination joined with
//!   spaces as `ssh` joins them, each word of it (between two spaces) that
//!   is `'/opt/homebrew/bin'` or `'/usr/local/bin'` replaced by the fake
//!   machine's folder of that name, `'<FAKE_SSH_DIR>/fixed-0'` or
//!   `'…/fixed-1'` ([`FIXED_DIRS`]: the two folders the daemon's finder
//!   searches, which the tools' check is given as its arguments, so no
//!   test searches this computer's own), runs as `/bin/sh -c <command>`
//!   in the folder
//!   the file `home` names, with the environment cleared, then `HOME` (that
//!   folder), `SHELL` (the file `shell`, default `/bin/sh`), `PATH` (the
//!   file `path`, default `/usr/bin:/bin`) and `LC_ALL=C`: nothing of this
//!   machine's environment reaches it. Stdin, stdout and stderr pass through (a copy's
//!   stream reaches the command as it was written), and the call's exit
//!   code is the command's. `fail` exits before it reads its standard input
//!   and `hang` never reads it, so a writer meets a broken pipe, or stalls
//!   once the pipe is full.
//!
//! The options it reads are `-T`, `-N`, `-G`, `-o <value>`, `-p <port>`,
//! `-L <spec>` and `--`; the word after `--` is the destination. It is
//! strict, so a test of any later task fails when the runner's argument list
//! loses or gains something:
//!
//! - every call has `--` before the destination;
//! - every call but `-G` has `-o BatchMode=yes`;
//! - an `-o` is one of [`KNOWN_OPTIONS`], exactly;
//! - a forward has each of [`FORWARD_ONLY`], and no other call has one;
//! - a forward has both of [`OWN_CONNECTION`]; a command has both (a
//!   connection of its own) or neither, never one alone; `-G` has neither;
//! - a command has each of [`COMMAND_ONLY`], and no other call has one;
//! - a command may have [`COMMAND_MAY`] (the copy's), and no other call has it;
//! - any other option is refused.
//!
//! A hanging call and a forward also end by themselves once the process that
//! started them is gone, so a test that dies leaves neither behind.

use std::convert::Infallible;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Duration;

/// What a call asks for, once its options are read.
#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// `-G`: the configuration, from the file `G`.
    Config,
    /// `-N -L`: a port-forward from the socket `socket` to
    /// 127.0.0.1:`remote`.
    Forward { socket: PathBuf, remote: u16 },
    /// A command to run on the fake remote.
    Run(String),
}

#[derive(Debug, PartialEq, Eq)]
struct Call {
    destination: String,
    ask: Ask,
}

fn main() -> ExitCode {
    match fake_ssh() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("fake-ssh: {message}");
            ExitCode::from(255)
        }
    }
}

fn fake_ssh() -> Result<ExitCode, String> {
    let dir = std::env::var_os("FAKE_SSH_DIR").ok_or("FAKE_SSH_DIR is not set")?;
    let dir = Path::new(&dir);
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    record(dir, &args).map_err(|e| format!("cannot record the call in {}: {e}", dir.display()))?;
    let args = args
        .into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|arg| format!("an argument that is not UTF-8: {arg:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Before `fail` and `hang`: a call that lost an option fails as such.
    let call = read_call(&args)?;
    if let Some((code, line)) = read_fail(dir)? {
        eprintln!("{line}");
        return Ok(ExitCode::from(code));
    }
    if dir.join("hang").exists() {
        match hang(dir)? {}
    }
    match call.ask {
        Ask::Config => {
            match fs::read(dir.join("G")) {
                Ok(text) => io::stdout()
                    .write_all(&text)
                    .map_err(|e| format!("cannot print G: {e}"))?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("cannot read G: {e}")),
            }
            Ok(ExitCode::SUCCESS)
        }
        Ask::Forward { socket, remote } => forward(dir, &socket, remote),
        Ask::Run(command) => run(dir, &command),
    }
}

/// The `-o` options a call may have, each exactly as the runner passes it.
const KNOWN_OPTIONS: [&str; 10] = [
    "BatchMode=yes",
    "ConnectTimeout=10",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "ExitOnForwardFailure=yes",
    "StreamLocalBindMask=0177",
    "ControlMaster=no",
    "ControlPath=none",
    "ClearAllForwardings=yes",
    "Compression=yes",
];

/// Of [`KNOWN_OPTIONS`], those a command may have and no other call has: the
/// copy compresses the stream it sends.
const COMMAND_MAY: [&str; 1] = ["Compression=yes"];

/// Of [`KNOWN_OPTIONS`], those a command must have and no other call has:
/// a command sets up none of the owner's forwardings, and a forward must
/// not clear its own `-L`.
const COMMAND_ONLY: [&str; 1] = ["ClearAllForwardings=yes"];

/// Of [`KNOWN_OPTIONS`], those a forward must have and no other call has.
const FORWARD_ONLY: [&str; 2] = ["ExitOnForwardFailure=yes", "StreamLocalBindMask=0177"];

/// Of [`KNOWN_OPTIONS`], a connection of its own, never the owner's shared
/// one: a forward must have both; a command has both (the check of a
/// connection of its own, as the forward signs in) or neither (it keeps the
/// owner's multiplexing), never one alone; `-G` makes no connection and has
/// neither.
const OWN_CONNECTION: [&str; 2] = ["ControlMaster=no", "ControlPath=none"];

/// Reads a call's options, as `ssh` would for the ones it knows, and checks
/// them as the module's documentation says.
fn read_call(args: &[String]) -> Result<Call, String> {
    let (mut config, mut no_command, mut forward) = (false, false, None);
    let mut options = Vec::new();
    let mut words = args.iter().map(String::as_str);
    let destination = loop {
        let Some(word) = words.next() else {
            return Err("no -- and destination".into());
        };
        match word {
            "-T" => {}
            "-N" => no_command = true,
            "-G" => config = true,
            "-o" => {
                let option = value(&mut words, "-o")?;
                if !KNOWN_OPTIONS.contains(&option) {
                    return Err(format!(
                        "-o {option} is not one of {}",
                        KNOWN_OPTIONS.join(", ")
                    ));
                }
                options.push(option);
            }
            "-p" => {
                let port = value(&mut words, "-p")?;
                read_port(port).ok_or_else(|| format!("-p {port} is not a port"))?;
            }
            "-L" => forward = Some(value(&mut words, "-L")?),
            "--" => break words.next().ok_or("no destination after --")?,
            option if option.starts_with('-') => return Err(format!("unknown option {option}")),
            word => return Err(format!("{word} comes before --: a destination follows --")),
        }
    };
    let command = words.collect::<Vec<_>>().join(" ");
    let ask = if config {
        Ask::Config
    } else if let Some(spec) = forward {
        if !no_command || !command.is_empty() {
            return Err("a forward is served only with -N and no command".into());
        }
        let (socket, remote) = read_forward(spec)?;
        Ask::Forward { socket, remote }
    } else if no_command {
        return Err("-N without -L".into());
    } else if command.is_empty() {
        return Err("no command".into());
    } else {
        Ask::Run(command)
    };
    if ask != Ask::Config && !options.contains(&"BatchMode=yes") {
        return Err("a call without -o BatchMode=yes".into());
    }
    if matches!(ask, Ask::Forward { .. }) {
        let required = FORWARD_ONLY.iter().chain(&OWN_CONNECTION);
        if let Some(missing) = required.into_iter().find(|o| !options.contains(o)) {
            return Err(format!("a forward without -o {missing}"));
        }
    } else if let Some(extra) = options.iter().find(|o| FORWARD_ONLY.contains(o)) {
        return Err(format!("-o {extra} on a call that is not a forward"));
    }
    let own: Vec<&str> = OWN_CONNECTION
        .into_iter()
        .filter(|o| options.contains(o))
        .collect();
    match (&ask, own.as_slice()) {
        // (Two at most: each of OWN_CONNECTION is there or not.)
        (Ask::Forward { .. }, _) | (Ask::Run(_), [] | [_, _, ..]) | (Ask::Config, []) => {}
        (Ask::Run(_), [alone]) => {
            let other = OWN_CONNECTION.into_iter().find(|o| o != alone).unwrap();
            return Err(format!(
                "-o {alone} without -o {other}: a connection of its own needs both"
            ));
        }
        (Ask::Config, [first, ..]) => {
            return Err(format!("-o {first} on ssh -G, which makes no connection"));
        }
    }
    if matches!(ask, Ask::Run(_)) {
        if let Some(missing) = COMMAND_ONLY.iter().find(|o| !options.contains(o)) {
            return Err(format!("a command without -o {missing}"));
        }
    } else if let Some(extra) = options
        .iter()
        .find(|o| COMMAND_ONLY.contains(o) || COMMAND_MAY.contains(o))
    {
        return Err(format!("-o {extra} on a call that is not a command"));
    }
    Ok(Call {
        destination: destination.to_owned(),
        ask,
    })
}

/// The word after `option`.
fn value<'a>(words: &mut impl Iterator<Item = &'a str>, option: &str) -> Result<&'a str, String> {
    words
        .next()
        .ok_or_else(|| format!("{option} needs a value"))
}

fn read_port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|&port| port != 0)
}

/// `<absolute socket path>:127.0.0.1:<remote>`, and nothing else; the path
/// has none of what OpenSSH reads in its own way there (a `:` splits it,
/// `\` is an escape, `%` and `$` are expanded).
fn read_forward(spec: &str) -> Result<(PathBuf, u16), String> {
    let refused = || format!("a forward goes from a socket path to 127.0.0.1 only, not {spec}");
    let parts: Vec<&str> = spec.split(':').collect();
    let [socket, host, remote] = parts[..] else {
        return Err(refused());
    };
    if !socket.starts_with('/') || socket.contains(['\\', '%', '$']) || host != "127.0.0.1" {
        return Err(refused());
    }
    Ok((
        PathBuf::from(socket),
        read_port(remote).ok_or_else(refused)?,
    ))
}

/// Writes the call's arguments to the next free `calls/<sequence>`, then its
/// pid to `pids/<sequence>`. The arguments go to a file of this process's
/// own first, which is then linked under the first free number, so two
/// calls at once never share one; the pid file is written whole, through a
/// rename.
fn record(dir: &Path, args: &[OsString]) -> io::Result<()> {
    let calls = dir.join("calls");
    fs::create_dir_all(&calls)?;
    let mut bytes = Vec::new();
    for arg in args {
        bytes.extend_from_slice(arg.as_encoded_bytes());
        bytes.push(0);
    }
    let own = calls.join(format!(".call-{}", std::process::id()));
    fs::write(&own, &bytes)?;
    let mut next = fs::read_dir(&calls)?
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().as_encoded_bytes().starts_with(b"."))
        .count();
    let linked = loop {
        next += 1;
        match fs::hard_link(&own, calls.join(format!("{next:06}"))) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            done => break done,
        }
    };
    fs::remove_file(&own)?;
    linked?;
    let pids = dir.join("pids");
    fs::create_dir_all(&pids)?;
    let own = pids.join(format!(".pid-{}", std::process::id()));
    fs::write(&own, std::process::id().to_string())?;
    fs::rename(&own, pids.join(format!("{next:06}")))
}

/// The file `fail`: a code from 0 to 255, and the line to print.
fn read_fail(dir: &Path) -> Result<Option<(u8, String)>, String> {
    let text = match fs::read_to_string(dir.join("fail")) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read fail: {e}")),
    };
    let (code, line) = text.split_once('\n').unwrap_or((&text, ""));
    let code = code
        .trim()
        .parse()
        .map_err(|_| format!("the code in fail is not 0 to 255: {code:?}"))?;
    Ok(Some((code, line.trim_end_matches('\n').to_owned())))
}

/// Writes this pid to `hang.pid` (whole, through a rename), then sleeps
/// until killed.
fn hang(dir: &Path) -> Result<Infallible, String> {
    let own = dir.join(format!(".hang.pid-{}", std::process::id()));
    fs::write(&own, std::process::id().to_string())
        .and_then(|()| fs::rename(&own, dir.join("hang.pid")))
        .map_err(|e| format!("cannot write hang.pid: {e}"))?;
    end_with_parent();
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

/// Listens on the socket `socket` and carries each connection to
/// 127.0.0.1:`remote`, until killed. The socket is left behind, as ssh
/// leaves its own.
#[cfg(unix)]
fn forward(control: &Path, socket: &Path, remote: u16) -> Result<ExitCode, String> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    check_socket_place(control, socket)?;
    let listener = match UnixListener::bind(socket) {
        Ok(listener) => listener,
        Err(e) => {
            // As OpenSSH says it: unix_listener's line, then
            // ssh_init_forwarding's.
            let path = socket.display();
            match e.kind() {
                io::ErrorKind::AddrInUse => {
                    eprintln!("unix_listener: cannot bind to path {path}: Address already in use");
                }
                io::ErrorKind::InvalidInput => {
                    eprintln!("unix_listener: path \"{path}\" too long for Unix domain socket");
                }
                _ => eprintln!("unix_listener: cannot bind to path {path}: {e}"),
            }
            eprintln!("Could not request local forwarding.");
            return Ok(ExitCode::from(255));
        }
    };
    // As StreamLocalBindMask=0177 makes it.
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("cannot set the socket's mode: {e}"))?;
    end_with_parent();
    for (channel, client) in listener.incoming().enumerate() {
        if let Ok(client) = client {
            thread::spawn(move || carry(channel, client, remote));
        }
    }
    Err("the forward's listener failed".into())
}

/// A forward needs a Unix-domain socket.
#[cfg(not(unix))]
fn forward(_control: &Path, _socket: &Path, _remote: u16) -> Result<ExitCode, String> {
    Err("a forward needs a Unix system".into())
}

/// A socket goes only in a folder of this user's (the control folder's
/// owner) that no one else may enter, inside the system's temporary folder
/// or `/tmp`.
#[cfg(unix)]
fn check_socket_place(control: &Path, socket: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let folder = socket.parent().ok_or("a socket path without a folder")?;
    let real = fs::canonicalize(folder)
        .map_err(|e| format!("{} cannot be used: {e}", folder.display()))?;
    let temporary = [std::env::temp_dir(), PathBuf::from("/tmp")]
        .iter()
        .filter_map(|place| fs::canonicalize(place).ok())
        .any(|place| real.starts_with(place));
    if !temporary {
        return Err(format!(
            "{} is outside the temporary folders",
            folder.display()
        ));
    }
    let owner = fs::metadata(control)
        .map_err(|e| format!("cannot read the control folder: {e}"))?
        .uid();
    let found = fs::symlink_metadata(folder)
        .map_err(|e| format!("{} cannot be used: {e}", folder.display()))?;
    if !found.file_type().is_dir()
        || found.uid() != owner
        || found.permissions().mode() & 0o077 != 0
    {
        return Err(format!(
            "{} is not a folder private to this user",
            folder.display()
        ));
    }
    Ok(())
}

/// A connection fake-ssh copies: a TCP one or a Unix-domain one.
trait Stream: io::Read + io::Write + Send + Sized + 'static {
    fn twin(&self) -> io::Result<Self>;
    fn end(&self, how: Shutdown);
}

impl Stream for TcpStream {
    fn twin(&self) -> io::Result<Self> {
        self.try_clone()
    }

    fn end(&self, how: Shutdown) {
        let _ = self.shutdown(how);
    }
}

#[cfg(unix)]
impl Stream for std::os::unix::net::UnixStream {
    fn twin(&self) -> io::Result<Self> {
        self.try_clone()
    }

    fn end(&self, how: Shutdown) {
        let _ = self.shutdown(how);
    }
}

/// Copies one connection both ways, each until its side ends.
fn carry(channel: usize, client: impl Stream, remote: u16) {
    let upstream = match TcpStream::connect((Ipv4Addr::LOCALHOST, remote)) {
        Ok(upstream) => upstream,
        Err(e) => {
            eprintln!("channel {channel}: open failed: connect failed: {e}");
            return;
        }
    };
    let (Ok(from_client), Ok(from_upstream)) = (client.twin(), upstream.twin()) else {
        return;
    };
    let up = thread::spawn(move || copy_then_end(from_client, upstream));
    copy_then_end(from_upstream, client);
    let _ = up.join();
}

/// Copies `from` to `to` until `from` ends, then ends `to`'s writing; a
/// failed copy ends both connections.
fn copy_then_end(mut from: impl Stream, mut to: impl Stream) {
    match io::copy(&mut from, &mut to) {
        Ok(_) => to.end(Shutdown::Write),
        Err(_) => {
            to.end(Shutdown::Both);
            from.end(Shutdown::Both);
        }
    }
}

/// The two folders the daemon's finder searches after the login `PATH` and
/// mise's shims (the client's `FINDER_FIXED_DIRS`), each as the client's
/// `quote` writes it as an argument word of the tools' check.
const FIXED_DIRS: [&str; 2] = ["'/opt/homebrew/bin'", "'/usr/local/bin'"];

/// `command` with each word of it (the text between two spaces) that is
/// one of [`FIXED_DIRS`] replaced by the fake machine's folder in its place,
/// `<dir>/fixed-<i>` in single quotes; anything else, those folders'
/// names included where they are not such a word, is left as it is.
fn on_the_fake_machine(dir: &Path, command: &str) -> Result<String, String> {
    let dir = dir
        .to_str()
        .filter(|dir| !dir.contains('\''))
        .ok_or_else(|| format!("FAKE_SSH_DIR cannot be quoted: {}", dir.display()))?;
    let fake = |word: &str| match FIXED_DIRS.iter().position(|fixed| *fixed == word) {
        Some(i) => format!("'{dir}/fixed-{i}'"),
        None => word.to_owned(),
    };
    Ok(command.split(' ').map(fake).collect::<Vec<_>>().join(" "))
}

/// Runs `command` on the fake remote, as its exit code says.
fn run(dir: &Path, command: &str) -> Result<ExitCode, String> {
    let command = on_the_fake_machine(dir, command)?;
    let command = command.as_str();
    let read = |name: &str| match fs::read_to_string(dir.join(name)) {
        Ok(text) => Ok(Some(text.trim_end_matches('\n').to_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {name}: {e}")),
    };
    let home = read("home")?.ok_or("there is no file home in FAKE_SSH_DIR")?;
    let shell = read("shell")?.unwrap_or_else(|| "/bin/sh".to_owned());
    let path = read("path")?.unwrap_or_else(|| "/usr/bin:/bin".to_owned());
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .current_dir(&home)
        .env_clear()
        .env("HOME", &home)
        .env("SHELL", &shell)
        .env("PATH", &path)
        .env("LC_ALL", "C")
        .status()
        .map_err(|e| format!("cannot run /bin/sh in {home}: {e}"))?;
    // A command ended by a signal: ssh then exits 255.
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(ExitCode::from(code.unwrap_or(255)))
}

/// Ends this process once the one that started it is gone (this one is then
/// adopted by another), checking five times a second.
#[cfg(unix)]
fn end_with_parent() {
    let parent = std::os::unix::process::parent_id();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(200));
        if std::os::unix::process::parent_id() != parent {
            std::process::exit(255);
        }
    });
}

#[cfg(not(unix))]
fn end_with_parent() {}

#[cfg(test)]
mod tests {
    use super::*;

    /// The options of every call but `-G`, as the runner passes them.
    const CALL: [&str; 9] = [
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
    ];

    /// [`CALL`], then `rest`.
    fn call(rest: &[&'static str]) -> Vec<&'static str> {
        let mut words = CALL.to_vec();
        words.extend(rest);
        words
    }

    /// [`CALL`] with a command's own option, then `rest`.
    fn command_call(rest: &[&'static str]) -> Vec<&'static str> {
        let mut words = call(&["-o", "ClearAllForwardings=yes"]);
        words.extend(rest);
        words
    }

    /// What a forward adds to [`CALL`] before its `-L`.
    const FORWARD: [&str; 9] = [
        "-N",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "StreamLocalBindMask=0177",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
    ];

    /// [`CALL`] with a forward's options, `-L spec`, `--` and a destination.
    fn forward_call(spec: &'static str) -> Vec<&'static str> {
        let mut words = call(&FORWARD);
        words.extend(["-L", spec, "--", "dev@build.example"]);
        words
    }

    fn read(words: &[&str]) -> Result<Call, String> {
        let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        read_call(&words)
    }

    fn run_on(destination: &str, command: &str) -> Call {
        Call {
            destination: destination.into(),
            ask: Ask::Run(command.into()),
        }
    }

    #[test]
    fn the_destination_comes_after_the_options() {
        let words = command_call(&[
            "--",
            "dev@build.example",
            "sh",
            "-c",
            "'true'",
            "smithagents",
        ]);
        assert_eq!(
            read(&words).unwrap(),
            run_on("dev@build.example", "sh -c 'true' smithagents")
        );
        // A destination after "--" that looks like an option is still the
        // destination.
        assert_eq!(
            read(&command_call(&["--", "-p", "true"])).unwrap(),
            run_on("-p", "true")
        );
    }

    #[test]
    fn a_port_is_skipped_with_its_value() {
        assert_eq!(
            read(&command_call(&[
                "-p",
                "22",
                "--",
                "dev@build.example",
                "true"
            ]))
            .unwrap(),
            run_on("dev@build.example", "true")
        );
        assert_eq!(
            read(&["-G", "-p", "2222", "--", "dev@build.example"]).unwrap(),
            Call {
                destination: "dev@build.example".into(),
                ask: Ask::Config
            }
        );
    }

    #[test]
    fn a_forward_reads_its_socket_and_its_loopback_end() {
        assert_eq!(
            read(&forward_call(
                "/tmp/smithagents-0a1b/forward:127.0.0.1:7443"
            ))
            .unwrap(),
            Call {
                destination: "dev@build.example".into(),
                ask: Ask::Forward {
                    socket: PathBuf::from("/tmp/smithagents-0a1b/forward"),
                    remote: 7443
                }
            }
        );
    }

    #[test]
    fn a_forward_but_from_a_socket_to_loopback_is_refused() {
        for spec in [
            // The TCP form: no caller makes it.
            "127.0.0.1:5000:127.0.0.1:80",
            "5000:127.0.0.1:80",
            "/tmp/s/forward:10.0.0.1:80",
            "/tmp/s/forward:localhost:80",
            "/tmp/s/forward:127.0.0.1",
            "/tmp/s/forward:127.0.0.1:0",
            "/tmp/s/forward:127.0.0.1:x",
            "relative/forward:127.0.0.1:80",
            // What OpenSSH reads in its own way in a socket path.
            "/tmp/s\\x/forward:127.0.0.1:80",
            "/tmp/s%h/forward:127.0.0.1:80",
            "/tmp/s${HOME}/forward:127.0.0.1:80",
        ] {
            assert!(read(&forward_call(spec)).is_err(), "{spec}");
        }
    }

    #[test]
    fn a_forward_never_rides_a_shared_connection() {
        // Each option of a forward's own is required.
        for left_out in [2, 4, 6, 8] {
            let mut words = CALL.to_vec();
            for (at, word) in FORWARD.iter().enumerate() {
                if at != left_out && at != left_out - 1 {
                    words.push(word);
                }
            }
            words.extend([
                "-L",
                "/tmp/s/forward:127.0.0.1:80",
                "--",
                "dev@build.example",
            ]);
            let err = read(&words).unwrap_err();
            assert!(err.contains(FORWARD[left_out]), "{err}");
        }
        // A command has neither of a connection of its own's alone (see
        // a_command_rides_its_own_connection_whole_or_not_at_all), nor a
        // forward's own.
        for option in [
            "ControlMaster=no",
            "ControlPath=none",
            "StreamLocalBindMask=0177",
        ] {
            let mut words = call(&["-o", option]);
            words.extend(["--", "dev@build.example", "true"]);
            let err = read(&words).unwrap_err();
            assert!(err.contains(option), "{err}");
        }
    }

    #[test]
    fn a_call_without_two_dashes_or_batch_mode_is_refused() {
        let err = read(&call(&["dev@build.example", "true"])).unwrap_err();
        assert!(err.contains("--"), "{err}");
        for words in [vec!["-T", "--", "dev@build.example", "true"], {
            let mut words = vec!["-T"];
            words.extend(FORWARD);
            words.extend([
                "-L",
                "/tmp/s/forward:127.0.0.1:7443",
                "--",
                "dev@build.example",
            ]);
            words
        }] {
            let err = read(&words).unwrap_err();
            assert!(err.contains("BatchMode=yes"), "{words:?}: {err}");
        }
        // ssh -G connects to nothing: it needs no BatchMode.
        assert!(read(&["-G", "--", "dev@build.example"]).is_ok());
        let err = read(&["-G", "dev@build.example"]).unwrap_err();
        assert!(err.contains("--"), "{err}");
    }

    #[test]
    fn an_option_it_does_not_know_is_refused() {
        for option in [
            "ProxyCommand=x",
            "BatchMode=no",
            "StrictHostKeyChecking=no",
            "ConnectTimeout=1",
            "batchmode=yes",
        ] {
            let mut words = call(&["-o", option]);
            words.extend(["--", "dev@build.example", "true"]);
            let err = read(&words).unwrap_err();
            assert!(
                err.contains(option) && err.contains("BatchMode=yes, ConnectTimeout=10"),
                "{option}: {err}"
            );
        }
    }

    #[test]
    fn a_forward_needs_its_own_options_and_a_command_has_none() {
        let without = call(&[
            "-N",
            "-L",
            "/tmp/s/forward:127.0.0.1:7443",
            "--",
            "dev@build.example",
        ]);
        let err = read(&without).unwrap_err();
        assert!(err.contains("ExitOnForwardFailure=yes"), "{err}");
        let command = call(&[
            "-o",
            "ExitOnForwardFailure=yes",
            "--",
            "dev@build.example",
            "true",
        ]);
        let err = read(&command).unwrap_err();
        assert!(err.contains("ExitOnForwardFailure=yes"), "{err}");
    }

    /// A command sets up none of the owner's forwardings; a forward keeps
    /// its own `-L`, which the option would clear.
    #[test]
    fn a_command_clears_the_owner_s_forwardings_and_a_forward_does_not() {
        let err = read(&call(&["--", "dev@build.example", "true"])).unwrap_err();
        assert!(err.contains("ClearAllForwardings=yes"), "{err}");
        let mut forward = call(&["-o", "ClearAllForwardings=yes"]);
        forward.extend(FORWARD);
        forward.extend([
            "-L",
            "/tmp/s/forward:127.0.0.1:80",
            "--",
            "dev@build.example",
        ]);
        let err = read(&forward).unwrap_err();
        assert!(err.contains("ClearAllForwardings=yes"), "{err}");
        let err = read(&[
            "-G",
            "-o",
            "ClearAllForwardings=yes",
            "--",
            "dev@build.example",
        ])
        .unwrap_err();
        assert!(err.contains("ClearAllForwardings=yes"), "{err}");
    }

    /// The copy compresses its stream; nothing else asks for it, and a
    /// forward or `-G` that did would have lost its own options.
    #[test]
    fn compression_is_a_commands_only() {
        assert_eq!(
            read(&command_call(&[
                "-o",
                "Compression=yes",
                "--",
                "dev@build.example",
                "true"
            ]))
            .unwrap(),
            run_on("dev@build.example", "true")
        );
        // A command need not have it.
        assert!(read(&command_call(&["--", "dev@build.example", "true"])).is_ok());
        let mut forward = call(&["-o", "Compression=yes"]);
        forward.extend(FORWARD);
        forward.extend([
            "-L",
            "/tmp/s/forward:127.0.0.1:80",
            "--",
            "dev@build.example",
        ]);
        let err = read(&forward).unwrap_err();
        assert!(err.contains("Compression=yes"), "{err}");
        let err = read(&["-G", "-o", "Compression=yes", "--", "dev@build.example"]).unwrap_err();
        assert!(err.contains("Compression=yes"), "{err}");
    }

    /// The check of a connection of its own runs a command as the forward
    /// signs in: with both of a connection of its own's options, never one
    /// alone; `-G` makes no connection and has neither.
    #[test]
    fn a_command_rides_its_own_connection_whole_or_not_at_all() {
        let own = |options: &[&'static str]| {
            let mut words = command_call(options);
            words.extend(["--", "dev@build.example", "true"]);
            read(&words)
        };
        let both = ["-o", "ControlMaster=no", "-o", "ControlPath=none"];
        assert_eq!(own(&both).unwrap(), run_on("dev@build.example", "true"));
        assert_eq!(own(&[]).unwrap(), run_on("dev@build.example", "true"));
        for (alone, missing) in [
            ("ControlMaster=no", "ControlPath=none"),
            ("ControlPath=none", "ControlMaster=no"),
        ] {
            let err = own(&["-o", alone]).unwrap_err();
            assert!(err.contains(alone) && err.contains(missing), "{err}");
        }
        let mut config = vec!["-G"];
        config.extend(both);
        config.extend(["--", "dev@build.example"]);
        let err = read(&config).unwrap_err();
        assert!(err.contains("ControlMaster=no"), "{err}");
    }

    #[test]
    fn what_it_cannot_read_is_refused() {
        let spec = "/tmp/s/forward:127.0.0.1:80";
        for words in [
            vec![],
            call(&[]),
            call(&["--"]),
            call(&["-x", "--", "dev@build.example", "true"]),
            call(&["-o"]),
            call(&["-p", "x", "--", "dev@build.example", "true"]),
            call(&["-p", "0", "--", "dev@build.example", "true"]),
            call(&["--", "dev@build.example"]),
            call(&["-N", "--", "dev@build.example"]),
            call(&[
                "-o",
                "ExitOnForwardFailure=yes",
                "-L",
                spec,
                "--",
                "dev@build.example",
            ]),
            call(&[
                "-N",
                "-o",
                "ExitOnForwardFailure=yes",
                "-L",
                spec,
                "--",
                "dev@build.example",
                "true",
            ]),
        ] {
            assert!(read(&words).is_err(), "{words:?}");
        }
    }

    /// The two folders the daemon's finder searches reach a command as the
    /// fake machine's, when they are argument words as the client quotes
    /// them; anywhere else, the command runs as it is.
    #[test]
    fn the_fixed_folders_are_the_fake_machines() {
        let dir = Path::new("/path/to/fake-ssh");
        let command = "sh -c 'printf %s \"$1\" \"$2\"' sh '/opt/homebrew/bin' '/usr/local/bin'";
        let fake = on_the_fake_machine(dir, command).unwrap();
        assert_eq!(
            fake,
            "sh -c 'printf %s \"$1\" \"$2\"' sh '/path/to/fake-ssh/fixed-0' \
             '/path/to/fake-ssh/fixed-1'"
        );
        let printed = Command::new("/bin/sh")
            .arg("-c")
            .arg(&fake)
            .output()
            .unwrap();
        assert!(printed.status.success(), "{printed:?}");
        assert_eq!(
            String::from_utf8(printed.stdout).unwrap(),
            "/path/to/fake-ssh/fixed-0/path/to/fake-ssh/fixed-1"
        );
        for command in [
            "printf %s /usr/local/bin",
            "printf %s \"/usr/local/bin\"",
            "printf %s '/usr/local/bin/codex'",
            "sh -c 'printf %s /opt/homebrew/bin' sh",
            "sh -c 'printf %s \"$1\"' sh '/usr/local/bin'x",
        ] {
            assert_eq!(
                on_the_fake_machine(dir, command).unwrap(),
                command,
                "{command}"
            );
        }
        // A control folder a quote would end is refused, never quoted wrong.
        assert!(on_the_fake_machine(Path::new("/path/to/it's"), command).is_err());
    }
}
