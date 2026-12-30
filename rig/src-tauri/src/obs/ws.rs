//! The little of WebSocket that talking to OBS takes: one connection to this PC itself, text
//! both ways. There is no way to name another address, and what the other side answers is never
//! followed anywhere.

use ring::digest;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// The longest message taken, whole or in parts.
pub const MOST: usize = 1024 * 1024;
const MOST_HEAD: usize = 8 * 1024;
const CONNECT: Duration = Duration::from_millis(300);
const SEND: Duration = Duration::from_secs(1);

const TEXT: u8 = 1;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// It ended without a word: the connection is gone.
pub const GONE: u16 = 1006;
const NOT_RIGHT: u16 = 1002;
const NOT_TEXT: u16 = 1003;
const NOT_UTF8: u16 = 1007;
const TOO_LONG: u16 = 1009;

#[derive(Debug, PartialEq)]
pub enum Msg {
    Text(String),
    /// It is over, with the other side's code or one of those above. Every later read says so too.
    Closed(u16),
}

#[derive(Debug, PartialEq)]
pub enum No {
    /// Nothing listens there.
    Absent,
    /// Something does, and it does not talk WebSocket as it should.
    Wrong,
}

pub struct Ws {
    s: TcpStream,
    /// What came and is not a whole frame yet.
    buf: Vec<u8>,
    /// The parts so far of a message that comes in parts.
    parts: Option<Vec<u8>>,
    over: Option<u16>,
}

/// What a server that got `key` must answer with.
pub fn accept(key: &str) -> String {
    let d = digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    crate::dash::base64(d.as_ref())
}

fn timed_out(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted)
}

/// Whether this answer opens the connection: status 101, a change to WebSocket and the right key,
/// and nothing else.
fn opens(head: &str, key: &str) -> bool {
    let mut lines = head.split("\r\n");
    let mut status = lines.next().unwrap_or("").split(' ');
    let right = status.next().is_some_and(|v| v.starts_with("HTTP/1.")) && status.next() == Some("101");
    let headers: Vec<(&str, &str)> = lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim(), v.trim())).collect();
    let all = |name: &str| headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1).collect::<Vec<_>>();
    // One that may come as a list, with commas between.
    let says = |name: &str, what: &str| all(name).iter().flat_map(|v| v.split(',')).any(|v| v.trim().eq_ignore_ascii_case(what));
    right && says("Upgrade", "websocket") && says("Connection", "Upgrade") && all("Sec-WebSocket-Accept") == [accept(key)]
}

