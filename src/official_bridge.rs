// SPDX-License-Identifier: AGPL-3.0-only

//! Bridge to Meta's official Ads MCP server (`https://mcp.facebook.com/ads`).
//!
//! Only tools on [`READ_ALLOWLIST`] are exposed: read-only tools that have no
//! native equivalent in this server. The bridge connects lazily on first use,
//! keeps one session, caches the filtered remote catalog and forwards calls.
//! Headers and the access token are never logged, and transport errors are
//! reported without provider text.

use std::{env, sync::Arc, time::Duration};

use rmcp::{
    RoleClient, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
        JsonObject, Tool,
    },
    service::{RunningService, ServiceError},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use tokio::{sync::Mutex, time::Instant};

use crate::{
    config::AccessToken,
    error::{PublicError, PublicErrorDetails, ToolResponse},
};

pub(crate) const OFFICIAL_MCP_ENV: &str = "META_ADS_OFFICIAL_MCP";
pub(crate) const OFFICIAL_MCP_URL_ENV: &str = "META_ADS_OFFICIAL_MCP_URL";
pub(crate) const DEFAULT_OFFICIAL_MCP_URL: &str = "https://mcp.facebook.com/ads";

/// Phase 1: read-only official tools with no native equivalent.
pub(crate) const READ_ALLOWLIST: [&str; 24] = [
    "ads_get_opportunity_score",
    "ads_get_errors",
    "ads_get_async_result",
    "ads_insights_anomaly_signal",
    "ads_insights_performance_trend",
    "ads_insights_industry_benchmark",
    "ads_insights_performance_vs_peers",
    "ads_insights_auction_ranking_benchmarks",
    "ads_insights_advertiser_context",
    "ads_get_field_context",
    "ads_get_help_article",
    "ads_catalog_list_guidance",
    "ads_catalog_list_dpa_eligible_catalogs",
    "ads_catalog_get_dynamic_ads_health",
    "ads_catalog_event_source_get_health",
    "ads_catalog_event_source_get_recommendations",
    "ads_catalog_event_source_get_catalogs",
    "ads_catalog_list_partner_integrations",
    "ads_catalog_list_video_templates",
    "ads_catalog_list_video_template_assets",
    "ads_experiment_check_eligibility",
    "ads_experiment_lift_get_test",
    "ads_pixel_event_read",
    "ads_pixel_parameter_read",
];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// After a failed connection, wait this long before trying again.
const RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn is_allowlisted(name: &str) -> bool {
    READ_ALLOWLIST.contains(&name)
}

/// Resolve the bridge URL from the environment. `None` disables the bridge.
pub(crate) fn official_url_from_env() -> Result<Option<String>, String> {
    official_url(
        env::var(OFFICIAL_MCP_ENV).ok().as_deref(),
        env::var(OFFICIAL_MCP_URL_ENV).ok().as_deref(),
    )
}

fn official_url(switch: Option<&str>, url: Option<&str>) -> Result<Option<String>, String> {
    let disabled = switch.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        )
    });
    if disabled {
        return Ok(None);
    }
    let Some(url) = url.map(str::trim).filter(|url| !url.is_empty()) else {
        return Ok(Some(DEFAULT_OFFICIAL_MCP_URL.to_owned()));
    };
    let secure = url.starts_with("https://");
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|prefix| url.starts_with(prefix));
    if !(secure || loopback) || url.chars().any(char::is_whitespace) {
        return Err(format!(
            "{OFFICIAL_MCP_URL_ENV} must be an https URL (http only for loopback)"
        ));
    }
    Ok(Some(url.to_owned()))
}

type Client = RunningService<RoleClient, ClientConfig>;

enum State {
    Idle,
    Ready {
        client: Arc<Client>,
        tools: Vec<Tool>,
    },
    Failed {
        at: Instant,
    },
}

#[derive(Clone)]
pub(crate) struct OfficialBridge {
    inner: Arc<Inner>,
}

