// SPDX-License-Identifier: AGPL-3.0-only

//! `duplicate_ad_object`: copy one campaign, ad set or ad several times.
//!
//! Meta's v27 `/copies` edge creates exactly one copy per POST, so this tool
//! calls the existing single-copy tools (`clone_campaign`, `clone_ad_set`,
//! `clone_ad`) in sequence with the same validated input. Every copy is a
//! separate one-shot write: the first failure stops the run, nothing is
//! retried, and the copies already created are returned with the failing index.

use rmcp::{
    Json,
    handler::server::wrapper::Parameters,
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::Value;

use crate::{
    ad_mutations::{CloneAdInput, clone_ad},
    adset_mutations::{CloneAdSetInput, clone_ad_set},
    campaign_mutations::{CloneCampaignInput, clone_campaign},
    error::{PublicError, ToolResponse},
    graph::GraphClient,
    mutation_plan::APPLY_ACKNOWLEDGEMENT,
    server::MetaAdsServer,
};

/// Upper bound on copies per call. Meta has no batch-count parameter on
/// `/copies`; each copy is its own write against the account's rate limits.
const MAX_COPIES: u8 = 20;

/// Copy one campaign, ad set or ad `copies` times. Non-destructive and
/// non-idempotent: repeating the call creates more copies. Copies default to
/// `PAUSED`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateAdObjectInput {
    /// Pass `APPLY_LIVE_META_ADS_CHANGES` only after the operator approved
    /// creating these copies.
    #[schemars(regex(pattern = "^APPLY_LIVE_META_ADS_CHANGES$"))]
    pub apply_acknowledgement: String,
    /// Number of copies to create, from 1 through 20.
    #[schemars(range(min = 1, max = 20))]
    pub copies: u8,
    /// The object to copy and the per-copy options of its clone tool.
    #[schemars(with = "DuplicateSource")]
    pub source: DuplicateSourceSpec,
}

/// One copy request, tagged by `object_type`. The remaining fields are exactly
/// those of `clone_campaign`, `clone_ad_set` or `clone_ad`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "object_type", rename_all = "snake_case")]
pub enum DuplicateSource {
    /// Same fields as `clone_campaign`.
    Campaign(CloneCampaignInput),
    /// Same fields as `clone_ad_set`.
    AdSet(CloneAdSetInput),
    /// Same fields as `clone_ad`.
    Ad(CloneAdInput),
}

/// A `DuplicateSource` checked at deserialization and kept as JSON, so that a
/// fresh clone input can be produced for every copy without changing the
/// clone input types.
#[derive(Debug)]
pub struct DuplicateSourceSpec {
    raw: Value,
    object_type: DuplicateObjectType,
}

impl<'de> Deserialize<'de> for DuplicateSourceSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        let source = DuplicateSource::deserialize(&raw).map_err(D::Error::custom)?;
        Ok(Self {
            object_type: source.object_type(),
            raw,
        })
    }
}

impl DuplicateSourceSpec {
    fn parse(&self) -> Result<DuplicateSource, PublicError> {
        DuplicateSource::deserialize(&self.raw)
            .map_err(|_| PublicError::internal("validated duplicate source no longer parses"))
    }
}

impl DuplicateSource {
    const fn object_type(&self) -> DuplicateObjectType {
        match self {
            Self::Campaign(_) => DuplicateObjectType::Campaign,
            Self::AdSet(_) => DuplicateObjectType::AdSet,
            Self::Ad(_) => DuplicateObjectType::Ad,
        }
    }

