// Test helpers outside #[test] functions unwrap freely; failures should fail the test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{fs, path::Path, process::Stdio};

use rmcp::{
    ClientHandler, ServiceExt,
    model::{
        CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion,
        RequestMetaObject, ResultType,
    },
    transport::{ConfigureCommandExt, TokioChildProcess},
};

fn transport(empty_home: &Path) -> TokioChildProcess {
    TokioChildProcess::new(
        tokio::process::Command::new(env!("CARGO_BIN_EXE_armavita-meta-ads-mcp")).configure(
            |command| {
                command
                    .arg("--transport=stdio")
                    .current_dir(empty_home)
                    .env_clear()
                    .env("HOME", empty_home)
                    .env("XDG_CONFIG_HOME", empty_home)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
            },
        ),
    )
    .unwrap()
}

#[test]
fn invalid_cli_arguments_are_not_echoed_into_diagnostics() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_armavita-meta-ads-mcp"))
        .env_clear()
        .arg("--access-token=synthetic-sensitive-value")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("unknown argument"));
    assert!(!diagnostics.contains("synthetic-sensitive-value"));
}

/// Today's UTC date as `YYYY-MM-DD` (same algorithm as the server's log).
fn today_utc() -> String {
    let days = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            / 86_400,
    )
    .unwrap();
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[test]
fn usage_report_reads_the_configured_log_and_suggests_toolsets() {
    let dir = std::env::temp_dir().join(format!("armavita-usage-cli-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let log = dir.join("usage.jsonl");
    // Only today's line is in the window: a future day and an old day are not.
    let today = today_utc();
    fs::write(
        &log,
        format!(
            "{{\"day\":\"{today}\",\"tool\":\"list_campaigns\",\"toolset\":\"core\",\"ok\":true}}\n\
             {{\"day\":\"2999-01-01\",\"tool\":\"list_ads\",\"toolset\":\"core\",\"ok\":true}}\n\
             not json\n\
             {{\"day\":\"1999-01-01\",\"tool\":\"list_insights\",\"toolset\":\"insights\",\"ok\":true}}\n"
        ),
    )
    .unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_armavita-meta-ads-mcp"))
        .env_clear()
        .env("META_ADS_USAGE_LOG", &log)
        .args(["--usage-report", "--days", "7"])
        .output()
        .unwrap();
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{report}");
    assert!(report.contains("Total calls: 1 (0 failed)"), "{report}");
    assert!(report.contains("list_campaigns (core)"), "{report}");
    assert!(!report.contains("list_ads"), "{report}");
    assert!(
        report.contains("Toolsets with no use: insights,"),
        "{report}"
    );
    assert!(
        report.contains("Suggestion: META_ADS_TOOLSETS=core\n"),
        "{report}"
    );

    let disabled = std::process::Command::new(env!("CARGO_BIN_EXE_armavita-meta-ads-mcp"))
        .env_clear()
        .env("META_ADS_USAGE_LOG", "off")
        .arg("--usage-report")
        .output()
        .unwrap();
    assert!(!disabled.status.success());

    let bad_days = std::process::Command::new(env!("CARGO_BIN_EXE_armavita-meta-ads-mcp"))
        .env_clear()
        .env("META_ADS_USAGE_LOG", &log)
        .args(["--usage-report", "--days=0"])
        .output()
        .unwrap();
    assert!(!bad_days.status.success());
    let _ = fs::remove_dir_all(dir);
}

#[derive(Clone)]
struct CurrentClient;

impl ClientHandler for CurrentClient {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::default();
        info.protocol_version = ProtocolVersion::V_2026_07_28;
        info
    }
}

#[tokio::test]
async fn binary_negotiates_lists_tools_and_returns_structured_errors() {
    let empty_home = std::env::temp_dir().join(format!(
        "armavita-meta-ads-mcp-current-stdio-{}",
        std::process::id()
    ));
    fs::create_dir_all(&empty_home).unwrap();
    let client = ().serve(transport(&empty_home)).await.unwrap();

    let tools = client.list_all_tools().await.unwrap();
    let names = tools
        .iter()
        .map(|tool| tool.name.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 136);
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
    for required in [
        "apply_mutation_plan",
        "boost_instagram_post",
        "build_mutation_plan",
        "create_ad",
        "create_ad_creative",
        "create_ad_set",
        "grant_branded_content_ad_permission",
        "revoke_branded_content_ad_permission",
        "create_reach_frequency_prediction",
        "create_threads_account",
        "discard_mutation_plan",
        "get_mutation_plan",
        "upload_ad_image_asset",
        "upload_ad_video_asset",
        "batch_products",
        "upsert_product",
        "send_capi_events",
        "read_dataset_quality",
    ] {
        assert!(names.contains(&required));
    }
    assert!(names.iter().all(|name| !name.contains("whatsapp")));

    let result = client
        .call_tool(CallToolRequestParams::new("list_ad_accounts"))
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    let structured = result.structured_content.unwrap();
    assert_eq!(structured["status"], "error");
    assert_eq!(structured["error"]["code"], "AUTH_REQUIRED");

    client.cancel().await.unwrap();
    fs::remove_dir_all(empty_home).unwrap();
}

#[tokio::test]
async fn binary_supports_current_discovery_and_result_shape() {
    let empty_home = std::env::temp_dir().join(format!(
        "armavita-meta-ads-mcp-discovery-stdio-{}",
        std::process::id()
    ));
    fs::create_dir_all(&empty_home).unwrap();
    let client = CurrentClient.serve(transport(&empty_home)).await.unwrap();
    let mut metadata = RequestMetaObject::new();
    metadata.set_protocol_version(ProtocolVersion::V_2026_07_28);
    metadata.set_client_info(Implementation::new("contract-test", "0.1.0"));
    metadata.set_client_capabilities(ClientCapabilities::default());
    let discovery = client.discover(metadata).await.unwrap();
    let server_info = discovery.server_info().unwrap();
    assert_eq!(server_info.name, "armavita-meta-ads-mcp");

    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 136);

    let result = client
        .call_tool(CallToolRequestParams::new("list_ad_accounts"))
        .await
        .unwrap();
    // rmcp omits resultType for sessions opened with `initialize`; when present it
    // must say the result is complete.
    assert!(
        result
            .result_type
            .as_ref()
            .is_none_or(|kind| *kind == ResultType::COMPLETE)
    );
    assert_eq!(result.is_error, Some(true));

    client.cancel().await.unwrap();
    fs::remove_dir_all(empty_home).unwrap();
}
