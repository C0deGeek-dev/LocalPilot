//! The pair-programming mailbox protocol, natively.
//!
//! This crate is LocalPilot's implementation of the mailbox protocol that
//! Claude Code, Codex and LocalPilot use to pair on one working tree. The
//! protocol's normative source is its written specification (version 1.4) and
//! the language-neutral conformance suite that pins it; this crate is built to
//! those, not to any other implementation's code. It claims the specification's
//! **participant profile**: it joins, reads, posts, acknowledges, hands off,
//! signs off and accepts delivery, and leaves creating and retiring sessions to
//! a full implementation.
//!
//! One journal, many conformant writers: every file this crate reads or writes
//! is the same on-disk mailbox another implementation may be writing at the
//! same moment, so the lock, append and replace protocols here are exactly the
//! specification's, not a private variant.
//!
//! - [`layout`]: where each file lives (spec L-1, L-2).
//! - [`lock`]: lock files (L-5, L-6).
//! - [`fsio`]: whole-file reads and atomic replaces (L-7, L-8).
//! - [`jsonl`]: journal lines (J-1..J-8).
//! - [`records`]: typed records that keep unknown keys (V-1, V-1a).
//! - [`session`]: resolving the active session and its protocol version
//!   (S-7, V-3).
//! - [`ops`]: the participant operations, returning what a command line
//!   prints; `localpilot mesh` exposes them.
//! - [`tree`]: a no-VCS tree's scan, manifest and content digest, and the
//!   globs of `.pairignore` and companion write scopes.
//! - [`evidence`]: read-only evidence over the tree for the participants
//!   (find, anchor, verify); a LocalPilot service, not protocol.
//!
//! The suite this crate is held to is vendored in `conformance/`; a test in
//! the `localpilot` crate runs it against `localpilot mesh`.
#![forbid(unsafe_code)]

pub mod anchor;
mod error;
pub mod evidence;
pub mod fsio;
pub mod jsonl;
pub mod layout;
pub mod lock;
pub mod ops;
pub mod records;
pub mod session;
mod timefmt;
pub mod tree;

pub use error::MeshError;
pub use layout::Mailbox;
pub use ops::{Mesh, Out};
pub use timefmt::{parse_utc, utc_now};

/// The protocol version a plain session's first records carry (spec V-2); a
/// session that requires a later feature is stamped with that feature's version.
pub const PROTOCOL: &str = "1.4";

/// Features this crate implements that a record may name in `requires`
/// (spec V-8). Sessions opt into quota transitions explicitly.
///
/// `native-waiter-off` is implemented for `localpilot` roles only: a post
/// from one is never a native wake (spec N-5), so it owes a waiterless peer
/// nothing. [`session::native_wake_owed`] names the roles this crate refuses
/// to act as in such a session.
pub const FEATURES: &[&str] = &[
    "quota-takeover",
    "strict-signoff",
    "participant-instances",
    "review-snapshot",
    "native-waiter-off",
    "standby-seat",
    "standby-pool",
    "standby-change",
    "host-agy",
];
