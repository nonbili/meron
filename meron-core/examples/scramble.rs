//! Scrambles a sign-in client's id or secret for src/app/oauth_clients.rs:
//! `cargo run --example scramble -- <value>`.

fn main() {
    let Some(value) = std::env::args().nth(1) else {
        eprintln!("usage: cargo run --example scramble -- <client id or secret>");
        std::process::exit(1);
    };
    println!("{}", meron_core::app::oauth_clients::scramble(&value));
}
