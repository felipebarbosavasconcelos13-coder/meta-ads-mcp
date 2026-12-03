use std::process::ExitCode;

use armavita_meta_ads_mcp::{
    DEFAULT_REPORT_DAYS, MAX_REPORT_DAYS, MetaAdsServer, MetaConfig, login, usage_report,
};
use rmcp::{ServiceExt, transport::stdio};
use tracing_subscriber::{
    filter::{LevelFilter, Targets},
    prelude::*,
};

fn tracing_filter() -> Targets {
    // rmcp logs remote notifications at INFO and client-side transport/parse
    // errors at WARN/ERROR with raw remote headers or body previews (up to 256
    // bytes). Silence the client-only modules completely while keeping local
    // stdio server warnings/errors at WARN and everything else at INFO.
    Targets::new()
        .with_default(LevelFilter::INFO)
        .with_target("rmcp", LevelFilter::WARN)
        .with_target("rmcp::service::client", LevelFilter::OFF)
        .with_target("rmcp::transport::worker", LevelFilter::OFF)
        .with_target("rmcp::transport::streamable_http_client", LevelFilter::OFF)
        .with_target("rmcp::transport::common::reqwest", LevelFilter::OFF)
        .with_target("rmcp::transport::common::client_side_sse", LevelFilter::OFF)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_target(false)
                .with_writer(std::io::stderr),
        )
        .with(tracing_filter())
        .init();

    match run().await {
        Ok(code) => code,
        Err(error) => {
            tracing::error!(%error, "server stopped");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut login_requested = false;
    let mut app_id = None;
    let mut usage_report_requested = false;
    let mut report_days = None;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--version" | "-V" => {
                println!("armavita-meta-ads-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(ExitCode::SUCCESS);
            }
            "--help" | "-h" => {
                print_help();
                return Ok(ExitCode::SUCCESS);
            }
            "--login" => login_requested = true,
            "--usage-report" => usage_report_requested = true,
            "--days" => {
                report_days = Some(parse_days(&args.next().ok_or("--days requires a value")?)?);
            }
            value if value.starts_with("--days=") => {
                report_days = Some(parse_days(value.trim_start_matches("--days="))?);
            }
            "--app-id" => {
                app_id = Some(args.next().ok_or("--app-id requires a value")?);
            }
            value if value.starts_with("--app-id=") => {
                app_id = Some(value.trim_start_matches("--app-id=").to_owned());
            }
            "--transport" => {
                let transport = args.next().ok_or("--transport requires a value")?;
                if transport != "stdio" {
                    return Err("this OSS build supports local stdio only".into());
                }
            }
            value if value.starts_with("--transport=") => {
                if value.trim_start_matches("--transport=") != "stdio" {
                    return Err("this OSS build supports local stdio only".into());
                }
            }
            _ => return Err("unknown argument; use --help for supported options".into()),
        }
    }

    if usage_report_requested {
        if login_requested || app_id.is_some() {
            return Err("--usage-report cannot be combined with --login".into());
        }
        let report = usage_report(report_days.unwrap_or(DEFAULT_REPORT_DAYS))?;
        print!("{report}");
        return Ok(ExitCode::SUCCESS);
    }
    if report_days.is_some() {
        return Err("--days is only valid with --usage-report".into());
    }

    if login_requested {
        let outcome = login(app_id.as_deref()).await?;
        println!(
            "Meta authentication complete (long-lived token: {}).",
            outcome.used_long_lived_token
        );
        return Ok(ExitCode::SUCCESS);
    }
    if app_id.is_some() {
        return Err("--app-id is only valid with --login".into());
    }

    let config = MetaConfig::from_env()?;
    let server = MetaAdsServer::new(config)?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(ExitCode::SUCCESS)
}

fn parse_days(raw: &str) -> Result<u32, String> {
    raw.trim()
        .parse::<u32>()
        .ok()
        .filter(|days| (1..=MAX_REPORT_DAYS).contains(days))
        .ok_or_else(|| format!("--days must be a whole number from 1 to {MAX_REPORT_DAYS}"))
}

