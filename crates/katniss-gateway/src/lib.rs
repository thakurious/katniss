//! The phone gateway (PLAN A33.2, A33.5): the web app's files and `/v1` over a unix socket that only `tailscale serve`
//! (and this user) can reach. It is a thin translator and judges nothing: the daemon decides what a phone may do.
//! What it keeps for itself is the HTTP edge: the `Host` and `Origin` checks, body caps and timeouts, the lockout
//! after repeated failures, the numbered event stream a phone can resume by `Last-Event-ID`, and the static files.

// A response is the error side of the edge's checks (a refusal is already the reply): boxing it would only add noise.
#![allow(clippy::result_large_err)]

mod daemon;
mod hub;
mod serve;

pub use daemon::Link;
pub use hub::Hub;
pub use serve::{serve, Gateway, Settings};

/// The wire's version, in `GET /v1/hello`.
pub const PROTOCOL: u64 = 1;