struct Inner {
    url: String,
    token: Option<AccessToken>,
    state: Mutex<State>,
}

impl std::fmt::Debug for OfficialBridge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OfficialBridge")
            .field("url", &self.inner.url)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
enum BridgeError {
    NoToken,
    Unavailable,
}

impl OfficialBridge {
    pub(crate) fn new(url: String, token: Option<AccessToken>) -> Self {
        Self {
            inner: Arc::new(Inner {
                url,
                token,
                state: Mutex::new(State::Idle),
            }),
        }
    }

    /// The allowlisted remote tools, connecting on first use. Empty when the
    /// official server cannot be reached; the local server keeps working.
    pub(crate) async fn tools(&self) -> Vec<Tool> {
        match self.connected().await {
            Ok((_, tools)) => tools,
            Err(_) => Vec::new(),
        }
    }

    /// Forward one allowlisted call. Results come back as the official server
    /// sent them; bridge failures become a structured tool error.
    pub(crate) async fn call(&self, name: &str, arguments: Option<JsonObject>) -> CallToolResult {
        if !is_allowlisted(name) {
            return error_result(PublicError {
                code: "TOOL_NOT_ALLOWED".to_owned(),
                message: "This official Meta tool is not enabled in this server".to_owned(),
                retryable: false,
                action: Some("Use a local tool or one listed by tools/list".to_owned()),
                details: PublicErrorDetails::default(),
            });
        }
        // Phase 1 tools are read-only, so one retry on a fresh session is safe.
        for attempt in 0..2 {
            let client = match self.connected().await {
                Ok((client, _)) => client,
                Err(BridgeError::NoToken) => return error_result(no_token_error()),
                Err(BridgeError::Unavailable) => return error_result(unavailable_error()),
            };
            let mut params = CallToolRequestParams::new(name.to_owned());
            if let Some(arguments) = arguments.clone() {
                params = params.with_arguments(arguments);
            }
            match tokio::time::timeout(CALL_TIMEOUT, client.peer().call_tool(params)).await {
                Ok(Ok(result)) => return result,
                Ok(Err(ServiceError::McpError(error))) => {
                    tracing::warn!(
                        tool = name,
                        code = error.code.0,
                        "official MCP rejected a call"
                    );
                    return error_result(PublicError {
                        code: "OFFICIAL_MCP_ERROR".to_owned(),
                        message: "The official Meta MCP server rejected the call".to_owned(),
                        retryable: false,
                        action: Some(
                            "Check the arguments against the tool's input schema".to_owned(),
                        ),
                        details: PublicErrorDetails::default(),
                    });
                }
                Ok(Err(error)) => {
                    tracing::warn!(
                        tool = name,
                        attempt,
                        kind = service_error_kind(&error),
                        "official MCP call failed"
                    );
                    self.reset(&client).await;
                }
                Err(_) => {
                    tracing::warn!(tool = name, "official MCP call timed out");
                    return error_result(PublicError {
                        code: "OFFICIAL_MCP_TIMEOUT".to_owned(),
                        message: "The official Meta MCP server did not answer in time".to_owned(),
                        retryable: true,
                        action: Some("Retry later".to_owned()),
                        details: PublicErrorDetails::default(),
                    });
                }
            }
        }
        error_result(unavailable_error())
    }

