//! What the real git does with the daemon's credential helper: it asks no helper of the
//! owner's, answers no other host, gives nothing to a host a redirect names, and follows no
//! redirect to plain http.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use smithagents_server::git::{
    clone_into, helper_config, programs_to_test, verify_host, with_git_program, CloneError,
    CloneFolder, CREDENTIAL_HELPER, NO_PLAIN_HTTP,
};
use smithagents_server::secrets::GitCredential;
use tempfile::TempDir;

const HOST: &str = "git.example.com";
const TOKEN: &str = "made-up-clone-token-0123";
const USER: &str = "x-access-token";

/// The value of this process's `PATH`: what `env -i` gives git to find its own helpers with.
fn path_variable() -> String {
    std::env::var("PATH").unwrap_or_default()
}

/// A scratch `HOME` whose `.gitconfig` names two recording helpers, one for every host and one
/// for `git.example.com` alone.
struct Home {
    tmp: TempDir,
}

impl Home {
    fn new() -> Home {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let asked = tmp.path().join("asked");
        let recording = |name: &str| {
            let body = format!(
                "echo \"{name} $1\" >> '{}'\necho username=owner\necho password=owner-secret",
                asked.display()
            );
            smithagents_test_support::shell_script(&tmp.path().join(name), &body)
        };
        let unscoped = recording("unscoped");
        let scoped = recording("scoped");
        let config = format!(
            "[credential]\n\thelper = {}\n[credential \"https://{HOST}\"]\n\thelper = {}\n",
            unscoped.display(),
            scoped.display()
        );
        std::fs::write(tmp.path().join(".gitconfig"), config)
            .unwrap_or_else(|e| panic!("could not write the configuration: {e}"));
        Home { tmp }
    }

    /// What the owner's helpers were asked, one line each; empty when none was.
    fn asked(&self) -> String {
        std::fs::read_to_string(self.tmp.path().join("asked")).unwrap_or_default()
    }

    /// `git <pair> credential <action>` with `input` on its standard input, in this home and
    /// with the made-up credential in the environment.
    fn credential(&self, git: &Path, pair: &[String], action: &str, input: &str) -> Output {
        let home = self.tmp.path();
        let mut child = Command::new("env")
            .args(["-i", &format!("PATH={}", path_variable())])
            .arg(format!("HOME={}", home.display()))
            .arg(format!(
                "XDG_CONFIG_HOME={}",
                home.join(".config").display()
            ))
            .args(["GIT_CONFIG_NOSYSTEM=1", "GIT_TERMINAL_PROMPT=0", "LC_ALL=C"])
            .arg(format!("SMITHAGENTS_GIT_USER={USER}"))
            .arg(format!("SMITHAGENTS_GIT_TOKEN={TOKEN}"))
            .arg(git)
            .args(pair)
            .args(["credential", action])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("could not run git: {e}"));
        let mut stdin = child
            .stdin
            .take()
            .unwrap_or_else(|| panic!("git has no standard input"));
        stdin
            .write_all(input.as_bytes())
            .unwrap_or_else(|e| panic!("could not ask git: {e}"));
        drop(stdin);
        child
            .wait_with_output()
            .unwrap_or_else(|e| panic!("git did not finish: {e}"))
    }
}