impl Ws {
    /// Opens a connection to this port of this PC. The answer has to be there by `until`.
    pub fn connect(port: u16, until: Instant) -> Result<Ws, No> {
        let to = SocketAddr::from(([127, 0, 0, 1], port));
        let s = TcpStream::connect_timeout(&to, CONNECT).map_err(|_| No::Absent)?;
        let _ = s.set_nodelay(true);
        s.set_write_timeout(Some(SEND)).map_err(|_| No::Wrong)?;
        let mut ws = Ws { s, buf: Vec::new(), parts: None, over: None };
        let mut key = [0u8; 16];
        getrandom::fill(&mut key).map_err(|_| No::Wrong)?;
        let key = crate::dash::base64(&key);
        let ask = format!("GET / HTTP/1.1\r\nHost: {to}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n");
        ws.s.write_all(ask.as_bytes()).map_err(|_| No::Wrong)?;
        loop {
            if let Some(end) = ws.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head: Vec<u8> = ws.buf.drain(..end + 4).collect();
                let good = std::str::from_utf8(&head[..end]).is_ok_and(|h| opens(h, &key));
                return if good { Ok(ws) } else { Err(No::Wrong) };
            }
            if ws.buf.len() > MOST_HEAD || Instant::now() >= until || !matches!(ws.more(until), Ok(true)) {
                return Err(No::Wrong);
            }
        }
    }

    /// Takes in what has come. False when nothing did in time.
    fn more(&mut self, until: Instant) -> Result<bool, u16> {
        let left = until.saturating_duration_since(Instant::now());
        // Nothing at all would mean to wait for ever.
        self.s.set_read_timeout(Some(left.max(Duration::from_millis(1)))).map_err(|_| GONE)?;
        let mut some = [0u8; 16 * 1024];
        match self.s.read(&mut some) {
            Ok(0) => Err(GONE),
            Ok(n) => {
                self.buf.extend_from_slice(&some[..n]);
                Ok(true)
            }
            Err(e) if timed_out(&e) => Ok(false),
            Err(_) => Err(GONE),
        }
    }

    /// The next whole frame that is here: whether it is a last part, its kind and what is in it.
    fn frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, u16> {
        let b = &self.buf;
        if b.len() < 2 {
            return Ok(None);
        }
        let (last, kind) = (b[0] & 0x80 != 0, b[0] & 0x0F);
        // No extension was asked for, and a server never masks.
        if b[0] & 0x70 != 0 || b[1] & 0x80 != 0 {
            return Err(NOT_RIGHT);
        }
        let (len, at) = match b[1] {
            126 if b.len() < 4 => return Ok(None),
            126 => (u16::from_be_bytes([b[2], b[3]]) as u64, 4),
            127 if b.len() < 10 => return Ok(None),
            127 => (u64::from_be_bytes([b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9]]), 10),
            n => (n as u64, 2),
        };
        if kind >= CLOSE && (!last || len > 125) {
            return Err(NOT_RIGHT);
        }
        if len > MOST as u64 {
            return Err(TOO_LONG);
        }
        let end = at + len as usize;
        if b.len() < end {
            return Ok(None);
        }
        let inside = self.buf.drain(..end).skip(at).collect();
        Ok(Some((last, kind, inside)))
    }

    /// One message, or None when no whole one came in time. What came of it is kept.
    pub fn read(&mut self, timeout: Duration) -> Option<Msg> {
        if let Some(code) = self.over {
            return Some(Msg::Closed(code));
        }
        let until = Instant::now() + timeout;
        match self.next(until) {
            Ok(m) => m.map(Msg::Text),
            Err(code) => {
                self.over = Some(code);
                Some(Msg::Closed(code))
            }
        }
    }

    fn next(&mut self, until: Instant) -> Result<Option<String>, u16> {
        loop {
            let Some((last, kind, inside)) = self.frame()? else {
                if !self.more(until)? {
                    return Ok(None);
                }
                continue;
            };
            let whole = match (kind, self.parts.take()) {
                (PING, parts) => {
                    self.parts = parts;
                    self.send(PONG, &inside)?;
                    None
                }
                (PONG, parts) => {
                    self.parts = parts;
                    None
                }
                (CLOSE, _) => {
                    let code = inside.get(..2).map_or(1005, |c| u16::from_be_bytes([c[0], c[1]]));
                    let _ = self.send(CLOSE, inside.get(..2).unwrap_or(&[]));
                    return Err(code);
                }
                (TEXT, None) => Some(inside),
                (0, Some(mut parts)) => {
                    if parts.len() + inside.len() > MOST {
                        return Err(TOO_LONG);
                    }
                    parts.extend(inside);
                    Some(parts)
                }
                (2, None) => return Err(NOT_TEXT),
                _ => return Err(NOT_RIGHT),
            };
            match whole {
                Some(w) if last => return String::from_utf8(w).map(Some).map_err(|_| NOT_UTF8),
                Some(w) => self.parts = Some(w),
                None => {}
            }
            // However much more there is: one that never stops must not hold up the thread.
            if Instant::now() >= until {
                return Ok(None);
            }
        }
    }

    fn send(&mut self, kind: u8, inside: &[u8]) -> Result<(), u16> {
        let mut mask = [0u8; 4];
        getrandom::fill(&mut mask).map_err(|_| GONE)?;
        let mut out = vec![0x80 | kind];
        match inside.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n if n <= 0xFFFF => {
                out.push(0x80 | 126);
                out.extend((n as u16).to_be_bytes());
            }
            n => {
                out.push(0x80 | 127);
                out.extend((n as u64).to_be_bytes());
            }
        }
        out.extend(mask);
        out.extend(inside.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.s.write_all(&out).map_err(|_| GONE)
    }

    /// Sends one message. After an error nothing more goes through.
    pub fn text(&mut self, text: &str) -> Result<(), u16> {
        if let Some(code) = self.over {
            return Err(code);
        }
        self.send(TEXT, text.as_bytes()).inspect_err(|code| self.over = Some(*code))
    }
}