    async fn connected(&self) -> Result<(Arc<Client>, Vec<Tool>), BridgeError> {
        let mut state = self.inner.state.lock().await;
        match &*state {
            State::Ready { client, tools } if !client.is_closed() => {
                return Ok((Arc::clone(client), tools.clone()));
            }
            State::Failed { at } if at.elapsed() < RETRY_COOLDOWN => {
                return Err(BridgeError::Unavailable);
            }
            _ => {}
        }
        let Some(token) = &self.inner.token else {
            return Err(BridgeError::NoToken);
        };
        match tokio::time::timeout(CONNECT_TIMEOUT, connect(&self.inner.url, token)).await {
            Ok(Ok((client, tools))) => {
                tracing::info!(tools = tools.len(), "official Meta MCP bridge connected");
                let client = Arc::new(client);
                *state = State::Ready {
                    client: Arc::clone(&client),
                    tools: tools.clone(),
                };
                Ok((client, tools))
            }
            Ok(Err(kind)) => {
                tracing::warn!(
                    reason = kind,
                    "official Meta MCP unavailable; its tools are hidden"
                );
                *state = State::Failed { at: Instant::now() };
                Err(BridgeError::Unavailable)
            }
            Err(_) => {
                tracing::warn!("official Meta MCP connection timed out; its tools are hidden");
                *state = State::Failed { at: Instant::now() };
                Err(BridgeError::Unavailable)
            }
        }
    }

    /// Drop a broken session so the next use reconnects.
    async fn reset(&self, broken: &Arc<Client>) {
        let mut state = self.inner.state.lock().await;
        if matches!(&*state, State::Ready { client, .. } if Arc::ptr_eq(client, broken)) {
            *state = State::Idle;
        }
    }
}

async fn connect(url: &str, token: &AccessToken) -> Result<(Client, Vec<Tool>), &'static str> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_owned())
        .auth_header(token.expose().to_owned());
    config.max_json_response_size = MAX_RESPONSE_BYTES;
    let transport = StreamableHttpClientTransport::from_config(config);
    let info = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("armavita-meta-ads-mcp", env!("CARGO_PKG_VERSION")),
    );
    let client = info
        .serve(transport)
        .await
        .map_err(|_| "initialize failed")?;
    let tools = client
        .peer()
        .list_all_tools()
        .await
        .map_err(|error| service_error_kind(&error))?;
    let mut allowed = tools
        .into_iter()
        .filter(|tool| is_allowlisted(&tool.name))
        .collect::<Vec<_>>();
    allowed.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((client, allowed))
}

/// A stable label for logs: never the error text, which may echo headers or
/// provider prose.
fn service_error_kind(error: &ServiceError) -> &'static str {
    match error {
        ServiceError::McpError(_) => "mcp error",
        ServiceError::TransportSend(_) => "transport send failed",
        ServiceError::TransportClosed => "transport closed",
        ServiceError::UnexpectedResponse => "unexpected response",
        ServiceError::Timeout { .. } => "timeout",
        ServiceError::Cancelled { .. } => "cancelled",
        _ => "other",
    }
}

fn no_token_error() -> PublicError {
    PublicError {
        code: "AUTH_REQUIRED".to_owned(),
        message: "No Meta access token is configured for the official MCP bridge".to_owned(),
        retryable: false,
        action: Some("Set META_ACCESS_TOKEN or run --login".to_owned()),
        details: PublicErrorDetails::default(),
    }
}

fn unavailable_error() -> PublicError {
    PublicError {
        code: "OFFICIAL_MCP_UNAVAILABLE".to_owned(),
        message: "The official Meta MCP server is unavailable".to_owned(),
        retryable: true,
        action: Some("Retry in a minute; local tools keep working".to_owned()),
        details: PublicErrorDetails::default(),
    }
}

