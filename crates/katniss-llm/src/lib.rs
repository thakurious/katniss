//! LLM client over `claude -p` with the LiteLLM fallback: prompts, schemas, usage ledger, and the
//! jobs that turn collected sessions into summaries (PLAN §1.7, A3).

pub mod act;
pub mod ask;
pub mod assistant;
pub mod claude;
pub mod client;
pub mod director;
pub mod features;
pub mod group;
pub mod litellm;
pub mod meeting;
pub mod opencode;
pub mod proc;
pub mod report;
pub mod routine;
pub mod schema;
pub mod summarize;
pub mod usage;

pub use client::{Agent, Call, Client, Error, Reply, TestReply, TextCall, TextReply};
pub use usage::{Class, Route, Utilization};
