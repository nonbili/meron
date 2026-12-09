//! Signing in with Google or Microsoft in the browser: the sign-in sends the
//! browser back to a page this app serves on 127.0.0.1, as installed apps do
//! (RFC 8252). The proof that this app started the sign-in (PKCE) and the
//! check that the answer belongs to it (`state`) are made here; the core
//! builds the sign-in address and swaps the answer for tokens.

use base64::Engine as _;
use gtk::glib;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What the sign-in page added to the address it sent the browser back to.
pub type Answer = HashMap<String, String>;

/// A random value no one can guess, URL-safe.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .expect("the system's random source is readable");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The PKCE challenge for a verifier: its SHA-256, URL-safe.
pub fn challenge(verifier: &str) -> String {
    let mut checksum = glib::Checksum::new(glib::ChecksumType::Sha256).expect("GLib has SHA-256");
    checksum.update(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(checksum.digest())
}

/// The page on 127.0.0.1 the browser comes back to. It waits until the
/// answer for `state` arrives, or until it is stopped.
pub struct Loopback {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    answered: async_channel::Sender<Answer>,
    /// The browser's connections, hung up on when the sign-in stops.
    visits: Arc<Mutex<Vec<TcpStream>>>,
}

impl Loopback {
    pub fn start(state: String) -> std::io::Result<(Loopback, async_channel::Receiver<Answer>)> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let stopped = Arc::new(AtomicBool::new(false));
        let (answered, answer) = async_channel::bounded(1);
        let visits: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let (done, sender, open) = (stopped.clone(), answered.clone(), visits.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                if let Ok(visit) = stream.try_clone() {
                    open.lock().unwrap().push(visit);
                }
                // Each visit on its own thread: a browser may open a
                // connection it never sends anything on.
                let (state, answered, done) = (state.clone(), sender.clone(), done.clone());
                std::thread::spawn(move || {
                    let mut stream = stream;
                    serve(&mut stream, &state, &answered, &done, address);
                    // Its copy kept for stopping would hold it open otherwise.
                    let _ = stream.shutdown(Shutdown::Both);
                });
            }
        });
        let loopback = Loopback {
            address,
            stopped,
            answered,
            visits,
        };
        Ok((loopback, answer))
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Stops waiting; a sign-in that comes back later finds no one. Whoever
    /// waits for the answer is told there won't be one, and connections the
    /// browser left open are hung up on.
    pub fn stop(&self) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            self.answered.close();
            // Wakes the listener, which then sees it is stopped.
            let _ = TcpStream::connect(self.address);
            for visit in self.visits.lock().unwrap().drain(..) {
                let _ = visit.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stop();
    }
}

fn serve(
    stream: &mut TcpStream,
    state: &str,
    answered: &async_channel::Sender<Answer>,
    done: &AtomicBool,
    address: SocketAddr,
) {
    let mut line = String::new();
    if BufReader::new(&*stream).read_line(&mut line).is_err() {
        return;
    }
    let answer = answer_in(&line);
    if done.load(Ordering::SeqCst)
        || answer
            .as_ref()
            .and_then(|a| a.get("state"))
            .map(String::as_str)
            != Some(state)
    {
        reply(
            stream,
            "400 Bad Request",
            "This sign-in isn't the one Meron is waiting for.",
        );
        return;
    }
    let answer = answer.unwrap_or_default();
    if answer.contains_key("code") && !answer.contains_key("error") {
        reply(
            stream,
            "200 OK",
            "Signed in. You can close this tab and return to Meron.",
        );
    } else {
        reply(
            stream,
            "200 OK",
            "Sign-in didn't finish. Return to Meron to try again.",
        );
    }
    if !done.swap(true, Ordering::SeqCst) {
        let _ = answered.send_blocking(answer);
        let _ = TcpStream::connect(address);
    }
}