fn error_result(error: PublicError) -> CallToolResult {
    let body = serde_json::to_value(ToolResponse::<()>::error(error))
        .unwrap_or_else(|_| serde_json::json!({ "status": "error" }));
    CallToolResult::structured_error(body)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use rmcp::model::{CallToolResult, JsonObject};
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        task::JoinHandle,
    };

    use super::{
        DEFAULT_OFFICIAL_MCP_URL, OfficialBridge, READ_ALLOWLIST, is_allowlisted, official_url,
    };
    use crate::config::MetaConfig;

    pub(crate) const FAKE_TOKEN: &str = "fake-official-token-0123456789";
    /// Allowlisted tools the fake server lists, in a deliberately unsorted order.
    pub(crate) const FAKE_ALLOWED: [&str; 3] = [
        "ads_insights_performance_trend",
        "ads_get_opportunity_score",
        "ads_get_errors",
    ];
    /// Tools the fake server lists that must never be exposed.
    pub(crate) const FAKE_BLOCKED: [&str; 3] = [
        "ads_pixel_event_delete",
        "ads_log_ui_interaction",
        "ads_boost_ig_post",
    ];
    const FAKE_SESSION: &str = "fake-session-1";

    /// One HTTP request seen by the fake server.
    #[derive(Clone, Debug)]
    pub(crate) struct Seen {
        pub(crate) http_method: String,
        pub(crate) rpc_method: Option<String>,
        pub(crate) authorization: Option<String>,
        pub(crate) session: Option<String>,
        pub(crate) body: Value,
    }

    /// Minimal Streamable HTTP MCP server on loopback: JSON responses only,
    /// GET (SSE) answered with 405, one request per connection.
    pub(crate) struct FakeOfficial {
        pub(crate) url: String,
        seen: Arc<Mutex<Vec<Seen>>>,
        task: JoinHandle<()>,
    }

    impl FakeOfficial {
        pub(crate) async fn start() -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let url = format!("http://{}/ads", listener.local_addr().unwrap());
            let seen = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&seen);
            let task = tokio::spawn(async move {
                loop {
                    let Ok((socket, _)) = listener.accept().await else {
                        return;
                    };
                    tokio::spawn(serve_one(socket, Arc::clone(&log)));
                }
            });
            Self { url, seen, task }
        }

        pub(crate) fn seen(&self) -> Vec<Seen> {
            self.seen.lock().unwrap().clone()
        }

        pub(crate) fn rpc_methods(&self) -> Vec<String> {
            self.seen()
                .into_iter()
                .filter_map(|request| request.rpc_method)
                .collect()
        }
    }

    impl Drop for FakeOfficial {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn read_request(
        socket: &mut TcpStream,
    ) -> Option<(String, Vec<(String, String)>, Vec<u8>)> {
        let mut request = Vec::with_capacity(2 * 1024);
        let mut buffer = [0_u8; 1024];
        loop {
            let bytes_read = socket.read(&mut buffer).await.ok()?;
            if bytes_read == 0 {
                return None;
            }
            request.extend_from_slice(&buffer[..bytes_read]);
            let Some(headers_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
            else {
                continue;
            };
            let head = String::from_utf8_lossy(&request[..headers_end]).into_owned();
            let mut lines = head.lines();
            let request_line = lines.next()?.to_owned();
            let headers = lines
                .filter_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
                })
                .collect::<Vec<_>>();
            let content_length = headers
                .iter()
                .find(|(name, _)| name == "content-length")
                .and_then(|(_, value)| value.parse::<usize>().ok())
                .unwrap_or_default();
            let body_start = headers_end + 4;
            if request.len() >= body_start + content_length {
                let body = request[body_start..body_start + content_length].to_vec();
                return Some((request_line, headers, body));
            }
        }
    }

    async fn write_response(socket: &mut TcpStream, status: &str, extra: &str, body: &str) {
        let content_type = if body.is_empty() {
            String::new()
        } else {
            "Content-Type: application/json\r\n".to_owned()
        };
        let response = format!(
            "HTTP/1.1 {status}\r\n{content_type}{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = socket.write_all(response.as_bytes()).await;
        let _ = socket.shutdown().await;
    }

    async fn serve_one(mut socket: TcpStream, log: Arc<Mutex<Vec<Seen>>>) {
        let Some((request_line, headers, body)) = read_request(&mut socket).await else {
            return;
        };
        let header = |wanted: &str| {
            headers
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.clone())
        };
        let http_method = request_line
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        let body = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
        let rpc_method = body
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned);
        log.lock().unwrap().push(Seen {
            http_method: http_method.clone(),
            rpc_method: rpc_method.clone(),
            authorization: header("authorization"),
            session: header("mcp-session-id"),
            body: body.clone(),
        });
        match http_method.as_str() {
            "POST" => {}
            "DELETE" => return write_response(&mut socket, "200 OK", "", "").await,
            _ => return write_response(&mut socket, "405 Method Not Allowed", "", "").await,
        }
        let Some(id) = body.get("id").cloned() else {
            return write_response(&mut socket, "202 Accepted", "", "").await;
        };
        let result = match rpc_method.as_deref() {
            Some("initialize") => json!({
                "protocolVersion": "2025-06-18",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "fake-official", "version": "0.0.0" }
            }),
            Some("tools/list") => {
                let tools = FAKE_ALLOWED
                    .iter()
                    .chain(FAKE_BLOCKED.iter())
                    .map(|name| {
                        json!({
                            "name": name,
                            "description": format!("fake {name}"),
                            "inputSchema": { "type": "object" }
                        })
                    })
                    .collect::<Vec<_>>();
                json!({ "tools": tools })
            }
            Some("tools/call") => {
                let params = body.get("params").cloned().unwrap_or(Value::Null);
                json!({
                    "content": [{ "type": "text", "text": "fake official answer" }],
                    "structuredContent": {
                        "echo_name": params.get("name"),
                        "echo_arguments": params.get("arguments"),
                    },
                    "isError": false
                })
            }
            _ => {
                let error = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": "method not found" }
                });
                return write_response(&mut socket, "200 OK", "", &error.to_string()).await;
            }
        };
        let response = json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string();
        let session = format!("Mcp-Session-Id: {FAKE_SESSION}\r\n");
        write_response(&mut socket, "200 OK", &session, &response).await;
    }

    fn token() -> Option<crate::config::AccessToken> {
        MetaConfig::for_test("http://127.0.0.1:9", Some(FAKE_TOKEN)).access_token
    }

    fn error_code(result: &CallToolResult) -> Option<String> {
        assert_eq!(result.is_error, Some(true));
        result
            .structured_content
            .as_ref()?
            .pointer("/error/code")?
            .as_str()
            .map(str::to_owned)
    }

    #[tokio::test]
    async fn lists_only_allowlisted_tools_sorted_with_bearer_auth() {
        let fake = FakeOfficial::start().await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        let names = bridge
            .tools()
            .await
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect::<Vec<_>>();
        let mut expected = FAKE_ALLOWED.map(str::to_owned).to_vec();
        expected.sort();
        assert_eq!(names, expected);

        // The catalog is cached: a second listing sends nothing new.
        let before = fake.seen().len();
        assert_eq!(bridge.tools().await.len(), FAKE_ALLOWED.len());
        assert_eq!(fake.seen().len(), before);

        let methods = fake.rpc_methods();
        assert_eq!(
            methods.first().map(String::as_str),
            Some("initialize"),
            "{methods:?}"
        );
        assert!(
            methods
                .iter()
                .any(|method| method == "notifications/initialized")
        );
        assert!(methods.iter().any(|method| method == "tools/list"));
        let expected_auth = format!("Bearer {FAKE_TOKEN}");
        for request in fake.seen() {
            assert_eq!(
                request.authorization.as_deref(),
                Some(expected_auth.as_str()),
                "{} {:?} must carry the bearer token",
                request.http_method,
                request.rpc_method
            );
        }
        // Every request after initialize reuses the session.
        for request in fake
            .seen()
            .into_iter()
            .filter(|request| request.rpc_method.as_deref() != Some("initialize"))
            .filter(|request| request.http_method == "POST")
        {
            assert_eq!(request.session.as_deref(), Some(FAKE_SESSION));
        }
    }

    #[tokio::test]
    async fn forwards_an_allowlisted_call_and_returns_the_result_as_sent() {
        let fake = FakeOfficial::start().await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());
        let arguments = json!({ "ad_account_id": "act_123", "limit": 5 })
            .as_object()
            .cloned()
            .unwrap();

        let result = bridge
            .call("ads_get_opportunity_score", Some(arguments.clone()))
            .await;

        assert_ne!(result.is_error, Some(true));
        assert_eq!(
            result.structured_content,
            Some(json!({
                "echo_name": "ads_get_opportunity_score",
                "echo_arguments": arguments.clone(),
            }))
        );
        let text = serde_json::to_value(&result.content).unwrap();
        assert_eq!(text[0]["text"], json!("fake official answer"));

        let calls = fake
            .seen()
            .into_iter()
            .filter(|request| request.rpc_method.as_deref() == Some("tools/call"))
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].body.pointer("/params/name"),
            Some(&json!("ads_get_opportunity_score"))
        );
        assert_eq!(
            calls[0].body.pointer("/params/arguments"),
            Some(&Value::Object(arguments))
        );
        let expected_auth = format!("Bearer {FAKE_TOKEN}");
        assert_eq!(
            calls[0].authorization.as_deref(),
            Some(expected_auth.as_str())
        );

        // A call without arguments is forwarded too, on the same session.
        let empty = bridge.call("ads_get_errors", None::<JsonObject>).await;
        assert_ne!(empty.is_error, Some(true));
        assert_eq!(
            fake.rpc_methods()
                .iter()
                .filter(|method| *method == "initialize")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn unreachable_server_hides_tools_and_reports_unavailable() {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/ads", probe.local_addr().unwrap());
        drop(probe);
        let bridge = OfficialBridge::new(url, token());

        assert!(bridge.tools().await.is_empty());
        let result = bridge.call("ads_get_opportunity_score", None).await;
        assert_eq!(
            error_code(&result).as_deref(),
            Some("OFFICIAL_MCP_UNAVAILABLE")
        );
        assert!(!serde_json::to_string(&result).unwrap().contains(FAKE_TOKEN));
    }

    #[tokio::test]
    async fn refuses_tools_outside_the_allowlist_without_contacting_the_server() {
        let fake = FakeOfficial::start().await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        for name in FAKE_BLOCKED {
            let result = bridge.call(name, None).await;
            assert_eq!(
                error_code(&result).as_deref(),
                Some("TOOL_NOT_ALLOWED"),
                "{name}"
            );
        }
        assert!(fake.seen().is_empty(), "{:?}", fake.seen());
    }

    #[tokio::test]
    async fn missing_token_requires_auth_without_contacting_the_server() {
        let fake = FakeOfficial::start().await;
        let bridge = OfficialBridge::new(fake.url.clone(), None);

        assert!(bridge.tools().await.is_empty());
        let result = bridge.call("ads_get_opportunity_score", None).await;
        assert_eq!(error_code(&result).as_deref(), Some("AUTH_REQUIRED"));
        assert!(fake.seen().is_empty(), "{:?}", fake.seen());
    }

    #[test]
    fn url_switch_defaults_and_validation() {
        assert_eq!(
            official_url(None, None),
            Ok(Some(DEFAULT_OFFICIAL_MCP_URL.to_owned()))
        );
        assert_eq!(official_url(Some(" OFF "), Some("https://x")), Ok(None));
        assert_eq!(
            official_url(Some("on"), Some(" https://example.test/mcp ")),
            Ok(Some("https://example.test/mcp".to_owned()))
        );
        assert_eq!(
            official_url(None, Some("http://127.0.0.1:9/mcp")),
            Ok(Some("http://127.0.0.1:9/mcp".to_owned()))
        );
        assert!(official_url(None, Some("http://example.test/mcp")).is_err());
    }

    #[test]
    fn allowlist_is_read_only_phase_one() {
        assert_eq!(READ_ALLOWLIST.len(), 24);
        assert!(is_allowlisted("ads_get_opportunity_score"));
        for blocked in [
            "ads_pixel_event_delete",
            "ads_boost_ig_post",
            "ads_log_ui_interaction",
            "offer_report",
            "list_campaigns",
        ] {
            assert!(!is_allowlisted(blocked), "{blocked}");
        }
    }
}