#[test]
fn the_emptied_list_asks_only_the_scoped_helper_and_nothing_for_another_host() {
    for (git, version) in programs_to_test() {
        println!("ran on: {version}");
        let home = Home::new();
        let pair = helper_config(HOST);
        let out = home.credential(
            &git,
            &pair,
            "fill",
            "protocol=https\nhost=git.example.com\npath=octo/alpha.git\n\n",
        );
        assert!(
            out.status.success(),
            "{version}: git credential fill failed"
        );
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            said.contains(&format!("username={USER}\n")),
            "{version}: the answer holds no username line"
        );
        assert!(
            said.contains(&format!("password={TOKEN}\n")),
            "{version}: the answer holds no password line"
        );
        assert_eq!(
            home.asked(),
            "",
            "{version}: a helper of the owner's was asked"
        );
        // git tells every helper it lists to store a credential that worked: none of the
        // owner's is told.
        let worked =
            format!("protocol=https\nhost=git.example.com\nusername={USER}\npassword={TOKEN}\n\n");
        let out = home.credential(&git, &pair, "approve", &worked);
        assert!(out.status.success(), "{version}");
        assert_eq!(
            home.asked(),
            "",
            "{version}: a helper of the owner's was told to store"
        );
        // Another host, and the same host over http: nothing answers, and no helper is asked.
        for input in [
            "protocol=https\nhost=git.example.org\n\n",
            "protocol=http\nhost=git.example.com\n\n",
        ] {
            let out = home.credential(&git, &pair, "fill", input);
            assert!(!out.status.success(), "{version}: {input:?} was answered");
            assert!(
                !String::from_utf8_lossy(&out.stdout).contains(TOKEN),
                "{version}"
            );
            assert_eq!(home.asked(), "", "{version}");
        }
        // Without the pair the owner's helpers are asked: the recording works.
        let out = home.credential(
            &git,
            &[],
            "fill",
            "protocol=https\nhost=git.example.com\n\n",
        );
        assert!(out.status.success(), "{version}");
        assert!(
            home.asked().contains("unscoped get"),
            "{version}: {}",
            home.asked()
        );
    }
}

/// What a loopback server answers every request with.
#[derive(Clone, Copy, Debug)]
enum Answer {
    /// `401` asking for a Basic sign-in.
    SignIn,
    /// `302` to the other server, signed in or not.
    Redirects(u16),
    /// `401` to a request with no `Authorization` line, `302` to the other server to one with.
    RedirectsOnceSignedIn(u16),
}

/// What the first server of a redirect test does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    Redirects,
    RedirectsOnceSignedIn,
}

impl Answer {
    /// What the first server answers when the other is `second`.
    fn of(first: First, second: &Server) -> Answer {
        match first {
            First::Redirects => Answer::Redirects(second.port),
            First::RedirectsOnceSignedIn => Answer::RedirectsOnceSignedIn(second.port),
        }
    }

    /// The whole response to a request whose head is `head`.
    fn response(self, head: &str) -> String {
        let signed_in = has_authorization(head);
        let redirect = |port: u16| {
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/octo/alpha.git/info/refs?service=git-upload-pack\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
        };
        let sign_in = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        match self {
            Answer::SignIn => sign_in.to_owned(),
            Answer::Redirects(port) => redirect(port),
            Answer::RedirectsOnceSignedIn(port) if signed_in => redirect(port),
            Answer::RedirectsOnceSignedIn(_) => sign_in.to_owned(),
        }
    }
}

/// Whether a request head holds an `Authorization` line.
fn has_authorization(head: &str) -> bool {
    head.lines()
        .any(|line| line.to_ascii_lowercase().starts_with("authorization:"))
}

