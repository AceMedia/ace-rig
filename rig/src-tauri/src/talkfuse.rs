//! Signing in with a Talk Fuse account. `rig/docs/TALKFUSE.md` is the design.
//!
//! - The person signs in in their own browser, on Talk Fuse's page. Ace Rig never shows a
//!   password box and never sees a password.
//! - The browser comes back to a listener on 127.0.0.1, at a port Windows picks, that takes one
//!   answer and closes.
//! - Every call to Talk Fuse is made from here, never from a page, to one fixed host over https.
//! - The refresh token is kept in Windows Credential Manager, the access token in memory only.
//!   Neither is ever written to the settings, the log or an answer to a page.
//! - Nothing here runs by itself. A call is made when the person presses a key.
//!
//! Until Talk Fuse has the `ace-rig` client live, the card is only offered when Ace Rig is
//! started with `--talkfuse`.

use serde::Serialize;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, WebviewWindow};

const HOST: &str = "https://talkfuse.com";
const BASE: &str = "https://talkfuse.com/wp-json/talkfuse-sso/v1";
const CLIENT: &str = "ace-rig";
const SCOPE: &str = "profile";
/// How long the listener waits for the browser.
const WAIT: Duration = Duration::from_secs(300);
/// An access token with less than this left is not used any more.
const MARGIN: Duration = Duration::from_secs(60);
/// No answer of Talk Fuse's is longer.
const LARGEST: usize = 64 * 1024;
const START_ARG: &str = "--talkfuse";

const ENDED: &str = "TalkFuse has ended this sign-in. Sign in again.";
const UNREACHABLE: &str = "TalkFuse could not be reached. Nothing was changed, so try again later.";
const NOT_SIGNED_IN: &str = "You are not signed in.";

// ---------- small tools ----------

/// Base64 for addresses, without padding.
fn b64url(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..=chunk.len() {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// So many bytes that nobody can guess, as text for an address.
fn random(bytes: usize) -> Result<String, String> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).map_err(|e| format!("Windows gave no random numbers: {e}"))?;
    Ok(b64url(&b))
}

/// What Talk Fuse is shown of the secret that only this sign-in knows (PKCE, S256).
fn challenge(verifier: &str) -> String {
    b64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// None for what is not properly encoded, or is not text.
fn decode(text: &str) -> Option<String> {
    let (mut out, mut bytes) = (Vec::new(), text.bytes());
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => u8::from_str_radix(std::str::from_utf8(&[bytes.next()?, bytes.next()?]).ok()?, 16).ok()?,
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&")
}

fn redirect(port: u16) -> String {
    format!("http://127.0.0.1:{port}/signin")
}

fn authorize(redirect: &str, state: &str, challenge: &str) -> String {
    format!("{BASE}/authorize?{}", form(&[("response_type", "code"), ("client_id", CLIENT), ("redirect_uri", redirect), ("scope", SCOPE), ("state", state), ("code_challenge", challenge), ("code_challenge_method", "S256")]))
}

// ---------- the listener ----------

#[derive(Debug, PartialEq)]
enum Heard {
    /// The code to exchange.
    Code(String),
    /// Talk Fuse, or the person on its page, said no. In words for the person.
    Refused(String),
    /// Not the answer: something else found the port. With the status to answer it with.
    Other(u16),
}

/// What one request to the listener is. Only `GET /signin` with this sign-in's `state` counts.
fn heard(request: &str, state: &str) -> Heard {
    let mut words = request.lines().next().unwrap_or_default().split(' ');
    let (Some("GET"), Some(target)) = (words.next(), words.next()) else { return Heard::Other(405) };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/signin" {
        return Heard::Other(404);
    }
    let find = |key: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == key).and_then(|(_, v)| decode(v));
    if find("state").as_deref() != Some(state) {
        return Heard::Other(400);
    }
    if let Some(error) = find("error") {
        return Heard::Refused(match error.as_str() {
            "access_denied" => "You said no on TalkFuse's page, so nothing was signed in.".into(),
            _ => {
                let said: String = find("error_description").unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect();
                format!("TalkFuse did not sign you in. {said}").trim().to_string()
            }
        });
    }
    match find("code") {
        Some(code) if !code.is_empty() && code.len() <= 512 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b)) => Heard::Code(code),
        _ => Heard::Other(400),
    }
}

