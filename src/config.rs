use std::net::IpAddr;

use clap::Parser;

/// Source of truth for release information used by both the CLI and the web UI.
pub const DEFAULT_UPDATE_URL: &str = "https://api.github.com/repos/loopthread/ferocast/releases";

#[derive(Parser, Debug, Clone)]
#[command(name = "ferocast", version)]
pub struct Args {
    #[arg(long, default_value = "0.0.0.0")]
    pub host: String,

    #[arg(long, default_value = "8090")]
    pub port: u16,

    #[arg(long)]
    pub data_dir: Option<String>,

    /// Address of a reverse proxy whose X-Forwarded-For header is trusted for
    /// rate limiting. Repeat for multiple proxies.
    #[arg(long = "trusted-proxy", value_name = "IP")]
    pub trusted_proxy: Vec<IpAddr>,

    /// Check for and apply a self-update, then exit.
    #[arg(long)]
    pub update: bool,

    /// Check for an update and report status, then exit (does not apply).
    #[arg(long)]
    pub update_check: bool,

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
    use super::Args;
    use clap::Parser;

    #[test]
    fn default_update_url_is_the_github_releases_endpoint() {
        let args = Args::parse_from(["ferocast"]);
        assert_eq!(
            args.update_url,
            "https://api.github.com/repos/loopthread/ferocast/releases"
        );
    }
}