impl Drop for Ws {
    fn drop(&mut self) {
        if self.over.is_none() {
            let _ = self.send(CLOSE, &1000u16.to_be_bytes());
        }
    }
}

/// The other side, for tests.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::net::TcpListener;

    pub struct Peer {
        pub s: TcpStream,
        buf: Vec<u8>,
    }

    pub fn listen() -> (TcpListener, u16) {
        let l = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let port = l.local_addr().unwrap().port();
        (l, port)
    }

    pub fn frame(first: u8, inside: &[u8]) -> Vec<u8> {
        let mut out = vec![first];
        match inside.len() {
            n if n < 126 => out.push(n as u8),
            n if n <= 0xFFFF => {
                out.push(126);
                out.extend((n as u16).to_be_bytes());
            }
            n => {
                out.push(127);
                out.extend((n as u64).to_be_bytes());
            }
        }
        out.extend(inside);
        out
    }

    /// Reads what a client asks and answers with what `say` makes of its key.
    pub fn greet(mut s: TcpStream, say: impl Fn(&str) -> String) -> Peer {
        let mut head = Vec::new();
        let mut one = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut one).unwrap();
            head.push(one[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("GET / HTTP/1.1\r\n") && head.contains("\r\nUpgrade: websocket\r\n") && head.contains("\r\nSec-WebSocket-Version: 13\r\n"));
        let key = head.split_once("Sec-WebSocket-Key: ").unwrap().1.split_once("\r\n").unwrap().0;
        s.write_all(say(key).as_bytes()).unwrap();
        Peer { s, buf: Vec::new() }
    }

    pub fn good(key: &str) -> String {
        format!("HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {}\r\n\r\n", accept(key))
    }

    impl Peer {
        /// The next frame of the client's, its kind and what is in it. None when it has gone.
        pub fn read(&mut self) -> Option<(u8, Vec<u8>)> {
            loop {
                if self.buf.len() >= 2 {
                    assert!(self.buf[1] & 0x80 != 0, "a client masks what it sends");
                    let (len, at) = match self.buf[1] & 0x7F {
                        126 if self.buf.len() >= 4 => (u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize, 4),
                        126 => (usize::MAX / 2, 4),
                        127 => panic!("nothing sent is that long"),
                        n => (n as usize, 2),
                    };
                    if self.buf.len() >= at + 4 + len {
                        let all: Vec<u8> = self.buf.drain(..at + 4 + len).collect();
                        let mask = &all[at..at + 4];
                        return Some((all[0] & 0x0F, all[at + 4..].iter().enumerate().map(|(i, b)| b ^ mask[i % 4]).collect()));
                    }
                }
                let mut some = [0u8; 4096];
                match self.s.read(&mut some) {
                    Ok(n) if n > 0 => self.buf.extend(&some[..n]),
                    _ => return None,
                }
            }
        }
        pub fn raw(&mut self, bytes: &[u8]) {
            let _ = self.s.write_all(bytes);
        }
        pub fn text(&mut self, t: &str) {
            self.raw(&frame(0x81, t.as_bytes()));
        }
        pub fn close(&mut self, code: u16) {
            self.raw(&frame(0x88, &code.to_be_bytes()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use std::thread::{sleep, spawn};

    const LONG: Duration = Duration::from_secs(3);

    fn soon() -> Instant {
        Instant::now() + LONG
    }

    /// A connection to a server that does `then` once it is open.
    fn with(then: impl FnOnce(&mut Peer) + Send + 'static) -> Ws {
        let (l, port) = listen();
        spawn(move || {
            let mut p = greet(l.accept().unwrap().0, good);
            then(&mut p);
            // The client hears all of it before the connection goes.
            while p.read().is_some() {}
        });
        Ws::connect(port, soon()).ok().unwrap()
    }

    fn text(t: &str) -> Option<Msg> {
        Some(Msg::Text(t.into()))
    }

    #[test]
    fn the_answer_to_a_key_is_the_one_of_the_standard() {
        assert_eq!(accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn the_answer_has_to_change_to_websocket() {
        let head = |more: &str| format!("HTTP/1.1 101 Switching Protocols\r\n{more}Sec-WebSocket-Accept: {}", accept("k"));
        for fine in ["Upgrade: websocket\r\nConnection: Upgrade\r\n", "UPGRADE: WebSocket\r\nconnection: keep-alive, upgrade\r\n", "Connection: keep-alive\r\nConnection:Upgrade\r\nUpgrade:websocket\r\n"] {
            assert!(opens(&head(fine), "k"), "{fine}");
        }
        for bad in ["", "Upgrade: websocket\r\n", "Connection: Upgrade\r\n", "Upgrade: h2c\r\nConnection: Upgrade\r\n", "Upgrade: websocket\r\nConnection: close\r\n", "Upgrade: websocket\r\nConnection: Upgrades\r\n"] {
            assert!(!opens(&head(bad), "k"), "{bad}");
        }
    }

    #[test]
    fn opens_for_101_and_the_right_key_and_nothing_else() {
        let says: [fn(&str) -> String; 5] = [
            |k| good(k).replace("101 Switching Protocols", "302 Found\r\nLocation: /elsewhere"),
            |k| good(k).replace("101 Switching Protocols", "200 OK"),
            |_| good("another key"),
            |_| "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n".into(),
            |_| format!("HTTP/1.1 101 {}", "x".repeat(MOST_HEAD * 2)),
        ];
        for (i, say) in says.into_iter().enumerate() {
            let (l, port) = listen();
            let server = spawn(move || {
                let _kept = greet(l.accept().unwrap().0, say);
                // Nobody comes back to look elsewhere.
                l.set_nonblocking(true).unwrap();
                sleep(Duration::from_millis(100));
                l.accept().is_err()
            });
            assert_eq!(Ws::connect(port, soon()).err(), Some(No::Wrong), "{i}");
            assert!(server.join().unwrap());
        }
        // Nothing listens on a port that was let go of.
        let (l, port) = listen();
        drop(l);
        assert_eq!(Ws::connect(port, soon()).err(), Some(No::Absent));
        // One that takes the call and says nothing is not waited for longer than was asked.
        let (_l, port) = listen();
        let before = Instant::now();
        assert_eq!(Ws::connect(port, before + Duration::from_millis(100)).err(), Some(No::Wrong));
        assert!(before.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_frame_in_pieces_is_kept_until_it_is_whole() {
        let mut ws = with(|p| {
            let f = frame(0x81, "h\u{e9}llo".as_bytes());
            for b in f {
                p.raw(&[b]);
                sleep(Duration::from_millis(40));
            }
        });
        let (before, mut nothing) = (Instant::now(), 0);
        let got = loop {
            match ws.read(Duration::from_millis(10)) {
                None => nothing += 1,
                m => break m,
            }
            assert!(before.elapsed() < LONG);
        };
        assert_eq!(got, text("h\u{e9}llo"));
        assert!(nothing > 0);
    }

    #[test]
    fn a_message_in_parts_is_joined_and_a_ping_between_them_answered() {
        let (tell, told) = std::sync::mpsc::channel();
        let mut ws = with(move |p| {
            p.raw(&frame(0x01, b"one "));
            p.raw(&frame(0x89, b"there?"));
            p.raw(&frame(0x00, b"two "));
            p.raw(&frame(0x80, b"three"));
            p.text(&"x".repeat(70_000));
            tell.send((p.read(), p.read())).unwrap();
        });
        assert_eq!(ws.read(LONG), text("one two three"));
        assert_eq!(ws.read(LONG), text(&"x".repeat(70_000)));
        ws.text(&"y".repeat(300)).unwrap();
        assert_eq!(told.recv_timeout(LONG).unwrap(), (Some((PONG, b"there?".to_vec())), Some((TEXT, vec![b'y'; 300]))));
    }

    #[test]
    fn what_is_too_long_or_not_right_ends_it() {
        let huge = |first: u8, len: u64| [&[first, 127][..], &len.to_be_bytes()].concat();
        let part = vec![b'x'; MOST / 2 + 1];
        let cases = [
            (huge(0x81, MOST as u64 + 1), TOO_LONG),
            (huge(0x81, u64::MAX), TOO_LONG),
            ([frame(0x01, &part), frame(0x80, &part)].concat(), TOO_LONG),
            // Masked, as only a client may; then an extension nobody asked for.
            (vec![0x81, 0x81, 1, 2, 3, 4, b'a'], NOT_RIGHT),
            (frame(0xC1, b"a"), NOT_RIGHT),
            (frame(0x80, b"a part of nothing"), NOT_RIGHT),
            ([frame(0x01, b"a"), frame(0x81, b"b")].concat(), NOT_RIGHT),
            (frame(0x09, b"a ping in parts"), NOT_RIGHT),
            (frame(0x82, b"not text"), NOT_TEXT),
            (frame(0x81, &[0xFF, 0xFE]), NOT_UTF8),
        ];
        for (i, (bytes, code)) in cases.into_iter().enumerate() {
            let mut ws = with(move |p| p.raw(&bytes));
            assert_eq!(ws.read(LONG), Some(Msg::Closed(code)), "{i}");
            // And it stays over.
            assert_eq!((ws.read(LONG), ws.text("x")), (Some(Msg::Closed(code)), Err(code)), "{i}");
        }
        let mut ws = with(|p| p.text(&"x".repeat(MOST)));
        assert!(matches!(ws.read(LONG), Some(Msg::Text(t)) if t.len() == MOST));
    }

    #[test]
    fn the_code_it_is_closed_with_is_told() {
        let mut ws = with(|p| p.close(4009));
        assert_eq!(ws.read(LONG), Some(Msg::Closed(4009)));
        let mut ws = with(|p| p.raw(&frame(0x88, b"")));
        assert_eq!(ws.read(LONG), Some(Msg::Closed(1005)));
        // Gone in the middle of a frame.
        let mut ws = with(|p| {
            p.raw(&frame(0x81, b"half of this")[..5]);
            p.s.shutdown(std::net::Shutdown::Both).unwrap();
        });
        assert_eq!(ws.read(LONG), Some(Msg::Closed(GONE)));
    }

    #[test]
    fn one_that_never_stops_is_not_listened_to_for_ever() {
        for (first, again) in [(None, frame(0x89, b"")), (None, frame(0x8A, b"")), (Some(frame(0x01, b"")), frame(0x00, b""))] {
            let mut ws = with(move |p| {
                p.raw(&first.unwrap_or_default());
                let many = again.repeat(500);
                while p.s.write_all(&many).is_ok() {}
            });
            let before = Instant::now();
            assert_eq!(ws.read(Duration::from_millis(100)), None);
            assert!(before.elapsed() < Duration::from_millis(1000), "{:?}", before.elapsed());
        }
    }

    #[test]
    fn a_short_wait_is_short() {
        let mut ws = with(|_| {});
        let before = Instant::now();
        for _ in 0..4 {
            assert_eq!(ws.read(Duration::from_millis(50)), None);
        }
        assert!(before.elapsed() < Duration::from_millis(700), "{:?}", before.elapsed());
    }
}