/// A server on `127.0.0.1:0` that keeps each request's head and answers as it was told.
struct Server {
    port: u16,
    heads: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start(answer: Answer) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|e| panic!("could not listen on the loopback: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("no address: {e}"))
            .port();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (heads, stop) = (Arc::clone(&heads), Arc::clone(&stop));
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        serve(stream, answer, &heads);
                    }
                }
            })
        };
        Server {
            port,
            heads,
            stop,
            thread: Some(thread),
        }
    }

    /// The heads of the requests so far, in order.
    fn heads(&self) -> Vec<String> {
        self.heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // A connection wakes the thread out of its wait for one.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads one request's head from `stream`, keeps it and answers it.
fn serve(mut stream: TcpStream, answer: Answer, heads: &Mutex<Vec<String>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let response = answer.response(&head);
    heads
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(head);
    let _ = stream.write_all(response.as_bytes());
}

/// `git <pair> ls-remote <url>` in an environment with nothing but the made-up credential,
/// waited for at most 30 seconds and then killed.
fn ls_remote(git: &Path, pair: &[String], url: &str) -> Output {
    ls_remote_with(git, pair, url, "")
}

/// [`ls_remote`] with `config` as the scratch home's `.gitconfig`.
fn ls_remote_with(git: &Path, pair: &[String], url: &str, config: &str) -> Output {
    let home = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    std::fs::write(home.path().join(".gitconfig"), config)
        .unwrap_or_else(|e| panic!("could not write the configuration: {e}"));
    let mut child = Command::new("env")
        .args(["-i", &format!("PATH={}", path_variable())])
        .arg(format!("HOME={}", home.path().display()))
        .args(["GIT_CONFIG_NOSYSTEM=1", "GIT_TERMINAL_PROMPT=0", "LC_ALL=C"])
        .arg(format!("SMITHAGENTS_GIT_USER={USER}"))
        .arg(format!("SMITHAGENTS_GIT_TOKEN={TOKEN}"))
        .arg(git)
        .args(pair)
        .args(["ls-remote", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("could not run git: {e}"));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                break;
            }
        }
    }
    child
        .wait_with_output()
        .unwrap_or_else(|e| panic!("git did not finish: {e}"))
}

/// One redirect test: `git` asks the first server, which `first` makes answer, and the second
/// is where it sends git.
fn follows_a_redirect(git: &Path, version: &str, first: First) {
    let second = Server::start(Answer::SignIn);
    let at_first = Server::start(Answer::of(first, &second));
    // The product's pair, for the first server's own (http) origin.
    let pair = [
        "-c".to_owned(),
        "credential.helper=".to_owned(),
        "-c".to_owned(),
        format!(
            "credential.http://127.0.0.1:{}.helper={CREDENTIAL_HELPER}",
            at_first.port
        ),
    ];
    let url = format!("http://127.0.0.1:{}/octo/alpha.git", at_first.port);
    let out = ls_remote(git, &pair, &url);
    assert!(!out.status.success(), "{version} {first:?}");
    let at_second = second.heads();
    assert!(
        !at_second.is_empty(),
        "{version} {first:?}: git did not follow the redirect"
    );
    assert!(
        at_second
            .iter()
            .all(|head| !has_authorization(head) && !head.contains(TOKEN)),
        "{version} {first:?}: the redirect's host was given the credential"
    );
    if first == First::RedirectsOnceSignedIn {
        assert!(
            at_first.heads().iter().any(|head| has_authorization(head)),
            "{version}: the helper did not answer for its own host"
        );
    }
}

#[test]
fn a_redirect_to_another_host_is_given_no_credential() {
    let pair = helper_config(HOST);
    assert_eq!(
        pair[3],
        format!("credential.https://{HOST}.helper={CREDENTIAL_HELPER}")
    );
    for (git, version) in programs_to_test() {
        println!("ran on: {version}");
        for first in [First::Redirects, First::RedirectsOnceSignedIn] {
            follows_a_redirect(&git, &version, first);
        }
    }
}

/// The configuration of a TLS server with one self-signed certificate for `127.0.0.1`, no
/// client authentication and the default protocol versions, with the certificate in PEM.
fn tls_config() -> (Arc<rustls::ServerConfig>, String) {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .unwrap_or_else(|e| panic!("no key: {e}"));
    let cert = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()])
        .unwrap_or_else(|e| panic!("no certificate parameters: {e}"))
        .self_signed(&key)
        .unwrap_or_else(|e| panic!("no certificate: {e}"));
    let der = rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
        key.serialize_der(),
    ));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap_or_else(|e| panic!("no protocol versions: {e}"))
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], der)
        .unwrap_or_else(|e| panic!("no server configuration: {e}"));
    (Arc::new(config), pem_of(cert.der()))
}