/// A whole answer to the browser: a small page of our own that loads nothing.
fn page(status: u16, title: &str, text: &str) -> String {
    let body = format!("<!doctype html><meta charset=\"utf-8\"><title>Ace Rig</title><body style=\"font:16px system-ui;margin:15vh auto;max-width:28em;padding:0 1em;background:#1a1b1e;color:#eeeef0\"><h1 style=\"font-size:20px\">{title}</h1><p>{text}</p>");
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Bad Request",
    };
    format!("HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// The first lines of a request, or nothing from one that sends none in time.
fn head(stream: &mut TcpStream) -> String {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let (mut all, mut part) = (Vec::new(), [0u8; 1024]);
    while all.len() < 8192 && !all.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut part) {
            Ok(n) if n > 0 => all.extend_from_slice(&part[..n]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// Waits for the browser to come back. The code, or why there is none: None when the person
/// changed their mind, which needs no words.
fn listen(listener: &TcpListener, state: &str, stop: &AtomicBool, until: Instant) -> Result<String, Option<String>> {
    listener.set_nonblocking(true).map_err(|e| Some(e.to_string()))?;
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err(None);
        }
        if Instant::now() >= until {
            return Err(Some("Nothing came back from your browser in five minutes, so the sign-in was given up.".into()));
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let (answer, done) = match heard(&head(&mut stream), state) {
            Heard::Code(code) => (page(200, "Signed in", "You can close this tab and go back to Ace Rig."), Some(Ok(code))),
            Heard::Refused(why) => (page(200, "Not signed in", "You can close this tab. Ace Rig says why."), Some(Err(Some(why)))),
            Heard::Other(status) => (page(status, "Nothing here", "This address is only for signing in to Ace Rig."), None),
        };
        let _ = stream.write_all(answer.as_bytes());
        let _ = stream.flush();
        if let Some(done) = done {
            return done;
        }
    }
}

// ---------- Talk Fuse, and where the token is kept ----------

/// An answer from Talk Fuse. Status 0 is no answer at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    status: u16,
    body: Value,
}

impl Reply {
    fn word(&self, key: &str) -> Option<&str> {
        self.body[key].as_str().filter(|t| !t.is_empty())
    }

    /// Talk Fuse says this sign-in is over. Anything else that is not a yes is trouble on the
    /// way, and the token is kept.
    fn ended(&self) -> bool {
        matches!((self.status, self.word("error")), (400, Some("invalid_grant")) | (401, Some("invalid_client")))
    }
}

pub trait Server: Send {
    fn token(&self, form: &[(&str, &str)]) -> Reply;
    fn userinfo(&self, access: &str) -> Reply;
    fn revoke(&self, token: &str) -> Reply;
}

/// One secret under one name, as Windows Credential Manager keeps it for the Windows user.
pub trait Vault: Send {
    /// The name shown with it, and the token.
    fn read(&self) -> Result<Option<(String, String)>, String>;
    fn write(&self, name: &str, token: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// The sign-in is over, and is forgotten here too.
    SignedOut(String),
    /// Try again later. Nothing was forgotten.
    Later(String),
}

impl Trouble {
    fn words(self) -> String {
        match self {
            Trouble::SignedOut(w) | Trouble::Later(w) => w,
        }
    }
}

pub struct Account {
    server: Box<dyn Server>,
    vault: Box<dyn Vault>,
    /// The access token and when it ends. Never written anywhere.
    access: Option<(String, Instant)>,
}

impl Account {
    fn new(server: Box<dyn Server>, vault: Box<dyn Vault>) -> Account {
        Account { server, vault, access: None }
    }

    /// Who is signed in, as far as this PC knows without asking: Some("") for somebody whose
    /// name was never learned.
    fn name(&self) -> Option<String> {
        self.vault.read().ok().flatten().map(|(name, _)| name)
    }

    fn forget(&mut self) {
        self.access = None;
        let _ = self.vault.delete();
    }

    /// Keeps what a token answer holds. The refresh token is stored before anything is used.
    fn keep(&mut self, r: &Reply, name: &str, now: Instant) -> Result<String, String> {
        let (Some(access), Some(refresh)) = (r.word("access_token"), r.word("refresh_token")) else { return Err("TalkFuse's answer made no sense.".into()) };
        self.vault.write(name, refresh).map_err(|e| format!("Windows could not keep the sign-in: {e}"))?;
        let lasts = r.body["expires_in"].as_u64().unwrap_or(3600).clamp(60, 86_400);
        self.access = Some((access.to_string(), now + Duration::from_secs(lasts)));
        Ok(access.to_string())
    }

    /// The name of whoever this access token is for, if it is one of ours from Talk Fuse.
    fn who(&self, access: &str) -> Result<String, Reply> {
        let r = self.server.userinfo(access);
        if r.status != 200 || r.word("iss") != Some(HOST) || r.word("client_id") != Some(CLIENT) || r.word("sub").is_none() {
            return Err(r);
        }
        let name = r.word("name").or(r.word("username")).unwrap_or_default();
        Ok(name.chars().filter(|c| !c.is_control()).take(80).collect())
    }

    /// The last step of signing in: the code for tokens, and then whose they are.
    fn finish(&mut self, code: &str, verifier: &str, redirect: &str, now: Instant) -> Result<String, String> {
        let r = self.server.token(&[("grant_type", "authorization_code"), ("client_id", CLIENT), ("redirect_uri", redirect), ("code", code), ("code_verifier", verifier)]);
        if r.status != 200 {
            return Err(if r.status == 0 { UNREACHABLE.into() } else { "TalkFuse did not accept the sign-in. Try again.".to_string() });
        }
        let access = self.keep(&r, "", now)?;
        match self.who(&access) {
            Ok(name) => {
                // Only the name changes: the token is the one just stored.
                if let Ok(Some((_, refresh))) = self.vault.read() {
                    let _ = self.vault.write(&name, &refresh);
                }
                Ok(name)
            }
            // An answer that is not about us is not one to trust the tokens on.
            Err(r) if r.status == 200 => {
                self.forget();
                Err("TalkFuse's answer was not for Ace Rig, so nothing was signed in.".into())
            }
            // Signed in all the same. The name is learned at the next check.
            Err(_) => Ok(String::new()),
        }
    }

    /// An access token that is good for a while yet, refreshed if need be. One caller at a
    /// time, since the account is behind a lock, and a refresh token is never shown twice.
    fn token(&mut self, now: Instant) -> Result<String, Trouble> {
        if let Some((access, until)) = &self.access {
            if *until > now + MARGIN {
                return Ok(access.clone());
            }
        }
        let (name, refresh) = self.vault.read().map_err(Trouble::Later)?.ok_or_else(|| Trouble::SignedOut(NOT_SIGNED_IN.into()))?;
        let r = self.server.token(&[("grant_type", "refresh_token"), ("client_id", CLIENT), ("refresh_token", &refresh)]);
        if r.ended() {
            self.forget();
            return Err(Trouble::SignedOut(ENDED.into()));
        }
        if r.status != 200 {
            return Err(Trouble::Later(UNREACHABLE.into()));
        }
        self.keep(&r, &name, now).map_err(Trouble::Later)
    }

    /// Asks Talk Fuse who is signed in, which also shows whether the sign-in still stands.
    fn check(&mut self, now: Instant) -> Result<String, Trouble> {
        for _ in 0..2 {
            let access = self.token(now)?;
            match self.who(&access) {
                Ok(name) => {
                    if let Ok(Some((_, refresh))) = self.vault.read() {
                        let _ = self.vault.write(&name, &refresh);
                    }
                    return Ok(name);
                }
                // The access token was ended early: once more, with a new one.
                Err(r) if r.status == 401 => self.access = None,
                Err(_) => break,
            }
        }
        Err(Trouble::Later(UNREACHABLE.into()))
    }

    /// Ends the sign-in at Talk Fuse and forgets it here. Says so if Talk Fuse did not hear.
    fn sign_out(&mut self) -> Option<String> {
        let token = self.vault.read().ok().flatten().map(|(_, t)| t);
        let told = token.is_none_or(|t| self.server.revoke(&t).status == 200);
        self.forget();
        (!told).then(|| "You are signed out on this PC. TalkFuse could not be reached, so this sign-in may still be listed at talkfuse.com under your apps until it runs out.".into())
    }
}

// ---------- the real ones ----------

struct Web;

impl Web {
    fn ask(&self, post: Option<String>, path: &str, bearer: Option<&str>) -> Reply {
        // The same one that the updater sets, in case it has not run yet.
        #[allow(deprecated)]
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        tauri::async_runtime::block_on(Self::send(post, format!("{BASE}/{path}"), bearer.map(String::from))).unwrap_or_default()
    }

    async fn send(post: Option<String>, url: String, bearer: Option<String>) -> Result<Reply, Box<dyn std::error::Error>> {
        let agent = format!("AceRig/{} https://rig.acemedia.ninja", env!("CARGO_PKG_VERSION"));
        let client = reqwest::Client::builder().user_agent(agent).https_only(true).redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(30)).build()?;
        // No Origin header is ever sent: Talk Fuse refuses this client's token calls with one.
        let mut question = match post {
            Some(body) => client.post(&url).header("Content-Type", "application/x-www-form-urlencoded").body(body),
            None => client.get(&url),
        }
        .header("Accept", "application/json");
        if let Some(b) = bearer {
            question = question.header("Authorization", format!("Bearer {b}"));
        }
        let mut answer = question.send().await?;
        let status = answer.status().as_u16();
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await? {
            body.extend_from_slice(&part);
            if body.len() > LARGEST {
                return Err("The answer is too long.".into());
            }
        }
        Ok(Reply { status, body: serde_json::from_slice(&body).unwrap_or_default() })
    }
}

impl Server for Web {
    fn token(&self, pairs: &[(&str, &str)]) -> Reply {
        self.ask(Some(form(pairs)), "token", None)
    }

    fn userinfo(&self, access: &str) -> Reply {
        self.ask(None, "userinfo", Some(access))
    }

    fn revoke(&self, token: &str) -> Reply {
        self.ask(Some(form(&[("token", token), ("client_id", CLIENT)])), "revoke", None)
    }
}

#[cfg(windows)]
mod os {
    use super::Vault;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

    /// A generic credential of the Windows user, which Windows keeps encrypted for them.
    pub struct Windows(pub &'static str);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    unsafe fn text(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let len = (0..).take_while(|i| *p.add(*i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }

    impl Vault for Windows {
        fn read(&self) -> Result<Option<(String, String)>, String> {
            let mut found: *mut CREDENTIALW = std::ptr::null_mut();
            unsafe {
                if CredReadW(wide(self.0).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
                    return match GetLastError() {
                        ERROR_NOT_FOUND => Ok(None),
                        e => Err(format!("Windows Credential Manager did not answer ({e}).")),
                    };
                }
                let c = &*found;
                let token = if c.CredentialBlob.is_null() { Vec::new() } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec() };
                let name = text(c.UserName);
                CredFree(found as *const _);
                Ok(String::from_utf8(token).ok().filter(|t| !t.is_empty()).map(|t| (name, t)))
            }
        }

        fn write(&self, name: &str, token: &str) -> Result<(), String> {
            let (mut target, mut user, mut blob) = (wide(self.0), wide(name), token.as_bytes().to_vec());
            let mut c: CREDENTIALW = unsafe { std::mem::zeroed() };
            c.Type = CRED_TYPE_GENERIC;
            c.TargetName = target.as_mut_ptr();
            c.UserName = user.as_mut_ptr();
            c.CredentialBlob = blob.as_mut_ptr();
            c.CredentialBlobSize = blob.len() as u32;
            c.Persist = CRED_PERSIST_LOCAL_MACHINE;
            if unsafe { CredWriteW(&c, 0) } == 0 {
                return Err(format!("Windows Credential Manager refused ({}).", unsafe { GetLastError() }));
            }
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            unsafe {
                if CredDeleteW(wide(self.0).as_ptr(), CRED_TYPE_GENERIC, 0) == 0 && GetLastError() != ERROR_NOT_FOUND {
                    return Err(format!("Windows Credential Manager refused ({}).", GetLastError()));
                }
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub struct Windows(pub &'static str);

    impl super::Vault for Windows {
        fn read(&self) -> Result<Option<(String, String)>, String> {
            Ok(None)
        }
        fn write(&self, _name: &str, _token: &str) -> Result<(), String> {
            Err("Only Windows has this.".into())
        }
        fn delete(&self) -> Result<(), String> {
            Ok(())
        }
    }
}

// ---------- for the page ----------

fn account() -> std::sync::MutexGuard<'static, Account> {
    static ONE: OnceLock<Mutex<Account>> = OnceLock::new();
    ONE.get_or_init(|| Mutex::new(Account::new(Box::new(Web), Box::new(os::Windows("AceRig:TalkFuse"))))).lock().unwrap_or_else(|e| e.into_inner())
}

/// The sign-in that is waiting for the browser, if one is: setting it gives it up.
static WAITING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
/// What the last thing asked for came to, in words, if it needs any.
static NOTE: Mutex<Option<String>> = Mutex::new(None);

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether signing in is offered at all in this run.
fn offered() -> bool {
    std::env::args().skip(1).any(|a| a == START_ARG)
}

fn must_be_offered(window: &WebviewWindow) -> Result<(), String> {
    crate::only_main(window)?;
    offered().then_some(()).ok_or("Signing in with TalkFuse is not offered yet.".into())
}

/// What the page shows. No token is ever in it.
#[derive(Serialize, Clone, Debug)]
pub struct State {
    offered: bool,
    signed_in: bool,
    /// Empty when it is not known yet.
    name: String,
    /// The browser is open and the answer has not come.
    waiting: bool,
    note: Option<String>,
}

fn state() -> State {
    let offered = offered();
    // Without it, Credential Manager is not even asked.
    let name = if offered { account().name() } else { None };
    State { offered, signed_in: name.is_some(), name: name.unwrap_or_default(), waiting: locked(&WAITING).is_some(), note: locked(&NOTE).clone() }
}

fn say(app: &AppHandle, note: Option<String>) -> State {
    *locked(&NOTE) = note;
    let s = state();
    let _ = app.emit("talkfuse", s.clone());
    s
}

#[tauri::command(async)]
pub fn talkfuse_state() -> State {
    state()
}

/// Opens Talk Fuse's sign-in page in the person's browser and waits for it to come back. The
/// answer arrives as the event "talkfuse".
#[tauri::command(async)]
pub fn talkfuse_sign_in(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    must_be_offered(&window)?;
    let mut waiting = locked(&WAITING);
    if waiting.is_some() {
        return Err("A sign-in is already waiting in your browser. Finish it there, or cancel it here.".into());
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| format!("Ace Rig could not listen for your browser: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let (verifier, state_word, back) = (random(32)?, random(24)?, redirect(port));
    let url = authorize(&back, &state_word, &challenge(&verifier));
    #[cfg(windows)]
    crate::dock::shell::browse(&url)?;
    #[cfg(not(windows))]
    return Err(format!("Only Windows opens {url}."));
    let stop = Arc::new(AtomicBool::new(false));
    *waiting = Some(stop.clone());
    drop(waiting);
    let to = app.clone();
    std::thread::spawn(move || {
        let came = listen(&listener, &state_word, &stop, Instant::now() + WAIT);
        // Closed before the exchange: nothing else is to find the port.
        drop(listener);
        let note = match came {
            Ok(code) => account().finish(&code, &verifier, &back, Instant::now()).err(),
            Err(why) => why,
        };
        let done = note.is_none() && !stop.load(Ordering::SeqCst);
        *locked(&WAITING) = None;
        say(&to, note);
        if done {
            crate::show_main(to, Some("options".into()));
        }
    });
    Ok(say(&app, None))
}

/// Gives up a sign-in that is waiting for the browser.
#[tauri::command(async)]
pub fn talkfuse_cancel(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    crate::only_main(&window)?;
    if let Some(stop) = locked(&WAITING).take() {
        stop.store(true, Ordering::SeqCst);
    }
    Ok(say(&app, None))
}

/// Asks Talk Fuse whether the sign-in still stands, and whose it is.
#[tauri::command(async)]
pub fn talkfuse_check(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    must_be_offered(&window)?;
    let note = account().check(Instant::now()).err().map(Trouble::words);
    Ok(say(&app, note))
}

/// Signing out is always allowed, also in a run that does not offer signing in.
#[tauri::command(async)]
pub fn talkfuse_sign_out(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    crate::only_main(&window)?;
    let note = account().sign_out();
    Ok(say(&app, note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;

    #[test]
    fn the_challenge_is_the_one_in_the_standard() {
        // RFC 7636, appendix B.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        // RFC 4648, section 10, without the padding.
        for (plain, coded) in [("", ""), ("f", "Zg"), ("fo", "Zm8"), ("foo", "Zm9v"), ("foob", "Zm9vYg"), ("fooba", "Zm9vYmE"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(b64url(plain.as_bytes()), coded);
        }
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
        let (a, b) = (random(32).unwrap(), random(32).unwrap());
        assert!(a != b && a.len() == 43 && a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
    }

    #[test]
    fn the_browser_is_sent_to_talk_fuse_and_nowhere_else() {
        let url = authorize(&redirect(49152), "st-ate", "chal");
        assert_eq!(url, "https://talkfuse.com/wp-json/talkfuse-sso/v1/authorize?response_type=code&client_id=ace-rig&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2Fsignin&scope=profile&state=st-ate&code_challenge=chal&code_challenge_method=S256");
        assert_eq!(decode("http%3A%2F%2F127.0.0.1%3A49152%2Fsignin").as_deref(), Some("http://127.0.0.1:49152/signin"));
        assert_eq!(decode("a+b%20c").as_deref(), Some("a b c"));
        assert_eq!((decode("%"), decode("%zz"), decode("%ff")), (None, None, None));
        assert_eq!(form(&[("a b", "c&d=e")]), "a%20b=c%26d%3De");
    }

    #[test]
    fn only_the_answer_to_this_sign_in_is_heard() {
        let get = |target: &str| heard(&format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"), "right");
        assert_eq!(get("/signin?code=abc-123_x.y~z&state=right"), Heard::Code("abc-123_x.y~z".into()));
        assert_eq!(get("/signin?state=right&code=abc"), Heard::Code("abc".into()));
        // Another state, none, or a code that is not one.
        for bad in ["/signin?code=abc&state=wrong", "/signin?code=abc", "/signin", "/signin?state=right", "/signin?code=&state=right", "/signin?code=a%20b&state=right", "/signin?code=%3Cscript%3E&state=right"] {
            assert_eq!(get(bad), Heard::Other(400), "{bad}");
        }
        assert_eq!(get(&format!("/signin?code={}&state=right", "a".repeat(513))), Heard::Other(400));
        // Other places, and other ways of asking.
        for other in ["/", "/signin/", "/signin/x?code=abc&state=right", "/favicon.ico", "/SIGNIN?code=abc&state=right"] {
            assert_eq!(get(other), Heard::Other(404), "{other}");
        }
        assert_eq!(heard("POST /signin?code=abc&state=right HTTP/1.1\r\n\r\n", "right"), Heard::Other(405));
        assert_eq!((heard("", "right"), heard("nonsense", "right")), (Heard::Other(405), Heard::Other(405)));
        // A no, which only counts with the right state too.
        assert!(matches!(get("/signin?error=access_denied&state=right"), Heard::Refused(w) if w.contains("said no")));
        assert_eq!(get("/signin?error=server_error&error_description=Try+again%0D%0Alater&state=right"), Heard::Refused("TalkFuse did not sign you in. Try againlater".into()));
        assert_eq!(get("/signin?error=access_denied&state=wrong"), Heard::Other(400));
    }

    fn knock(port: u16, target: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).unwrap();
        let mut all = String::new();
        let _ = s.read_to_string(&mut all);
        all
    }

    #[test]
    fn the_listener_takes_one_answer_and_is_on_this_pc_only() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(addr.ip().is_loopback());
        let port = addr.port();
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            let waiting = s.spawn(|| listen(&listener, "right", &stop, Instant::now() + Duration::from_secs(20)));
            // What is not the answer is turned away, and the listener goes on waiting.
            assert!(knock(port, "/").starts_with("HTTP/1.1 404 "));
            assert!(knock(port, "/signin?code=stolen&state=guess").starts_with("HTTP/1.1 400 "));
            let page = knock(port, "/signin?code=the-code&state=right");
            assert!(page.starts_with("HTTP/1.1 200 ") && page.contains("Signed in") && page.contains("default-src 'none'") && page.contains("no-store"));
            assert!(!page.contains("the-code"));
            assert_eq!(waiting.join().unwrap(), Ok("the-code".into()));
        });
        // A no ends it as well, with words.
        std::thread::scope(|s| {
            let waiting = s.spawn(|| listen(&listener, "right", &stop, Instant::now() + Duration::from_secs(20)));
            assert!(knock(port, "/signin?error=access_denied&state=right").contains("Not signed in"));
            assert!(matches!(waiting.join().unwrap(), Err(Some(w)) if w.contains("said no")));
        });
        // Given up after its time, or at once when the person cancels.
        assert!(matches!(listen(&listener, "right", &stop, Instant::now()), Err(Some(w)) if w.contains("five minutes")));
        stop.store(true, Ordering::SeqCst);
        assert_eq!(listen(&listener, "right", &stop, Instant::now() + Duration::from_secs(20)), Err(None));
    }

    /// Talk Fuse as a list of answers to give, and a note of what it was asked.
    #[derive(Default)]
    struct Pretend {
        answers: Mutex<VecDeque<Reply>>,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Pretend {
        fn next(&self, what: String) -> Reply {
            self.asked.lock().unwrap().push(what);
            self.answers.lock().unwrap().pop_front().unwrap_or_default()
        }
    }

    impl Server for Pretend {
        fn token(&self, pairs: &[(&str, &str)]) -> Reply {
            self.next(format!("token {}", form(pairs)))
        }
        fn userinfo(&self, access: &str) -> Reply {
            self.next(format!("userinfo {access}"))
        }
        fn revoke(&self, token: &str) -> Reply {
            self.next(format!("revoke {token}"))
        }
    }

    #[derive(Default, Clone)]
    struct Drawer(Arc<Mutex<Option<(String, String)>>>);

    impl Vault for Drawer {
        fn read(&self) -> Result<Option<(String, String)>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn write(&self, name: &str, token: &str) -> Result<(), String> {
            *self.0.lock().unwrap() = Some((name.into(), token.into()));
            Ok(())
        }
        fn delete(&self) -> Result<(), String> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    fn tokens(access: &str, refresh: &str) -> Reply {
        Reply { status: 200, body: json!({ "access_token": access, "refresh_token": refresh, "expires_in": 3600, "token_type": "Bearer" }) }
    }

    fn me() -> Reply {
        Reply { status: 200, body: json!({ "sub": "42", "username": "shane", "name": "Shane\u{7}", "iss": HOST, "client_id": CLIENT, "scope": "profile" }) }
    }

    fn no(status: u16, error: &str) -> Reply {
        Reply { status, body: json!({ "error": error }) }
    }

    fn with(answers: Vec<Reply>, kept: Option<(&str, &str)>) -> (Account, Drawer, Arc<Mutex<Vec<String>>>) {
        let drawer = Drawer::default();
        *drawer.0.lock().unwrap() = kept.map(|(n, t)| (n.to_string(), t.to_string()));
        let server = Pretend { answers: Mutex::new(answers.into()), ..Pretend::default() };
        let asked = server.asked.clone();
        (Account::new(Box::new(server), Box::new(drawer.clone())), drawer, asked)
    }

    fn kept(d: &Drawer) -> Option<(String, String)> {
        d.0.lock().unwrap().clone()
    }

    #[test]
    fn signing_in_keeps_the_refresh_token_and_the_name() {
        let now = Instant::now();
        let (mut a, drawer, asked) = with(vec![tokens("acc-1", "ref-1"), me()], None);
        assert_eq!(a.name(), None);
        assert_eq!(a.finish("the-code", "the-verifier", "http://127.0.0.1:5000/signin", now), Ok("Shane".into()));
        assert_eq!(kept(&drawer), Some(("Shane".into(), "ref-1".into())));
        assert_eq!(a.name().as_deref(), Some("Shane"));
        assert_eq!(*asked.lock().unwrap(), ["token grant_type=authorization_code&client_id=ace-rig&redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2Fsignin&code=the-code&code_verifier=the-verifier", "userinfo acc-1"]);
        // The access token is used for its hour, with nothing asked.
        assert_eq!(a.token(now + Duration::from_secs(3000)), Ok("acc-1".into()));
        assert_eq!(asked.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_sign_in_that_does_not_hold_is_not_kept() {
        let now = Instant::now();
        // Refused, not reachable, or an answer without tokens.
        for (answer, words) in [(no(400, "invalid_grant"), "did not accept"), (Reply::default(), "could not be reached"), (Reply { status: 200, body: json!({}) }, "made no sense")] {
            let (mut a, drawer, _) = with(vec![answer], None);
            assert!(a.finish("c", "v", "r", now).unwrap_err().contains(words), "{words}");
            assert_eq!(kept(&drawer), None);
        }
        // Tokens that are for another app, or from elsewhere, are thrown away.
        for odd in [json!({ "sub": "1", "iss": HOST, "client_id": "fuse-forge" }), json!({ "sub": "1", "iss": "https://evil.example", "client_id": CLIENT }), json!({ "iss": HOST, "client_id": CLIENT })] {
            let (mut a, drawer, _) = with(vec![tokens("acc", "ref"), Reply { status: 200, body: odd }], None);
            assert!(a.finish("c", "v", "r", now).unwrap_err().contains("not for Ace Rig"));
            assert_eq!((kept(&drawer), a.access.is_none()), (None, true));
        }
        // Who it is could not be asked: signed in, and the name comes later.
        let (mut a, drawer, _) = with(vec![tokens("acc", "ref"), Reply::default()], None);
        assert_eq!(a.finish("c", "v", "r", now), Ok(String::new()));
        assert_eq!(kept(&drawer), Some((String::new(), "ref".into())));
    }

    #[test]
    fn a_refresh_stores_the_new_token_before_it_is_used() {
        let now = Instant::now();
        let (mut a, drawer, asked) = with(vec![tokens("acc-2", "ref-2"), tokens("acc-3", "ref-3")], Some(("Shane", "ref-1")));
        assert_eq!(a.token(now), Ok("acc-2".into()));
        assert_eq!(kept(&drawer), Some(("Shane".into(), "ref-2".into())));
        assert_eq!(asked.lock().unwrap()[0], "token grant_type=refresh_token&client_id=ace-rig&refresh_token=ref-1");
        // Within its last minute it is not used any more, and the newest refresh token is shown.
        assert_eq!(a.token(now + Duration::from_secs(3590)), Ok("acc-3".into()));
        assert_eq!(asked.lock().unwrap()[1], "token grant_type=refresh_token&client_id=ace-rig&refresh_token=ref-2");
        assert_eq!(kept(&drawer), Some(("Shane".into(), "ref-3".into())));
        // Nobody signed in: nothing is asked at all.
        let (mut a, _, asked) = with(vec![], None);
        assert_eq!(a.token(now), Err(Trouble::SignedOut(NOT_SIGNED_IN.into())));
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn only_talk_fuse_saying_so_signs_out() {
        let now = Instant::now();
        for ended in [no(400, "invalid_grant"), no(401, "invalid_client")] {
            let (mut a, drawer, _) = with(vec![ended], Some(("Shane", "ref-1")));
            assert_eq!(a.token(now), Err(Trouble::SignedOut(ENDED.into())));
            assert_eq!(kept(&drawer), None);
        }
        // Trouble on the way keeps the sign-in, whatever it looks like.
        for trouble in [Reply::default(), no(429, "slow_down"), no(503, "temporarily_unavailable"), no(500, "invalid_grant"), no(400, "unsupported_grant_type"), Reply { status: 502, body: Value::Null }, Reply { status: 200, body: json!("<html>") }] {
            let (mut a, drawer, _) = with(vec![trouble.clone()], Some(("Shane", "ref-1")));
            assert!(matches!(a.token(now), Err(Trouble::Later(_))), "{trouble:?}");
            assert_eq!(kept(&drawer), Some(("Shane".into(), "ref-1".into())), "{trouble:?}");
        }
    }

    #[test]
    fn a_check_asks_who_it_is_and_tries_once_more() {
        let now = Instant::now();
        let (mut a, drawer, asked) = with(vec![tokens("acc-2", "ref-2"), no(401, "invalid_token"), tokens("acc-3", "ref-3"), me()], Some(("", "ref-1")));
        assert_eq!(a.check(now), Ok("Shane".into()));
        assert_eq!(kept(&drawer), Some(("Shane".into(), "ref-3".into())));
        assert_eq!(asked.lock().unwrap().len(), 4);
        // Not reachable: still signed in. Ended: not.
        let (mut a, drawer, _) = with(vec![tokens("acc-2", "ref-2"), Reply::default()], Some(("Shane", "ref-1")));
        assert!(matches!(a.check(now), Err(Trouble::Later(_))));
        assert!(kept(&drawer).is_some());
        let (mut a, drawer, _) = with(vec![no(400, "invalid_grant")], Some(("Shane", "ref-1")));
        assert!(matches!(a.check(now), Err(Trouble::SignedOut(_))));
        assert!(kept(&drawer).is_none());
    }

    #[test]
    fn signing_out_forgets_here_whatever_talk_fuse_says() {
        let now = Instant::now();
        let (mut a, drawer, asked) = with(vec![tokens("acc-2", "ref-2"), Reply { status: 200, body: Value::Null }], Some(("Shane", "ref-1")));
        a.token(now).unwrap();
        assert_eq!(a.sign_out(), None);
        assert_eq!((kept(&drawer), a.access.is_none(), a.name()), (None, true, None));
        assert_eq!(asked.lock().unwrap()[1], "revoke ref-2");
        // Not reachable: signed out here all the same, and told so.
        let (mut a, drawer, _) = with(vec![], Some(("Shane", "ref-1")));
        assert!(a.sign_out().unwrap().contains("may still be listed"));
        assert_eq!(kept(&drawer), None);
        // Nobody signed in: nothing is asked.
        let (mut a, _, asked) = with(vec![], None);
        assert_eq!(a.sign_out(), None);
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn no_token_is_in_what_the_page_is_told() {
        let s = State { offered: true, signed_in: true, name: "Shane".into(), waiting: false, note: None };
        let mut keys: Vec<_> = serde_json::to_value(&s).unwrap().as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["name", "note", "offered", "signed_in", "waiting"]);
    }
}
