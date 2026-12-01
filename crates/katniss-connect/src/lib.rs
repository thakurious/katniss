//! The connectors of A12 (and D42's full Slack and Jira control in [`remote`]): Jira (REST), Slack (through the human's own `slack-mcp`, read tools only) and Gmail
//! (REST, read-only plus compose). Each reads only what the human selected in Settings and never writes to an
//! outside service except through a [`katniss_core::integrations::Confirmed`] action: the one value only a human's
//! confirmation can make.

pub mod digest;
pub mod fake;
pub mod gmail;
pub mod google;
pub mod http;
pub mod jira;
pub mod jira_edit;
pub mod jira_sync;
pub mod linkedin;
pub mod mcp;
pub mod media;
pub mod publish;
pub mod remote;
pub mod secrets;
pub mod slack;
pub mod slack_file_tools;
pub mod slack_files;
pub mod slack_footer;
pub mod slack_read;
pub mod t3;
pub mod t3_signin;
pub mod t3_tools;
pub mod triage;

pub use http::Error;
