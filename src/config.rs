use std::net::IpAddr;

use clap::{Parser, ValueEnum};

/// Source of truth for release information used by both the CLI and the web UI.
pub const DEFAULT_UPDATE_URL: &str = "https://api.github.com/repos/loopthread/ferocast/releases";

/// Version of this build. Unstable CI sets `FEROCAST_BUILD_VERSION` at compile
/// time; stable builds fall back to the crate version.
pub const VERSION: &str = match option_env!("FEROCAST_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// Which release line the updater follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum UpdateChannel {
    /// Published releases only.
    Stable,
    /// Unstable pre-releases tagged `-unstable.*`.
    Unstable,
}

impl UpdateChannel {
    /// Unstable binaries carry an `unstable` semver prerelease, so the running
    /// binary's channel can be inferred from its version.
    pub fn from_version(version: &str) -> Self {
        match semver::Version::parse(version) {
            Ok(parsed) if parsed.pre.as_str().starts_with("unstable.") => Self::Unstable,
            _ => Self::Stable,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Unstable => "unstable",
        }
    }
}

#[derive(Parser, Debug, Clone)]
#[command(name = "ferocast", version = VERSION)]
pub struct Args {
    #[arg(long, default_value = "0.0.0.0")]
    pub host: String,

    #[arg(long, default_value = "8090")]
    pub port: u16,

    #[arg(long)]
    pub data_dir: Option<String>,

    /// Address of a reverse proxy whose X-Forwarded-For and X-Forwarded-Proto
    /// headers are trusted. Repeat for multiple proxies.
    #[arg(long = "trusted-proxy", value_name = "IP")]
    pub trusted_proxy: Vec<IpAddr>,

    /// Check for and apply a self-update, then exit.
    #[arg(long)]
    pub update: bool,

    /// Check for an update and report status, then exit (does not apply).
    #[arg(long)]
    pub update_check: bool,

    /// Release channel for updates. Defaults to the channel of this build.
    #[arg(long, value_enum, value_name = "CHANNEL")]
    pub update_channel: Option<UpdateChannel>,

    /// URL of the GitHub releases API endpoint.
    #[arg(long, default_value = DEFAULT_UPDATE_URL)]
    pub update_url: String,

    /// Open the web UI in the default browser after startup.
    #[arg(long)]
    pub open: bool,
}

impl Args {
    pub fn data_dir(&self) -> std::path::PathBuf {
        if let Some(d) = &self.data_dir {
            std::path::PathBuf::from(d)
        } else {
            dirs::data_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join("ferocast")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Args, UpdateChannel, VERSION};
    use clap::Parser;

    #[test]
    fn default_update_url_is_the_github_releases_endpoint() {
        let args = Args::parse_from(["ferocast"]);
        assert_eq!(
            args.update_url,
            "https://api.github.com/repos/loopthread/ferocast/releases"
        );
        assert!(args.update_channel.is_none());
    }

    #[test]
    fn detects_the_update_channel_from_the_build_version() {
        assert_eq!(UpdateChannel::from_version("0.2.0"), UpdateChannel::Stable);
        assert_eq!(
            UpdateChannel::from_version("0.2.0-unstable.20261209.42"),
            UpdateChannel::Unstable
        );
        assert_eq!(
            UpdateChannel::from_version("0.2.0-rc.1"),
            UpdateChannel::Stable
        );
        assert_eq!(
            UpdateChannel::from_version("not-a-version"),
            UpdateChannel::Stable
        );
    }

    #[test]
    fn parses_the_channel_flag() {
        let args = Args::parse_from(["ferocast", "--update-channel", "unstable"]);
        assert_eq!(args.update_channel, Some(UpdateChannel::Unstable));
        assert!(!VERSION.is_empty());
    }
}