/// A certificate's DER as PEM (the crate's rcgen has no PEM output).
fn pem_of(der: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0_u32, |bits, (at, byte)| {
            bits | (u32::from(*byte) << (16 - 8 * at))
        });
        for at in 0..4 {
            if at <= chunk.len() {
                text.push(char::from(
                    ALPHABET[((bits >> (18 - 6 * at)) & 63) as usize],
                ));
            } else {
                text.push('=');
            }
        }
    }
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for line in text.as_bytes().chunks(64) {
        pem.push_str(&String::from_utf8_lossy(line));
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem
}

/// A TLS server on `127.0.0.1:0` that keeps each request's head. It answers `401` asking for
/// a Basic sign-in to a request with no `Authorization` line, and `302` to plain http on
/// `redirect_port` to one with it.
struct TlsServer {
    port: u16,
    /// The server's certificate, in PEM.
    pem: String,
    heads: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TlsServer {
    fn start(redirect_port: u16) -> TlsServer {
        let (config, pem) = tls_config();
        let listener = TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|e| panic!("could not listen on the loopback: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("no address: {e}"))
            .port();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (heads, stop) = (Arc::clone(&heads), Arc::clone(&stop));
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        serve_tls(stream, &config, redirect_port, &heads);
                    }
                }
            })
        };
        TlsServer {
            port,
            pem,
            heads,
            stop,
            thread: Some(thread),
        }
    }

    /// The heads of the requests so far, in order.
    fn heads(&self) -> Vec<String> {
        self.heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for TlsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // A connection wakes the thread out of its wait for one.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads one request's head from `stream` over TLS, keeps it and answers it.
fn serve_tls(
    stream: TcpStream,
    config: &Arc<rustls::ServerConfig>,
    redirect_port: u16,
    heads: &Mutex<Vec<String>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(conn) = rustls::ServerConnection::new(Arc::clone(config)) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(conn, stream);
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match tls.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let response = if has_authorization(&head) {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{redirect_port}/octo/alpha.git/info/refs?service=git-upload-pack\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    } else {
        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
    };
    heads
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(head);
    let _ = tls.write_all(response.as_bytes());
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

#[test]
fn a_redirect_to_plain_http_is_refused() {
    for (git, version) in programs_to_test() {
        for guarded in [false, true] {
            // The redirect's target: plain http on 127.0.0.1:<b>.
            let plain = Server::start(Answer::SignIn);
            // 401, then a 302 to http://127.0.0.1:<b>/… once signed in.
            let tls = TlsServer::start(plain.port);
            let mut args = Vec::from(helper_config(&format!("127.0.0.1:{}", tls.port)));
            // The test's own certificate is not trusted.
            args.extend(["-c", "http.sslVerify=false"].map(String::from));
            if guarded {
                args.extend(NO_PLAIN_HTTP.map(String::from));
            }
            let out = ls_remote(
                &git,
                &args,
                &format!("https://127.0.0.1:{}/octo/alpha.git", tls.port),
            );
            assert!(!out.status.success(), "{version}, guarded {guarded}");
            assert!(
                tls.heads().iter().any(|head| has_authorization(head)),
                "{version}, guarded {guarded}: the helper did not answer for its own https origin"
            );
            if guarded {
                assert!(
                    plain.heads().is_empty(),
                    "{version}: git followed a redirect to plain http ({} requests)",
                    plain.heads().len()
                );
            } else {
                // Without the option git follows the redirect: the guarded case shows the option.
                assert!(
                    !plain.heads().is_empty(),
                    "{version}: git did not follow the redirect, so this test shows nothing"
                );
            }
        }
    }
}

/// Whether a request got through to a fresh TLS server when `ls-remote` of its address ran
/// with the scratch home's `.gitconfig` that `config` makes (from the address and the path of
/// a file holding the server's certificate), with the clone's verification settings or not.
fn reaches_tls(git: &Path, clone_settings: bool, config: impl Fn(&str, &Path) -> String) -> bool {
    let plain = Server::start(Answer::SignIn);
    let tls = TlsServer::start(plain.port);
    let dir = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, &tls.pem)
        .unwrap_or_else(|e| panic!("could not write the certificate: {e}"));
    let url = format!("https://127.0.0.1:{}/octo/alpha.git", tls.port);
    let mut args = Vec::from(helper_config(&format!("127.0.0.1:{}", tls.port)));
    if clone_settings {
        args.extend(verify_host(&url));
    }
    ls_remote_with(git, &args, &url, &config(&url, &ca));
    !tls.heads().is_empty()
}

#[test]
fn the_calls_that_carry_the_credential_verify_the_host_whatever_the_configuration_says() {
    let nothing = |_: &str, _: &Path| String::new();
    // A file's generic and URL-specific settings both skip the check.
    let skips = |url: &str, _: &Path| {
        format!("[http]\n\tsslVerify = false\n[http \"{url}\"]\n\tsslVerify = false\n")
    };
    let trusts = |_: &str, ca: &Path| format!("[http]\n\tsslCAInfo = {}\n", ca.display());
    let mut honoured = 0;
    for (git, version) in programs_to_test() {
        // The certificate is not trusted by default, and the file's settings skip the check:
        // the control for the runs below.
        assert!(
            !reaches_tls(&git, false, nothing),
            "{version}: the certificate is trusted, so the runs below show nothing"
        );
        assert!(
            reaches_tls(&git, false, skips),
            "{version}: the file's settings did not skip the check"
        );
        // The clone's settings win over both of the file's.
        assert!(
            !reaches_tls(&git, true, skips),
            "{version}: the clone's settings did not win over the file's"
        );
        // A certificate authority the person names still works, on a git that honours it.
        if reaches_tls(&git, false, trusts) {
            assert!(
                reaches_tls(&git, true, trusts),
                "{version}: the clone's settings refused a trusted certificate"
            );
            honoured += 1;
        }
    }
    // The run is the only control showing that "nothing got through" above comes from the
    // certificate and not from settings that break git: it may not be skipped on every git.
    assert!(
        honoured > 0,
        "no git honoured http.sslCAInfo, so the trusted run never ran"
    );
}

/// The configuration of a person who rewrites `alias` to the server's own address and skips
/// the certificate check for that address: the address the clone is told is the alias, the URL
/// git uses is the rewritten one.
fn rewriting(alias: &str, used: &str) -> String {
    let base = used.trim_end_matches("alpha.git");
    let from = alias.trim_end_matches("alpha.git");
    format!("[url \"{base}\"]\n\tinsteadOf = {from}\n[http \"{used}\"]\n\tsslVerify = false\n")
}

#[tokio::test]
async fn a_rewritten_address_is_refused_before_the_host_is_reached() {
    for (git, version) in programs_to_test() {
        // The control: with this rewrite, a file's setting for the rewritten URL outranks the
        // address's own key, so the settings of the address alone let the request through
        // the check: only the refusal below keeps the credential from the host.
        {
            let plain = Server::start(Answer::SignIn);
            let tls = TlsServer::start(plain.port);
            let host = format!("127.0.0.1:{}", tls.port);
            let alias = format!("https://{host}/alias/alpha.git");
            let used = format!("https://{host}/octo/alpha.git");
            let mut args = Vec::from(helper_config(&host));
            args.extend(verify_host(&alias));
            ls_remote_with(&git, &args, &alias, &rewriting(&alias, &used));
            assert!(
                !tls.heads().is_empty(),
                "{version}: the rewrite and the file's setting did not let the request through, so the run below shows nothing"
            );
        }
        // The clone, told the alias: git names the rewritten URL, so it is refused and nothing
        // reaches the server.
        let plain = Server::start(Answer::SignIn);
        let tls = TlsServer::start(plain.port);
        let host = format!("127.0.0.1:{}", tls.port);
        let alias = format!("https://{host}/alias/alpha.git");
        let used = format!("https://{host}/octo/alpha.git");
        let scratch = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let home = scratch.path().join("home");
        std::fs::create_dir(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        std::fs::write(home.join(".gitconfig"), rewriting(&alias, &used))
            .unwrap_or_else(|e| panic!("could not write the configuration: {e}"));
        let stand_in = smithagents_test_support::shell_script(
            &scratch.path().join("git"),
            &format!(
                "export HOME='{home}' XDG_CONFIG_HOME='{home}/.config' GIT_CONFIG_NOSYSTEM=1\nexec '{git}' \"$@\"",
                home = home.display(),
                git = git.display()
            ),
        );
        let folder = CloneFolder::make(&scratch.path().join("alpha"))
            .await
            .unwrap_or_else(|e| panic!("the folder was not made: {e:?}"));
        let credential = GitCredential {
            user: USER.to_owned(),
            host: host.clone(),
            token: smithagents_plugin_host::Secret::new(TOKEN),
        };
        let got = with_git_program(
            stand_in,
            clone_into(
                &folder,
                &scratch.path().join("templates"),
                &alias,
                Some(&credential),
                Duration::from_secs(60),
            ),
        )
        .await;
        assert!(
            tls.heads().is_empty(),
            "{version}: a request got through to a host whose certificate was not trusted ({} requests)",
            tls.heads().len()
        );
        assert!(
            matches!(got, Err(CloneError::AddressNotUsable)),
            "{version}: {got:?}"
        );
    }
}

/// A scratch home whose `.gitconfig` makes `origin` of every repository a remote that git
/// serves with the program `git-remote-canary`, and lets git run it whatever else is said;
/// the program, on `bin/` of the scratch folder, records only whether the token variable was
/// set and fails.
struct Canary {
    tmp: TempDir,
}

impl Canary {
    fn new() -> Canary {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let ran = tmp.path().join("ran");
        let bin = tmp.path().join("bin");
        let home = tmp.path().join("home");
        for dir in [&bin, &home] {
            std::fs::create_dir(dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        }
        let body = format!(
            "if [ \"${{SMITHAGENTS_GIT_TOKEN+set}}\" = set ]; then echo token-set; else echo token-unset; fi >> '{}'\nexit 1",
            ran.display()
        );
        smithagents_test_support::shell_script(&bin.join("git-remote-canary"), &body);
        std::fs::write(
            home.join(".gitconfig"),
            "[remote \"origin\"]\n\tvcs = canary\n[protocol \"canary\"]\n\tallow = always\n",
        )
        .unwrap_or_else(|e| panic!("could not write the configuration: {e}"));
        Canary { tmp }
    }

    fn home(&self) -> std::path::PathBuf {
        self.tmp.path().join("home")
    }

    /// `PATH` with the canary's folder first.
    fn path(&self) -> String {
        format!(
            "{}:{}",
            self.tmp.path().join("bin").display(),
            path_variable()
        )
    }

    /// What the canary recorded, one line for each run; empty when it never ran.
    fn ran(&self) -> String {
        std::fs::read_to_string(self.tmp.path().join("ran")).unwrap_or_default()
    }

    /// A repository whose `origin` is `address`, made by `git` in this home.
    fn repository(&self, git: &Path, address: &str) -> std::path::PathBuf {
        let repo = self.tmp.path().join("repo");
        let run = |args: &[&str]| {
            let out = Command::new("env")
                .args(["-i", &format!("PATH={}", self.path())])
                .arg(format!("HOME={}", self.home().display()))
                .args(["GIT_CONFIG_NOSYSTEM=1", "LC_ALL=C"])
                .arg(git)
                .args(["-C", self.tmp.path().to_str().unwrap_or_default()])
                .args(args)
                .stdin(Stdio::null())
                .output()
                .unwrap_or_else(|e| panic!("could not run git: {e}"));
            assert!(out.status.success(), "git {args:?} failed in the scratch");
        };
        run(&["init", "--quiet", "repo"]);
        run(&["-C", "repo", "config", "remote.origin.url", address]);
        repo
    }

    /// `git ls-remote origin` in `repo` with the made-up token variable in the environment
    /// and `list` as `GIT_ALLOW_PROTOCOL` when it is given.
    fn ls_remote_origin(&self, git: &Path, repo: &Path, list: Option<&str>) -> Output {
        let mut cmd = Command::new("env");
        cmd.args(["-i", &format!("PATH={}", self.path())])
            .arg(format!("HOME={}", self.home().display()))
            .args(["GIT_CONFIG_NOSYSTEM=1", "GIT_TERMINAL_PROMPT=0", "LC_ALL=C"])
            .arg(format!("SMITHAGENTS_GIT_TOKEN={TOKEN}"));
        if let Some(list) = list {
            cmd.arg(format!("GIT_ALLOW_PROTOCOL={list}"));
        }
        cmd.arg(git)
            .args(["ls-remote", "origin"])
            .current_dir(repo)
            .stdin(Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("could not run git: {e}"))
    }
}

#[tokio::test]
async fn a_program_the_configuration_names_for_origin_is_not_given_the_credential() {
    for (git, version) in programs_to_test() {
        // Nothing listens on this port of the loopback: no request is made, and no real
        // host is named.
        let address = "https://127.0.0.1:9/octo/alpha.git";
        // The control: git run as the owner's own, with the token variable in its
        // environment, runs the program the configuration names for `origin`, though
        // `ls-remote --get-url` still answers the address.
        let control = Canary::new();
        let repo = control.repository(&git, address);
        control.ls_remote_origin(&git, &repo, None);
        assert_eq!(
            control.ran(),
            "token-set\n",
            "{version}: the configuration did not make git run the program, so the run below shows nothing"
        );
        // The same, with the list the clone's calls carry: git refuses the program.
        let listed = Canary::new();
        let repo = listed.repository(&git, address);
        let out = listed.ls_remote_origin(&git, &repo, Some("https"));
        assert!(
            listed.ran().is_empty(),
            "{version}: git ran the program with the token variable set under the list"
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("not allowed"),
            "{version}: git did not refuse the transport"
        );
        // The clone itself.
        let canary = Canary::new();
        let stand_in = smithagents_test_support::shell_script(
            &canary.tmp.path().join("git"),
            &format!(
                "export PATH='{}' HOME='{home}' XDG_CONFIG_HOME='{home}/.config' GIT_CONFIG_NOSYSTEM=1\nexec '{git}' \"$@\"",
                canary.path(),
                home = canary.home().display(),
                git = git.display()
            ),
        );
        let folder = CloneFolder::make(&canary.tmp.path().join("alpha"))
            .await
            .unwrap_or_else(|e| panic!("the folder was not made: {e:?}"));
        let credential = GitCredential {
            user: USER.to_owned(),
            host: "127.0.0.1:9".to_owned(),
            token: smithagents_plugin_host::Secret::new(TOKEN),
        };
        let got = with_git_program(
            stand_in,
            clone_into(
                &folder,
                &canary.tmp.path().join("templates"),
                address,
                Some(&credential),
                Duration::from_secs(60),
            ),
        )
        .await;
        assert!(
            canary.ran().is_empty(),
            "{version}: the clone's call ran the program the configuration names"
        );
        match got {
            Err(CloneError::Failed { line, .. }) => assert!(
                line.contains("not allowed"),
                "{version}: the clone did not fail with git's refusal of the transport"
            ),
            other => panic!("{version}: {other:?}"),
        }
    }
}
