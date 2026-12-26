//! Shared Meron core library surface.
//!
//! The desktop app still runs `src/main.rs` as a JSON-lines stdio sidecar. This
//! library is the first extraction point for mobile hosts: protocol constants
//! and wire types live here so desktop, Android, and future FFI bindings share
//! one source of truth.

pub mod app;
pub mod avatar;
pub mod backup;
pub mod caldav;
pub mod calendar;
pub mod carddav;
pub mod changelog;
pub mod chat;
pub mod commands;
pub mod eml;
pub mod engine;
pub mod ffi;
mod ffi_chat;
mod google_grant;
pub mod google_tasks;
pub mod imap;
pub mod linkify;
pub mod log;
pub mod mail_model;
pub mod mcp_mail;
pub mod message_source;
pub mod net_broker;
pub mod net_guard;
pub mod oauth;
pub mod openpgp;
pub mod parse;
pub mod protocol;
pub mod proxy;
pub mod quiet_hours;
pub mod quote;
pub mod reaction;
pub mod reminders;
pub mod reply;
pub mod rss;
pub mod search_query;
pub mod secrets;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod secrets_portal;
pub mod signature;
pub mod smtp;
pub mod store;
pub mod sync;
pub mod tags;
pub mod tasks;
#[cfg(test)]
mod test_support;
// Lets test code shared with the sidecar binary name this crate as it does.
#[cfg(test)]
extern crate self as meron_core;
pub mod thread_list;
pub mod thread_read;
pub mod tls;
pub mod unified;
pub mod utf7;
pub mod verification_code;
mod xml_ref;
