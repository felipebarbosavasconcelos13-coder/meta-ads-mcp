// SPDX-License-Identifier: AGPL-3.0-only

//! Bridge to Meta's official Ads MCP server (`https://mcp.facebook.com/ads`).
//!
//! Only tools on [`READ_ALLOWLIST`] are exposed: read-only tools that have no
//! native equivalent in this server. The bridge connects on first use, keeps
//! one session, caches the filtered remote catalog and forwards calls. It
//! never logs headers or the token, keeps no HTTP error bodies, and reports
//! failures without provider text.

use std::{
    env,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rmcp::{
    RoleClient, RoleServer, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
        JsonObject, Tool,
    },
    service::{Peer, RunningService, ServiceError},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use tokio::time::Instant;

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
/// After a failed connection, listings wait this long before trying again.
const RETRY_COOLDOWN: Duration = Duration::from_secs(60);
/// Background reconnect attempts after an incomplete listing stop after ~30 minutes.
const BACKGROUND_RETRY_WINDOW: Duration = Duration::from_secs(30 * 60);
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn is_read_allowlisted(name: &str) -> bool {
    READ_ALLOWLIST.contains(&name)
}

/// Tools currently exposed by the bridge. Phase 1 is read-only; when phase 2
/// writes are added behind `META_ADS_OFFICIAL_WRITES=on`, this list will grow
/// while [`READ_ALLOWLIST`] stays strictly read-only.
pub(crate) fn is_allowlisted(name: &str) -> bool {
    is_read_allowlisted(name)
}

/// Only read-only tools on [`READ_ALLOWLIST`] may be sent twice after a
/// transport failure. Phase 2 write tools must NEVER be allowed to retry: a
/// dropped connection can happen after Meta has already applied a mutation.
fn retry_is_safe(name: &str) -> bool {
    is_read_allowlisted(name)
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
    if !url_is_safe(url) {
        return Err(format!(
            "{OFFICIAL_MCP_URL_ENV} must be an https URL without credentials (http only for localhost, 127.0.0.1 or [::1])"
        ));
    }
    Ok(Some(url.to_owned()))
}

/// The token travels in clear over http, so http is allowed only for an exact
/// loopback host, and no URL may carry credentials.
fn url_is_safe(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    match url.scheme() {
        "https" => true,
        "http" => matches!(host, "localhost" | "127.0.0.1" | "[::1]"),
        _ => false,
    }
}

type Client = RunningService<RoleClient, ClientConfig>;

enum State {
    /// Never tried to connect yet; only this initial listing waits on the handshake.
    Idle,
    Ready {
        client: Arc<Client>,
        tools: Vec<Tool>,
    },
    /// A previously active session broke and was dropped; listings answer at
    /// once and reconnect in the background instead of blocking like `Idle`.
    Broken,
    Failed {
        at: Instant,
    },
}

struct BridgeState {
    connection: State,
    /// Last MCP server peer seen during a `tools/list` request.
    listing_peer: Option<Peer<RoleServer>>,
    /// Set when a `tools/list` returned empty due to bridge failure or a broken
    /// session; cleared on any transition to `Ready` with a list-changed notice.
    listing_incomplete: bool,
}

#[derive(Clone)]
pub(crate) struct OfficialBridge {
    inner: Arc<Inner>,
}

struct Inner {
    url: String,
    token: Option<AccessToken>,
    /// Held only briefly; never across network I/O.
    state: std::sync::Mutex<BridgeState>,
    /// Serializes connection attempts so only one handshake runs at a time.
    connecting: tokio::sync::Mutex<()>,
    /// Ensures at most one background reconnect loop runs at a time.
    reconnecting: AtomicBool,
    /// Wakes the background reconnect loop when the bridge state changes.
    state_changed: tokio::sync::Notify,
    connect_timeout: Duration,
    retry_cooldown: Duration,
    background_retry_window: Duration,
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

/// What the cached state says without touching the network.
#[cfg(test)]
enum Snapshot {
    Ready,
    NeverTried,
    CoolingDown,
    RetryDue,
}

impl OfficialBridge {
    pub(crate) fn new(url: String, token: Option<AccessToken>) -> Self {
        Self::with_timings(
            url,
            token,
            CONNECT_TIMEOUT,
            RETRY_COOLDOWN,
            BACKGROUND_RETRY_WINDOW,
        )
    }

    pub(crate) fn with_timings(
        url: String,
        token: Option<AccessToken>,
        connect_timeout: Duration,
        retry_cooldown: Duration,
        background_retry_window: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                url,
                token,
                state: std::sync::Mutex::new(BridgeState {
                    connection: State::Idle,
                    listing_peer: None,
                    listing_incomplete: false,
                }),
                connecting: tokio::sync::Mutex::new(()),
                reconnecting: AtomicBool::new(false),
                state_changed: tokio::sync::Notify::new(),
                connect_timeout,
                retry_cooldown,
                background_retry_window,
            }),
        }
    }

    /// The allowlisted remote tools, connecting if needed. Empty when the
    /// official server cannot be reached; the local server keeps working.
    #[cfg(test)]
    pub(crate) async fn tools(&self) -> Vec<Tool> {
        match self.connected(false).await {
            Ok((_, tools)) => tools,
            Err(_) => Vec::new(),
        }
    }

    /// Tools for a `tools/list` answer. Only the very first listing waits for
    /// the handshake; after a failure or a dropped session the listing returns
    /// at once and a single background reconnect loop notifies the client when
    /// the tools come back.
    pub(crate) async fn tools_for_listing(&self, peer: Peer<RoleServer>) -> Vec<Tool> {
        {
            let mut state = lock(&self.inner.state);
            state.listing_peer = Some(peer);
            match &state.connection {
                State::Ready { client, tools } if session_alive(client) => {
                    let tools = tools.clone();
                    state.listing_incomplete = false;
                    return tools;
                }
                State::Idle => {}
                State::Failed { .. } | State::Broken | State::Ready { .. } => {
                    let wake_existing =
                        matches!(&state.connection, State::Broken | State::Ready { .. });
                    state.listing_incomplete = true;
                    let start_loop = self.inner.token.is_some()
                        && self
                            .inner
                            .reconnecting
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok();
                    drop(state);
                    if start_loop {
                        self.spawn_reconnect_loop();
                    } else if wake_existing {
                        self.inner.state_changed.notify_waiters();
                    }
                    return Vec::new();
                }
            }
        }
        match self.connected(false).await {
            Ok((_, tools)) => tools,
            Err(BridgeError::NoToken) => Vec::new(),
            Err(BridgeError::Unavailable) => {
                let start_loop = {
                    let mut state = lock(&self.inner.state);
                    if let State::Ready { client, tools } = &state.connection
                        && session_alive(client)
                    {
                        let tools = tools.clone();
                        state.listing_incomplete = false;
                        return tools;
                    }
                    state.listing_incomplete = true;
                    self.inner
                        .reconnecting
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                };
                if start_loop {
                    self.spawn_reconnect_loop();
                }
                Vec::new()
            }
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
        let attempts = if retry_is_safe(name) { 2 } else { 1 };
        for attempt in 0..attempts {
            // An explicit call may reconnect at once, without the listing cooldown.
            let client = match self.connected(true).await {
                Ok((client, _)) => client,
                Err(BridgeError::NoToken) => return error_result(no_token_error()),
                Err(BridgeError::Unavailable) => return error_result(unavailable_error()),
            };
            let mut params = CallToolRequestParams::new(name.to_owned());
            if let Some(arguments) = arguments.clone() {
                params = params.with_arguments(arguments);
            }
            let outcome = tokio::time::timeout(CALL_TIMEOUT, client.peer().call_tool(params)).await;
            let error = match outcome {
                Ok(Ok(result)) => return result,
                Ok(Err(error)) => error,
                Err(_) => {
                    tracing::warn!(tool = name, "official MCP call timed out");
                    self.reset(&client);
                    return error_result(PublicError {
                        code: "OFFICIAL_MCP_TIMEOUT".to_owned(),
                        message: "The official Meta MCP server did not answer in time".to_owned(),
                        retryable: true,
                        action: Some("Retry later".to_owned()),
                        details: PublicErrorDetails::default(),
                    });
                }
            };
            tracing::warn!(
                tool = name,
                attempt,
                kind = service_error_kind(&error),
                "official MCP call failed"
            );
            if let ServiceError::McpError(error) = &error {
                return error_result(PublicError {
                    code: "OFFICIAL_MCP_ERROR".to_owned(),
                    message: format!(
                        "The official Meta MCP server rejected the call (JSON-RPC code {})",
                        error.code.0
                    ),
                    retryable: false,
                    action: Some("Check the arguments against the tool's input schema".to_owned()),
                    details: PublicErrorDetails::default(),
                });
            }
            if error.auth_challenge().is_some() || error.is_authorization_required() {
                self.reset(&client);
                return error_result(PublicError {
                    code: "AUTH_REQUIRED".to_owned(),
                    message: "The official Meta MCP server rejected the access token".to_owned(),
                    retryable: false,
                    action: Some(
                        "Renew META_ACCESS_TOKEN; it needs the ads_mcp_management scope".to_owned(),
                    ),
                    details: PublicErrorDetails::default(),
                });
            }
            match error {
                // The session broke: drop it and, for reads, try once more.
                ServiceError::TransportSend(_) | ServiceError::TransportClosed => {
                    self.reset(&client);
                }
                ServiceError::UnexpectedResponse => {
                    return error_result(PublicError {
                        code: "OFFICIAL_MCP_UNSUPPORTED_RESPONSE".to_owned(),
                        message: "The official Meta MCP server answered in a form this bridge does not support".to_owned(),
                        retryable: false,
                        action: None,
                        details: PublicErrorDetails::default(),
                    });
                }
                _ => return error_result(unavailable_error()),
            }
        }
        error_result(unavailable_error())
    }

    #[cfg(test)]
    pub(crate) fn is_reconnecting(&self) -> bool {
        self.inner.reconnecting.load(Ordering::Acquire)
    }

    #[cfg(test)]
    fn snapshot(&self) -> Snapshot {
        let state = lock(&self.inner.state);
        match &state.connection {
            State::Ready { client, .. } if session_alive(client) => Snapshot::Ready,
            State::Failed { at } if at.elapsed() < self.inner.retry_cooldown => {
                Snapshot::CoolingDown
            }
            State::Idle => Snapshot::NeverTried,
            State::Broken | State::Failed { .. } | State::Ready { .. } => Snapshot::RetryDue,
        }
    }

    async fn connected(
        &self,
        ignore_cooldown: bool,
    ) -> Result<(Arc<Client>, Vec<Tool>), BridgeError> {
        let Some(token) = &self.inner.token else {
            return Err(BridgeError::NoToken);
        };
        // Record when this caller started waiting for the connection gate so
        // concurrent callers queued behind a fresh failure fail immediately
        // instead of stacking another full connect timeout each.
        let requested_at = Instant::now();
        let gate = self.inner.connecting.lock().await;
        // Another task may have connected or failed while this one waited.
        {
            let state = lock(&self.inner.state);
            match &state.connection {
                State::Ready { client, tools } if session_alive(client) => {
                    return Ok((Arc::clone(client), tools.clone()));
                }
                State::Failed { at } if *at >= requested_at => {
                    return Err(BridgeError::Unavailable);
                }
                State::Failed { at }
                    if !ignore_cooldown && at.elapsed() < self.inner.retry_cooldown =>
                {
                    return Err(BridgeError::Unavailable);
                }
                _ => {}
            }
        }
        let outcome =
            tokio::time::timeout(self.inner.connect_timeout, connect(&self.inner.url, token)).await;
        let (result, notify_peer) = {
            let mut state = lock(&self.inner.state);
            match outcome {
                Ok(Ok((client, tools))) => {
                    if tools.is_empty() {
                        tracing::warn!("official Meta MCP lists none of the allowlisted tools");
                    } else {
                        tracing::info!(tools = tools.len(), "official Meta MCP bridge connected");
                    }
                    let client = Arc::new(client);
                    state.connection = State::Ready {
                        client: Arc::clone(&client),
                        tools: tools.clone(),
                    };
                    let peer = if state.listing_incomplete {
                        state.listing_incomplete = false;
                        state.listing_peer.clone()
                    } else {
                        None
                    };
                    (Ok((client, tools)), peer)
                }
                Ok(Err(kind)) => {
                    tracing::warn!(
                        reason = kind,
                        "official Meta MCP unavailable; its tools are hidden"
                    );
                    state.connection = State::Failed { at: Instant::now() };
                    (Err(BridgeError::Unavailable), None)
                }
                Err(_) => {
                    tracing::warn!("official Meta MCP connection timed out; its tools are hidden");
                    state.connection = State::Failed { at: Instant::now() };
                    (Err(BridgeError::Unavailable), None)
                }
            }
        };
        drop(gate);
        if result.is_ok() {
            self.inner.state_changed.notify_waiters();
        }
        if let Some(peer) = notify_peer {
            tokio::spawn(async move {
                if peer.notify_tool_list_changed().await.is_err() {
                    tracing::warn!("could not announce the official MCP tools to the client");
                }
            });
        }
        result
    }

    fn spawn_reconnect_loop(&self) {
        enum NextStep {
            TryNow,
            SleepUntil(Instant),
            Stop,
        }

        let bridge = self.clone();
        tokio::spawn(async move {
            let mut guard = ReconnectGuard::new(&bridge.inner.reconnecting);
            let deadline = Instant::now() + bridge.inner.background_retry_window;
            let mut attempted = false;
            loop {
                let notified = bridge.inner.state_changed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();

                let step = {
                    let state = lock(&bridge.inner.state);
                    let peer_closed = state
                        .listing_peer
                        .as_ref()
                        .is_some_and(Peer::is_transport_closed);
                    let ready = matches!(
                        &state.connection,
                        State::Ready { client, .. } if session_alive(client)
                    );
                    if ready || peer_closed || !state.listing_incomplete {
                        guard.release_locked(&state);
                        NextStep::Stop
                    } else if let State::Failed { at } = &state.connection {
                        let retry_at = *at + bridge.inner.retry_cooldown;
                        let now = Instant::now();
                        if retry_at > now {
                            if retry_at > deadline {
                                guard.release_locked(&state);
                                NextStep::Stop
                            } else {
                                NextStep::SleepUntil(retry_at)
                            }
                        } else if attempted && now > deadline {
                            guard.release_locked(&state);
                            NextStep::Stop
                        } else {
                            NextStep::TryNow
                        }
                    } else if attempted && Instant::now() > deadline {
                        guard.release_locked(&state);
                        NextStep::Stop
                    } else {
                        NextStep::TryNow
                    }
                };

                match step {
                    NextStep::Stop => return,
                    NextStep::SleepUntil(retry_at) => {
                        let _ = tokio::time::timeout_at(retry_at, notified).await;
                    }
                    NextStep::TryNow => {
                        attempted = true;
                        if matches!(bridge.connected(false).await, Err(BridgeError::NoToken)) {
                            let state = lock(&bridge.inner.state);
                            guard.release_locked(&state);
                            return;
                        }
                    }
                }
            }
        });
    }

    /// Drop a broken session so the next use reconnects without blocking listings.
    fn reset(&self, broken: &Arc<Client>) {
        let mut state = lock(&self.inner.state);
        if matches!(&state.connection, State::Ready { client, .. } if Arc::ptr_eq(client, broken)) {
            state.connection = State::Broken;
        }
    }
}

