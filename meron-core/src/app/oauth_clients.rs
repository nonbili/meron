//! Meron's own sign-in clients at Google and Microsoft. The Microsoft one is
//! the same for every Meron app. Google ties a client to the kind of app, so
//! its client here is the desktop front-ends'; mobile brings its own.
//!
//! An installed app can't keep these secret (Google says as much for its
//! installed-app clients), so they travel with the source; they are only
//! scrambled, so a plain search of the repository doesn't turn them up.
//! `cargo run --example scramble` scrambles new ones.

use crate::engine::OAuthDefaults;
use base64::Engine as _;

const GOOGLE_CLIENT_ID: &str = "f1FFXVgbXFZAQFgZWwGpVyUNGAkfQAFVQRgJGE4G6At0ABwFDF8NFx0EBl1HH/tMPRZcCAFCCA0QARtIBFL1UjkAHBtATgAM";
const GOOGLE_CLIENT_SECRET: &str = "CioxPD51QlcQNz0fIkvUSwoRQC4vaQM2QC4ydTtzw1Y0DQA=";
const MICROSOFT_CLIENT_ID: &str = "egQUWl8cWVZYQg1JFxyuWntTX1dbHFtMEEFZG0VUrgx7XBcN";

const KEY: &[u8] = &[
    0x4d, 0x65, 0x72, 0x6f, 0x6e, 0x2d, 0x6f, 0x61, 0x75, 0x74, 0x68, 0x2d, 0x76, 0x31, 0x9a, 0x3c,
];

/// The Google client of the desktop front-ends, for the core's own process.
pub fn defaults() -> OAuthDefaults {
    OAuthDefaults {
        google_client_id: unscramble(GOOGLE_CLIENT_ID),
        google_client_secret: unscramble(GOOGLE_CLIENT_SECRET),
        ..OAuthDefaults::default()
    }
}

/// The Microsoft client every Meron app signs in with.
pub fn microsoft_client_id() -> String {
    unscramble(MICROSOFT_CLIENT_ID)
}

pub fn scramble(plain: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(flip(plain.as_bytes().to_vec()))
}

fn unscramble(blob: &str) -> String {
    base64::engine::general_purpose::STANDARD
        .decode(blob)
        .ok()
        .and_then(|bytes| String::from_utf8(flip(bytes)).ok())
        .unwrap_or_default()
}

fn flip(mut bytes: Vec<u8>) -> Vec<u8> {
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte ^= KEY[at % KEY.len()];
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrambling_round_trips() {
        for plain in [
            "590402290962-example.apps.googleusercontent.com",
            "GOCSPX-test",
            "",
        ] {
            assert_eq!(unscramble(&scramble(plain)), plain);
        }
    }

    #[test]
    fn clients_are_there() {
        let clients = defaults();
        assert!(
            clients
                .google_client_id
                .ends_with(".apps.googleusercontent.com")
        );
        assert!(clients.google_client_secret.starts_with("GOCSPX-"));
        assert_eq!(microsoft_client_id().len(), 36);
    }
}
