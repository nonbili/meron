//! Chat services behind one interface.
//!
//! Each service is a [`ChatAdapter`]: it signs in, turns what the service sends
//! into [`Change`]s, and carries out [`Command`]s. Everything above it (chat
//! list, timeline, search, notifications) reads [`ChatStore`] and never learns
//! which service a conversation is on.
//!
//! - [`model`]: conversations, messages and changes to them, in Meron's terms.
//! - [`adapter`]: what a service has to implement.
//! - [`store`]: one encrypted database per account, and its only writer.
//! - [`runtime`]: keeps an account syncing and works through its outbox.
//! - [`accounts`]: which accounts exist, and removing one for good.
//! - [`search`]: one result list across accounts.
//! - [`service`]: all accounts, running, and signing in and out.
//! - [`view`]: what the frontends get to see.
//! - [`telegram`]: the first service.
//! - `signal`: the second, in builds with the `signal` feature.
//! - `matrix`: the third.
//!
//! A service's guarantees differ, and the types say so rather than pretend:
//! a message may have no id on the service, history may have gaps, and a send
//! may end up neither confirmed nor refused.

pub mod accounts;
pub mod adapter;
pub mod forward;
pub mod markup;
pub mod matrix;
mod members;
pub mod model;
mod photo;
pub mod runtime;
pub mod search;
pub mod service;
pub mod signal;
pub mod store;
pub mod telegram;
pub mod text;
pub mod view;

#[cfg(test)]
mod conformance;
#[cfg(test)]
mod fake;

pub use adapter::{
    AuthInput, AuthStep, ChatAdapter, Delivery, Outcome, Prepared, RecoveryJob, Sink, SyncMode,
};
pub use model::*;
pub use runtime::AccountRuntime;
pub use store::{ChatStore, MessageRow};
