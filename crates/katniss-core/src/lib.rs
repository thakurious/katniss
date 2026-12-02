//! Config, database and migrations, models, redaction, project resolution and day logic.

pub mod capabilities;
pub mod config;
pub mod dates;
pub mod day;
pub mod db;
pub mod heard;
pub mod integrations;
pub mod jobs;
pub mod learn;
pub mod links;
pub mod meeting_text;
pub mod meetings;
pub mod paths;
pub mod phone;
pub mod project;
pub mod proto;
pub mod redact;
pub mod resolve;
pub mod selfcare;
pub mod settings;
pub mod skills;
pub mod slackfiles;
pub mod social;
pub mod store;
pub mod todos;
pub mod voices;
pub mod worklog;

/// Version of the workspace, shared by every binary and reported by `doctor`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_semver_shaped() {
        let parts: Vec<&str> = VERSION.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.parse::<u32>().is_ok()));
    }
}