struct ReconnectGuard<'a> {
    flag: &'a AtomicBool,
    armed: bool,
}

impl<'a> ReconnectGuard<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        Self { flag, armed: true }
    }

    /// Release the flag while holding `Inner::state` so a racing listing
    /// cannot miss the transition from running to idle.
    fn release_locked(&mut self, _state_guard: &std::sync::MutexGuard<'_, BridgeState>) {
        if self.armed {
            self.armed = false;
            self.flag.store(false, Ordering::Release);
        }
    }
}

impl Drop for ReconnectGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(false, Ordering::Release);
        }
    }
}

fn lock(state: &std::sync::Mutex<BridgeState>) -> std::sync::MutexGuard<'_, BridgeState> {
    // A panic while holding this lock cannot leave the state half-written.
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn session_alive(client: &Client) -> bool {
    !client.is_closed() && !client.peer().is_transport_closed()
}

async fn connect(url: &str, token: &AccessToken) -> Result<(Client, Vec<Tool>), &'static str> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_owned())
        .auth_header(token.expose().to_owned());
    config.max_json_response_size = MAX_RESPONSE_BYTES;
    // Keep no provider error text: it would end up in transport error logs.
    config.max_error_response_size = 0;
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
    use std::{
        collections::VecDeque,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicU64, Ordering},
        },
        time::Duration,
    };

    use rmcp::model::{CallToolResult, JsonObject};
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        task::JoinHandle,
    };

    use super::{
        BridgeError, DEFAULT_OFFICIAL_MCP_URL, OfficialBridge, READ_ALLOWLIST, Snapshot,
        is_allowlisted, is_read_allowlisted, official_url, retry_is_safe,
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

    /// How the fake server answers the next `tools/call`; once the plan is
    /// used up it echoes the call back.
    #[derive(Clone, Copy, Debug)]
    pub(crate) enum CallAnswer {
        /// A JSON-RPC error with this code.
        RpcError(i64),
        /// HTTP 401 with a Bearer challenge.
        Unauthorized,
        /// Close the connection without any response.
        Hangup,
    }

    #[derive(Clone, Default)]
    struct Shared {
        seen: Arc<Mutex<Vec<Seen>>>,
        plan: Arc<Mutex<VecDeque<CallAnswer>>>,
        fail_init: Arc<AtomicBool>,
        init_delay_ms: Arc<AtomicU64>,
    }

    /// Minimal Streamable HTTP MCP server on loopback: JSON responses only,
    /// GET (SSE) answered with 405, one request per connection.
    pub(crate) struct FakeOfficial {
        pub(crate) url: String,
        shared: Shared,
        task: JoinHandle<()>,
    }

    impl FakeOfficial {
        pub(crate) async fn start() -> Self {
            Self::with_plan([]).await
        }

        pub(crate) async fn with_plan(plan: impl IntoIterator<Item = CallAnswer>) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let fake = Self::from_listener(listener);
            fake.shared.plan.lock().unwrap().extend(plan);
            fake
        }

        fn from_listener(listener: TcpListener) -> Self {
            let url = format!("http://{}/ads", listener.local_addr().unwrap());
            let shared = Shared::default();
            let state = shared.clone();
            let task = tokio::spawn(async move {
                loop {
                    let Ok((socket, _)) = listener.accept().await else {
                        return;
                    };
                    tokio::spawn(serve_one(socket, state.clone()));
                }
            });
            Self { url, shared, task }
        }

        pub(crate) fn set_fail_init(&self, fail: bool) {
            self.shared.fail_init.store(fail, Ordering::Release);
        }

        pub(crate) fn set_init_delay(&self, delay: Duration) {
            self.shared.init_delay_ms.store(
                u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                Ordering::Release,
            );
        }

        pub(crate) fn rpc_count(&self, method: &str) -> usize {
            self.rpc_methods()
                .iter()
                .filter(|seen| *seen == method)
                .count()
        }

        pub(crate) fn seen(&self) -> Vec<Seen> {
            self.shared.seen.lock().unwrap().clone()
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

    async fn serve_one(mut socket: TcpStream, shared: Shared) {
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
        shared.seen.lock().unwrap().push(Seen {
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
            Some("initialize") => {
                let delay_ms = shared.init_delay_ms.load(Ordering::Acquire);
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                if shared.fail_init.load(Ordering::Acquire) {
                    return write_response(&mut socket, "503 Service Unavailable", "", "").await;
                }
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "fake-official", "version": "0.0.0" }
                })
            }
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
                let answer = shared.plan.lock().unwrap().pop_front();
                match answer {
                    Some(CallAnswer::RpcError(code)) => {
                        let error = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": code, "message": "fake rejection" }
                        });
                        return write_response(&mut socket, "200 OK", "", &error.to_string()).await;
                    }
                    Some(CallAnswer::Unauthorized) => {
                        return write_response(
                            &mut socket,
                            "401 Unauthorized",
                            "WWW-Authenticate: Bearer error=\"invalid_token\"\r\n",
                            "",
                        )
                        .await;
                    }
                    Some(CallAnswer::Hangup) => {
                        let _ = socket.shutdown().await;
                        return;
                    }
                    None => {}
                }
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
        for unsafe_url in [
            "http://localhost.attacker.test/mcp",
            "http://localhost@attacker.test/mcp",
            "http://127.0.0.1@attacker.test/mcp",
            "https://user:pass@example.test/mcp",
            "ftp://example.test/mcp",
            "not a url",
        ] {
            assert!(
                official_url(None, Some(unsafe_url)).is_err(),
                "{unsafe_url}"
            );
        }
        assert!(official_url(None, Some("http://[::1]:8080/ads")).is_ok());
        assert!(official_url(None, Some("http://localhost:8080/ads")).is_ok());
    }

    #[tokio::test]
    async fn json_rpc_rejection_is_reported_once_without_retry() {
        let fake = FakeOfficial::with_plan([CallAnswer::RpcError(-32602)]).await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        let result = bridge.call("ads_get_opportunity_score", None).await;

        assert_eq!(error_code(&result).as_deref(), Some("OFFICIAL_MCP_ERROR"));
        let message = result
            .structured_content
            .as_ref()
            .and_then(|body| body.pointer("/error/message"))
            .and_then(Value::as_str)
            .unwrap();
        assert!(message.contains("-32602"), "{message}");
        assert!(!message.contains("fake rejection"), "provider text leaked");
        assert_eq!(fake.rpc_count("tools/call"), 1);
        assert_eq!(fake.rpc_count("initialize"), 1);
        // The session survives a JSON-RPC rejection.
        assert!(matches!(bridge.snapshot(), Snapshot::Ready));
    }

    #[tokio::test]
    async fn unauthorized_call_requires_auth_and_drops_the_session() {
        let fake = FakeOfficial::with_plan([CallAnswer::Unauthorized]).await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        let result = bridge.call("ads_get_opportunity_score", None).await;

        assert_eq!(error_code(&result).as_deref(), Some("AUTH_REQUIRED"));
        assert_eq!(fake.rpc_count("tools/call"), 1, "no retry on 401");
        assert!(!serde_json::to_string(&result).unwrap().contains(FAKE_TOKEN));
        assert!(matches!(bridge.snapshot(), Snapshot::RetryDue));
    }

    #[tokio::test]
    async fn dropped_connection_on_a_read_reconnects_and_retries_once() {
        let fake = FakeOfficial::with_plan([CallAnswer::Hangup]).await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        let result = bridge.call("ads_get_opportunity_score", None).await;

        assert_ne!(result.is_error, Some(true), "{result:?}");
        assert_eq!(
            result
                .structured_content
                .as_ref()
                .and_then(|body| body.get("echo_name")),
            Some(&json!("ads_get_opportunity_score"))
        );
        assert_eq!(fake.rpc_count("tools/call"), 2);
        assert_eq!(fake.rpc_count("initialize"), 2, "a fresh session");
    }

    #[tokio::test]
    async fn repeated_transport_failures_stop_after_two_attempts() {
        let fake = FakeOfficial::with_plan([CallAnswer::Hangup; 4]).await;
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        let result = bridge.call("ads_get_opportunity_score", None).await;

        assert_eq!(
            error_code(&result).as_deref(),
            Some("OFFICIAL_MCP_UNAVAILABLE")
        );
        assert_eq!(fake.rpc_count("tools/call"), 2);
    }

    #[tokio::test]
    async fn listing_cooldown_answers_at_once_without_touching_the_network() {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/ads", probe.local_addr().unwrap());
        drop(probe);
        let bridge = OfficialBridge::new(url, token());
        assert!(matches!(bridge.snapshot(), Snapshot::NeverTried));

        assert!(bridge.tools().await.is_empty());
        assert!(matches!(bridge.snapshot(), Snapshot::CoolingDown));

        let started = tokio::time::Instant::now();
        let again = tokio::time::timeout(Duration::from_secs(1), bridge.connected(false))
            .await
            .expect("cooldown must answer without a network round trip");
        assert!(matches!(again, Err(BridgeError::Unavailable)));
        assert!(bridge.tools().await.is_empty());
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(matches!(bridge.snapshot(), Snapshot::CoolingDown));
    }

    #[tokio::test]
    async fn explicit_call_ignores_the_listing_cooldown() {
        // The first attempt fails while the port is closed...
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let bridge = OfficialBridge::new(format!("http://{address}/ads"), token());
        assert!(bridge.tools().await.is_empty());
        assert!(matches!(bridge.snapshot(), Snapshot::CoolingDown));

        // ...then a server appears on the same port and a call reconnects.
        let Ok(listener) = TcpListener::bind(address).await else {
            return; // The port was taken meanwhile; nothing to assert.
        };
        let fake = FakeOfficial::from_listener(listener);
        let result = bridge.call("ads_get_errors", None).await;
        assert_ne!(result.is_error, Some(true), "{result:?}");
        assert_eq!(fake.rpc_count("tools/call"), 1);
        assert!(matches!(bridge.snapshot(), Snapshot::Ready));
    }

    #[tokio::test]
    async fn concurrent_calls_fail_fast_behind_a_fresh_connect_failure() {
        let fake = FakeOfficial::start().await;
        fake.set_fail_init(true);
        fake.set_init_delay(Duration::from_millis(250));
        let bridge = OfficialBridge::new(fake.url.clone(), token());

        let started = tokio::time::Instant::now();
        let (first, second, third) = tokio::join!(
            bridge.call("ads_get_opportunity_score", None),
            bridge.call("ads_get_errors", None),
            bridge.call("ads_insights_performance_trend", None),
        );
        let elapsed = started.elapsed();

        for result in [&first, &second, &third] {
            assert_eq!(
                error_code(result).as_deref(),
                Some("OFFICIAL_MCP_UNAVAILABLE")
            );
        }
        assert_eq!(
            fake.rpc_count("initialize"),
            1,
            "concurrent callers queued behind a fresh failure must not start new handshakes"
        );
        assert!(
            elapsed < Duration::from_millis(650),
            "expected a single handshake round trip, took {elapsed:?}"
        );
    }

    #[test]
    fn allowlist_is_read_only_phase_one() {
        assert_eq!(READ_ALLOWLIST.len(), 24);
        for name in READ_ALLOWLIST {
            assert!(is_read_allowlisted(name), "{name}");
            assert!(is_allowlisted(name), "{name}");
            assert!(retry_is_safe(name), "{name}");
        }
        // Phase 2 writes and blocked/local tools must never enter the read
        // allowlist or become retryable.
        for blocked in [
            "ads_experiment_lift_create_test",
            "ads_boost_ig_post",
            "ads_pixel_event_create",
            "ads_pixel_parameter_create",
            "ads_catalog_create_video_template",
            "ads_pixel_event_update",
            "ads_pixel_event_delete",
            "ads_pixel_parameter_update",
            "ads_pixel_parameter_delete",
            "ads_catalog_delete_video_template",
            "ads_log_ui_interaction",
            "offer_report",
            "list_campaigns",
        ] {
            assert!(!is_read_allowlisted(blocked), "{blocked}");
            assert!(!is_allowlisted(blocked), "{blocked}");
            assert!(!retry_is_safe(blocked), "{blocked}");
        }
    }
}