fn reply(stream: &mut TcpStream, status: &str, message: &str) {
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>Meron</title>\
         <body style=\"font:16px sans-serif;text-align:center;padding-top:20vh\"><p>{message}</p>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

/// The query of a request line such as `GET /?code=…&state=… HTTP/1.1`.
fn answer_in(request_line: &str) -> Option<Answer> {
    let mut parts = request_line.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let query = parts.next()?.strip_prefix("/?")?;
    Some(
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(key, value)| (decode(key), decode(value)))
            .collect(),
    )
}

/// Undoes the percent-encoding of a query value.
fn decode(text: &str) -> String {
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = match bytes.get(at..at + 3) {
            Some([b'%', high, low]) => hex(*high).zip(hex(*low)).map(|(h, l)| h * 16 + l),
            _ => None,
        };
        match (escaped, bytes[at]) {
            (Some(byte), _) => {
                out.push(byte);
                at += 3;
            }
            (None, b'+') => {
                out.push(b' ');
                at += 1;
            }
            (None, byte) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_is_sha256_of_verifier() {
        // As Python's hashlib computes it.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mJ92K1Oy3oeJeAD1E9DLu2JaxmgWbk"),
            "E-FufS6c9EQ0b2XxGuTRWe8gnwlu80056XaIW-ZwFR4"
        );
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 43);
    }

    #[test]
    fn answer_is_read_from_request_line() {
        let answer =
            answer_in("GET /?state=abc&code=4%2F0Ab_x%2By&scope=a+b HTTP/1.1\r\n").unwrap();
        assert_eq!(answer["state"], "abc");
        assert_eq!(answer["code"], "4/0Ab_x+y");
        assert_eq!(answer["scope"], "a b");
        assert!(answer_in("GET /favicon.ico HTTP/1.1").is_none());
        assert!(answer_in("POST /?state=abc HTTP/1.1").is_none());
    }

    #[test]
    fn broken_escapes_stay_as_they_are() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz"), "%zz");
    }

    #[test]
    fn browser_coming_back_hands_over_answer() {
        let (loopback, answer) = Loopback::start("abc".into()).unwrap();
        let address = loopback
            .redirect_uri()
            .trim_start_matches("http://")
            .to_string();
        // A connection that never says anything doesn't hold things up.
        let _idle = TcpStream::connect(&address).unwrap();
        let mut wrong = TcpStream::connect(&address).unwrap();
        write!(wrong, "GET /?state=other&code=x HTTP/1.1\r\n\r\n").unwrap();
        let mut reply_text = String::new();
        wrong.read_to_string(&mut reply_text).unwrap();
        assert!(reply_text.starts_with("HTTP/1.1 400"));
        let mut browser = TcpStream::connect(&address).unwrap();
        write!(browser, "GET /?state=abc&code=xyz HTTP/1.1\r\n\r\n").unwrap();
        let mut page = String::new();
        browser.read_to_string(&mut page).unwrap();
        assert!(page.contains("Signed in"));
        assert_eq!(answer.recv_blocking().unwrap()["code"], "xyz");
    }

    #[test]
    fn stopping_lets_listener_go() {
        let (loopback, answer) = Loopback::start("abc".into()).unwrap();
        loopback.stop();
        drop(loopback);
        assert!(answer.recv_blocking().is_err());
    }

    #[test]
    fn stopping_ends_wait_despite_idle_connection() {
        let (loopback, answer) = Loopback::start("abc".into()).unwrap();
        let address = loopback
            .redirect_uri()
            .trim_start_matches("http://")
            .to_string();
        let mut idle = TcpStream::connect(&address).unwrap();
        // Give the listener a moment to take the connection in.
        while loopback.visits.lock().unwrap().is_empty() {
            std::thread::yield_now();
        }
        loopback.stop();
        assert!(answer.recv_blocking().is_err());
        // The browser's idle connection is hung up on.
        let mut rest = Vec::new();
        assert_eq!(idle.read_to_end(&mut rest).unwrap_or(0), 0);
    }
}