fn print_help() {
    println!(
        "armavita-meta-ads-mcp {}\n\nUSAGE:\n    armavita-meta-ads-mcp [--transport=stdio]\n    armavita-meta-ads-mcp --login [--app-id ID]\n    armavita-meta-ads-mcp --usage-report [--days N]\n\nOPTIONS:\n    --transport stdio   Run the local MCP server (default)\n    --login             Complete Meta OAuth and cache the token locally\n    --app-id ID         Override META_APP_ID during login\n    --usage-report      Summarize local tool usage and suggest META_ADS_TOOLSETS\n    --days N            Days covered by --usage-report (default 30)\n    -h, --help          Print help\n    -V, --version       Print version\n\nENVIRONMENT:\n    META_ADS_OFFICIAL_MCP=off   Disable the read-only bridge to Meta's official MCP\n    META_ADS_OFFICIAL_MCP_URL   Official MCP endpoint (https; http only for loopback)\n    META_ADS_TOOLSETS           Tool groups to expose; a list without official disables the bridge\n    META_ADS_USAGE_LOG          Local usage log file (absolute path) or off; stores only day, tool, toolset, ok",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::Level;
    use tracing_subscriber::prelude::*;

    use super::tracing_filter;

    #[derive(Clone, Default)]
    struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if let Ok(mut out) = self.0.lock() {
                out.extend_from_slice(buf);
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriter {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[test]
    fn tracing_filter_silences_rmcp_client_modules_and_info_while_keeping_server_warn() {
        let filter = tracing_filter();
        assert!(!filter.would_enable("rmcp", &Level::INFO));
        assert!(!filter.would_enable("rmcp::service", &Level::INFO));
        assert!(filter.would_enable("rmcp", &Level::WARN));
        assert!(filter.would_enable("rmcp::service", &Level::WARN));
        assert!(filter.would_enable("rmcp::service::server", &Level::WARN));
        assert!(filter.would_enable("rmcp::service", &Level::ERROR));

        for client_target in [
            "rmcp::service::client",
            "rmcp::transport::worker",
            "rmcp::transport::streamable_http_client",
            "rmcp::transport::common::reqwest",
            "rmcp::transport::common::reqwest::streamable_http_client",
            "rmcp::transport::common::client_side_sse",
        ] {
            assert!(
                !filter.would_enable(client_target, &Level::ERROR),
                "{client_target} must be OFF even at ERROR"
            );
            assert!(
                !filter.would_enable(client_target, &Level::WARN),
                "{client_target} must be OFF at WARN"
            );
        }

        assert!(filter.would_enable("armavita_meta_ads_mcp", &Level::INFO));
        assert!(filter.would_enable("armavita_meta_ads_mcp::official_bridge", &Level::INFO));
        assert!(filter.would_enable("armavita_meta_ads_mcp", &Level::WARN));
        assert!(!filter.would_enable("armavita_meta_ads_mcp", &Level::DEBUG));
        assert!(filter.would_enable("other_crate", &Level::INFO));
        assert!(!filter.would_enable("other_crate", &Level::DEBUG));
    }

    #[test]
    fn tracing_pipeline_drops_rmcp_client_errors_and_keeps_stable_bridge_labels() {
        let captured = CaptureWriter::default();
        let subscriber = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_target(false)
                    .with_writer(captured.clone()),
            )
            .with(tracing_filter());

        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(
                target: "rmcp::transport::worker",
                "worker quit with fatal: SECRET_PROVIDER_BODY"
            );
            tracing::warn!(
                target: "rmcp::service::client",
                "Received unexpected message SECRET_PROVIDER_BODY"
            );
            tracing::error!(
                target: "rmcp::transport::common::reqwest::streamable_http_client",
                "unexpected content type: SECRET_PROVIDER_BODY"
            );
            tracing::warn!(
                target: "armavita_meta_ads_mcp::official_bridge",
                reason = "initialize failed",
                "official Meta MCP unavailable; its tools are hidden"
            );
        });

        let output = captured
            .0
            .lock()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        assert!(!output.contains("SECRET_PROVIDER_BODY"), "{output}");
        assert!(output.contains("initialize failed"), "{output}");
    }
}