    fn source_id(&self) -> &str {
        match self {
            Self::Campaign(input) => &input.campaign_id,
            Self::AdSet(input) => &input.ad_set_id,
            Self::Ad(input) => &input.ad_id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateObjectType {
    Campaign,
    AdSet,
    Ad,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DuplicatedCopy {
    /// Zero-based position of this copy in the run.
    pub index: u8,
    /// ID of the new campaign, ad set or ad.
    pub id: String,
    /// Child objects Meta reported as copied (campaigns and ad sets only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copied_object_count: Option<u16>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DuplicatedAdObjects {
    pub object_type: DuplicateObjectType,
    pub source_id: String,
    pub requested: u8,
    /// Copies created, in order. On a partial failure these already exist.
    pub created: Vec<DuplicatedCopy>,
    /// True when every requested copy was created.
    pub completed: bool,
    /// Zero-based index of the copy that failed; later copies were not attempted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_index: Option<u8>,
    /// Why the copy at `failed_index` failed. It was not retried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PublicError>,
}

pub(crate) async fn duplicate_ad_object(
    graph: &GraphClient,
    input: DuplicateAdObjectInput,
) -> ToolResponse<DuplicatedAdObjects> {
    if input.apply_acknowledgement != APPLY_ACKNOWLEDGEMENT {
        return ToolResponse::error(PublicError::invalid_input(
            "Explicit approval requires apply_acknowledgement=APPLY_LIVE_META_ADS_CHANGES",
            "After the operator approves the copies, pass APPLY_LIVE_META_ADS_CHANGES exactly",
        ));
    }
    if !(1..=MAX_COPIES).contains(&input.copies) {
        return ToolResponse::error(PublicError::invalid_input(
            format!("copies must be from 1 through {MAX_COPIES}"),
            "Split larger duplications into several approved calls",
        ));
    }
    let source_id = match input.source.parse() {
        Ok(source) => source.source_id().to_owned(),
        Err(error) => return ToolResponse::error(error),
    };

    let mut created = Vec::with_capacity(usize::from(input.copies));
    for index in 0..input.copies {
        let result = match input.source.parse() {
            Ok(source) => copy_once(graph, source).await,
            Err(error) => Err(error),
        };
        match result {
            Ok((id, copied_object_count)) => created.push(DuplicatedCopy {
                index,
                id,
                copied_object_count,
            }),
            // Nothing was created: the plain error is the whole story.
            Err(error) if created.is_empty() => return ToolResponse::error(error),
            Err(error) => {
                return ToolResponse::success(DuplicatedAdObjects {
                    object_type: input.source.object_type,
                    source_id,
                    requested: input.copies,
                    created,
                    completed: false,
                    failed_index: Some(index),
                    error: Some(error),
                });
            }
        }
    }
    ToolResponse::success(DuplicatedAdObjects {
        object_type: input.source.object_type,
        source_id,
        requested: input.copies,
        created,
        completed: true,
        failed_index: None,
        error: None,
    })
}

async fn copy_once(
    graph: &GraphClient,
    source: DuplicateSource,
) -> Result<(String, Option<u16>), PublicError> {
    match source {
        DuplicateSource::Campaign(input) => match clone_campaign(graph, input).await {
            ToolResponse::Success { data } => {
                Ok((data.campaign_id, Some(data.copied_object_count)))
            }
            ToolResponse::Error { error } => Err(error),
        },
        DuplicateSource::AdSet(input) => match clone_ad_set(graph, input).await {
            ToolResponse::Success { data } => Ok((data.ad_set_id, Some(data.copied_object_count))),
            ToolResponse::Error { error } => Err(error),
        },
        DuplicateSource::Ad(input) => match clone_ad(graph, input).await {
            ToolResponse::Success { data } => Ok((data.ad_id, None)),
            ToolResponse::Error { error } => Err(error),
        },
    }
}

#[tool_router(router = bulk_duplicate_router, vis = "pub(crate)")]
impl MetaAdsServer {
    #[tool(
        name = "duplicate_ad_object",
        description = "Copy one campaign, ad set or ad 1-20 times through the v27 copies edge, one write per copy, in sequence; copies default to PAUSED. Needs APPLY_LIVE_META_ADS_CHANGES. Stops at the first failure without retrying and returns the IDs already created with the failed index.",
        annotations(
            title = "Duplicate Meta ad object",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn duplicate_ad_object(
        &self,
        Parameters(input): Parameters<DuplicateAdObjectInput>,
    ) -> Result<Json<ToolResponse<DuplicatedAdObjects>>, Json<ToolResponse<DuplicatedAdObjects>>>
    {
        let response = duplicate_ad_object(&self.graph, input).await;
        // A partial run keeps its created IDs in structured content but is
        // still flagged as an error so clients do not read it as success.
        let partial = matches!(&response, ToolResponse::Success { data } if !data.completed);
        if partial {
            Err(Json(response))
        } else {
            response.into_mcp_result()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    use super::{DuplicateAdObjectInput, DuplicateObjectType, duplicate_ad_object};
    use crate::{config::MetaConfig, error::ToolResponse, graph::GraphClient};

    const ACK: &str = "APPLY_LIVE_META_ADS_CHANGES";

    fn input(value: Value) -> DuplicateAdObjectInput {
        serde_json::from_value(value).unwrap()
    }

    async fn scripted_graph(
        responses: Vec<(u16, String)>,
    ) -> (GraphClient, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::with_capacity(responses.len());
            for (status, body) in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                requests.push(read_request(&mut socket).await);
                let reason = if status == 200 { "OK" } else { "Bad Request" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            assert!(
                tokio::time::timeout(Duration::from_millis(200), listener.accept())
                    .await
                    .is_err(),
                "unexpected extra request"
            );
            requests
        });
        let graph = GraphClient::new(&MetaConfig::for_test(
            format!("http://{address}"),
            Some("test-access-token-1234567890"),
        ))
        .unwrap();
        (graph, server)
    }

    async fn read_request(socket: &mut TcpStream) -> String {
        let mut request = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let read = socket.read(&mut buffer).await.unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&request);
            if let Some(end) = text.find("\r\n\r\n") {
                let length = text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|value| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8(request).unwrap()
    }

    fn ok(body: Value) -> (u16, String) {
        (200, body.to_string())
    }

    fn campaign_identity() -> (u16, String) {
        ok(json!({"id":"55","name":"Source","account_id":"1","objective":"OUTCOME_SALES"}))
    }

    fn ad_identity() -> (u16, String) {
        ok(json!({"id":"77","name":"Source ad","account_id":"1","adset_id":"66"}))
    }

    #[tokio::test]
    async fn creates_every_requested_campaign_copy_in_order() {
        let mut script = Vec::new();
        for copy in ["901", "902", "903"] {
            script.push(campaign_identity());
            script.push(ok(json!({"copied_campaign_id": copy, "ad_object_ids": []})));
        }
        let (graph, server) = scripted_graph(script).await;
        let response = duplicate_ad_object(
            &graph,
            input(json!({
                "apply_acknowledgement": ACK,
                "copies": 3,
                "source": {
                    "object_type": "campaign",
                    "ad_account_id": "act_1",
                    "campaign_id": "55",
                    "rename": {"strategy": "ONLY_TOP_LEVEL_RENAME", "suffix": " - test"}
                }
            })),
        )
        .await;
        let ToolResponse::Success { data } = response else {
            panic!("all copies should succeed");
        };
        assert!(data.completed);
        assert_eq!(data.object_type, DuplicateObjectType::Campaign);
        assert_eq!(data.source_id, "55");
        assert_eq!(data.requested, 3);
        assert_eq!(
            data.created
                .iter()
                .map(|copy| (copy.index, copy.id.as_str(), copy.copied_object_count))
                .collect::<Vec<_>>(),
            [
                (0, "901", Some(0)),
                (1, "902", Some(0)),
                (2, "903", Some(0))
            ]
        );
        assert!(data.failed_index.is_none() && data.error.is_none());

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 6);
        for pair in requests.chunks(2) {
            assert!(pair[0].starts_with("GET /55?"));
            assert!(pair[1].starts_with("POST /55/copies "));
            let body = pair[1].split("\r\n\r\n").nth(1).unwrap();
            assert!(body.contains("deep_copy=false"));
            assert!(body.contains("status_option=PAUSED"));
            assert!(body.contains("rename_options="));
            assert!(!body.contains("test-access-token"));
        }
    }

    #[tokio::test]
    async fn stops_at_the_first_failed_copy_and_returns_created_ids() {
        let (graph, server) = scripted_graph(vec![
            ad_identity(),
            ok(json!({"copied_ad_id": "801"})),
            ad_identity(),
            ok(json!({"copied_ad_id": "802"})),
            ad_identity(),
            (
                400,
                json!({"error":{"code":100,"message":"private provider text","type":"OAuthException"}})
                    .to_string(),
            ),
        ])
        .await;
        let response = duplicate_ad_object(
            &graph,
            input(json!({
                "apply_acknowledgement": ACK,
                "copies": 5,
                "source": {"object_type": "ad", "ad_account_id": "1", "ad_id": "77"}
            })),
        )
        .await;
        let ToolResponse::Success { data } = response else {
            panic!("a partial run keeps its created IDs");
        };
        assert!(!data.completed);
        assert_eq!(data.object_type, DuplicateObjectType::Ad);
        assert_eq!(
            data.created
                .iter()
                .map(|copy| copy.id.as_str())
                .collect::<Vec<_>>(),
            ["801", "802"]
        );
        assert_eq!(data.failed_index, Some(2));
        let error = data.error.as_ref().unwrap();
        assert_eq!(error.code, "META_API_ERROR");
        let serialized = serde_json::to_string(&data).unwrap();
        assert!(!serialized.contains("private provider text"));

        // The fake server asserts no further request (no retry, no copy 3 or 4).
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 6);
        assert!(requests[5].starts_with("POST /77/copies "));
    }

    #[tokio::test]
    async fn a_failure_before_any_copy_is_a_plain_error() {
        let (graph, server) = scripted_graph(vec![ok(
            json!({"id":"66","name":"Set","account_id":"999","optimization_goal":"REACH"}),
        )])
        .await;
        let response = duplicate_ad_object(
            &graph,
            input(json!({
                "apply_acknowledgement": ACK,
                "copies": 4,
                "source": {"object_type": "ad_set", "ad_account_id": "1", "ad_set_id": "66"}
            })),
        )
        .await;
        let ToolResponse::Error { error } = response else {
            panic!("no copy was created");
        };
        assert_eq!(error.code, "INVALID_INPUT");
        assert_eq!(server.await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refuses_without_acknowledgement_or_with_out_of_range_copies() {
        let (graph, server) = scripted_graph(Vec::new()).await;
        for value in [
            json!({"apply_acknowledgement": "yes", "copies": 2,
                   "source": {"object_type": "ad", "ad_account_id": "1", "ad_id": "77"}}),
            json!({"apply_acknowledgement": ACK, "copies": 0,
                   "source": {"object_type": "ad", "ad_account_id": "1", "ad_id": "77"}}),
            json!({"apply_acknowledgement": ACK, "copies": 21,
                   "source": {"object_type": "ad", "ad_account_id": "1", "ad_id": "77"}}),
        ] {
            let response = duplicate_ad_object(&graph, input(value.clone())).await;
            assert!(
                matches!(response, ToolResponse::Error { ref error } if error.code == "INVALID_INPUT"),
                "{value}"
            );
        }
        assert!(server.await.unwrap().is_empty());
    }

    #[test]
    fn source_must_match_one_clone_tool_input() {
        for bad in [
            json!({"object_type": "creative", "ad_id": "1"}),
            json!({"ad_account_id": "1", "ad_id": "77"}),
            json!({"object_type": "ad", "ad_account_id": "1", "ad_id": "77", "copies": 2}),
            json!({"object_type": "campaign", "ad_account_id": "1", "ad_id": "77"}),
        ] {
            let value = json!({"apply_acknowledgement": ACK, "copies": 1, "source": bad});
            assert!(
                serde_json::from_value::<DuplicateAdObjectInput>(value).is_err(),
                "{bad}"
            );
        }
    }
}
