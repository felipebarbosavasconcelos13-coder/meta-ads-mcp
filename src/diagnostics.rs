// SPDX-License-Identifier: AGPL-3.0-only

//! Native diagnostics over the public Graph API v27.0: the account opportunity
//! score (with its daily history), delivery issues across campaigns, ad sets and
//! ads, and a performance trend that compares the current window with the
//! previous one. They cover what `ads_get_opportunity_score`, `ads_get_errors`
//! and `ads_insights_performance_trend` offer through Meta's official MCP.

use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

use rmcp::{
    Json,
    handler::server::wrapper::Parameters,
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    error::{PublicError, ToolResponse},
    graph::GraphClient,
    insights::{self, InsightRow},
    meta_ids,
    server::MetaAdsServer,
};

const MAX_CURSOR_CHARS: usize = 2_048;
const MAX_TOKEN_CHARS: usize = 128;
const MAX_NAME_CHARS: usize = 256;
const MAX_MESSAGE_CHARS: usize = 1_000;

// Opportunity score history (Performance Recommendations History API).
const MAX_HISTORY_SPAN_DAYS: i64 = 45;
const DEFAULT_HISTORY_SPAN_DAYS: i64 = 14;
const HISTORY_LATENCY_DAYS: i64 = 2;
const MAX_HISTORY_ENTRIES: usize = 46;
const MAX_CHANGELOG_ENTRIES: usize = 50;
const MAX_CHANGE_DETAILS: usize = 50;
const MAX_RECOMMENDATION_TYPES: usize = 32;

// Delivery issues.
const DEFAULT_ISSUE_PAGE_SIZE: u16 = 50;
const MAX_ISSUE_PAGE_SIZE: u16 = 100;
const DEFAULT_ISSUE_PAGES: u16 = 4;
const MAX_ISSUE_PAGES: u16 = 10;
const DEFAULT_ISSUE_RESULTS: u16 = 100;
const MAX_ISSUE_RESULTS: u16 = 200;
const MAX_ISSUES_PER_OBJECT: usize = 20;
const MAX_FEEDBACK_KEYS: usize = 20;
const CAMPAIGN_ISSUE_FIELDS: &str = "id,name,effective_status,configured_status,issues_info";
const ADSET_ISSUE_FIELDS: &str =
    "id,name,campaign_id,effective_status,configured_status,issues_info";
const AD_ISSUE_FIELDS: &str = "id,name,campaign_id,adset_id,effective_status,configured_status,issues_info,ad_review_feedback";
/// Every v27.0 `effective_status` except DELETED and ARCHIVED.
const LIVE_STATUSES: &str = r#"["ACTIVE","PAUSED","PENDING_REVIEW","DISAPPROVED","PREAPPROVED","PENDING_BILLING_INFO","CAMPAIGN_PAUSED","ADSET_PAUSED","IN_PROCESS","WITH_ISSUES"]"#;

// Performance trend.
const DEFAULT_WINDOW_DAYS: u16 = 7;
const MAX_WINDOW_DAYS: u16 = 90;
const MAX_ACTION_TYPES: usize = 10;

const fn is_false(value: &bool) -> bool {
    !*value
}

fn invalid(message: impl Into<String>, action: impl Into<String>) -> PublicError {
    PublicError::invalid_input(message, action)
}

fn account_id(raw: &str) -> Result<String, PublicError> {
    meta_ids::ad_account(raw).ok_or_else(|| {
        invalid(
            "ad_account_id must be a numeric Meta account ID",
            "Use an ID such as `act_123456789` or `123456789`",
        )
    })
}

// ---- Dates ------------------------------------------------------------------

/// Days since 1970-01-01 for a valid `YYYY-MM-DD` date.
fn parse_day(value: &str) -> Option<i64> {
    if !insights::valid_date(value) {
        return None;
    }
    let year = value[0..4].parse::<i64>().ok()?;
    let month = value[5..7].parse::<i64>().ok()?;
    let day = value[8..10].parse::<i64>().ok()?;
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

fn format_day(days: i64) -> String {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn today_utc() -> Result<i64, PublicError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs() / 86_400).ok())
        .ok_or_else(|| PublicError::internal("system clock is before 1970"))
}

fn date_input(value: &str, field: &str) -> Result<i64, PublicError> {
    parse_day(value.trim()).ok_or_else(|| {
        invalid(
            format!("{field} must be a valid YYYY-MM-DD date"),
            "Use a calendar date such as 2026-11-30",
        )
    })
}

// ---- Bounded text helpers -----------------------------------------------------

/// A short identifier-like value: letters, digits and `_ - . : + /`.
fn token(value: Option<&Value>) -> Option<String> {
    let text = match value? {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()
        && text.chars().count() <= MAX_TOKEN_CHARS
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':' | b'+' | b'/')
        }))
    .then_some(text)
}

/// Free text, trimmed and cut to `max` characters.
fn text(value: Option<&Value>, max: usize) -> (Option<String>, bool) {
    let Some(Value::String(raw)) = value else {
        return (None, false);
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return (None, false);
    }
    let truncated = raw.chars().count() > max;
    (Some(raw.chars().take(max).collect()), truncated)
}

fn numeric_id(value: Option<&Value>) -> Option<String> {
    value.and_then(meta_ids::numeric_value)
}

fn number(value: Option<&Value>) -> Option<f64> {
    let parsed = match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }?;
    parsed.is_finite().then_some(parsed)
}

// ---- Opportunity score ----------------------------------------------------------

/// Read an ad account's current opportunity score and, optionally, its daily history.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadOpportunityScoreInput {
    /// Numeric Meta ad-account ID, with or without the `act_` prefix.
    pub ad_account_id: String,
    /// Also read the daily score history. Implied by `from_date`, `to_date` or `include_reasons`.
    pub include_history: Option<bool>,
    /// History start (YYYY-MM-DD), inclusive. Defaults to 14 days before `to_date`; the window is at most 45 days.
    pub from_date: Option<String>,
    /// History end (YYYY-MM-DD), inclusive and before today. Defaults to two days ago (UTC), since Meta's history lags up to two days.
    pub to_date: Option<String>,
    /// Explain each day's change per campaign (budget, recommendations, activations). Larger and slower.
    pub include_reasons: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpportunityScore {
    pub ad_account_id: String,
    /// Current score from 0 to 100, near real time. Absent when Meta has no score.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opportunity_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<OpportunityScoreHistory>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpportunityScoreHistory {
    pub from_date: String,
    pub to_date: String,
    /// Daily point-in-time snapshots; they can differ from the real-time score.
    pub days: Vec<OpportunityScoreDay>,
    #[serde(skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpportunityScoreDay {
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opportunity_score: Option<f64>,
    /// Per-campaign changes behind the move from the previous day (`include_reasons`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<OpportunityScoreChange>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpportunityScoreChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<String>,
    /// Signed score delta such as `+34` or `-5`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score_change: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<OpportunityScoreChangeDetail>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpportunityScoreChangeDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ad_object_id: Option<String>,
    /// `campaign`, `ad_set` or `ad`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ad_object_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_then: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_now: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub eligible_recommendation_types_then: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub eligible_recommendation_types_now: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub applied_recommendation_types_then: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub applied_recommendation_types_now: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct HistoryRequest {
    from_date: String,
    to_date: String,
    reasons: bool,
}

fn history_request(
    input: &ReadOpportunityScoreInput,
    today: i64,
) -> Result<Option<HistoryRequest>, PublicError> {
    let options_set =
        input.from_date.is_some() || input.to_date.is_some() || input.include_reasons == Some(true);
    match input.include_history {
        Some(false) if options_set => {
            return Err(invalid(
                "History options need include_history",
                "Drop from_date, to_date and include_reasons, or set include_history to true",
            ));
        }
        Some(false) => return Ok(None),
        None if !options_set => return Ok(None),
        _ => {}
    }
    let to = match &input.to_date {
        Some(value) => date_input(value, "to_date")?,
        None => today - HISTORY_LATENCY_DAYS,
    };
    if to >= today {
        return Err(invalid(
            "to_date must be before today",
            "Meta's score history lags; use yesterday or an earlier date",
        ));
    }
    let from = match &input.from_date {
        Some(value) => date_input(value, "from_date")?,
        None => to - DEFAULT_HISTORY_SPAN_DAYS,
    };
    if from > to {
        return Err(invalid(
            "from_date must not be after to_date",
            "Swap the dates or choose an earlier from_date",
        ));
    }
    if to - from > MAX_HISTORY_SPAN_DAYS {
        return Err(invalid(
            "The history window is at most 45 days",
            "Narrow the range and read longer periods in several calls",
        ));
    }
    Ok(Some(HistoryRequest {
        from_date: format_day(from),
        to_date: format_day(to),
        reasons: input.include_reasons == Some(true),
    }))
}

fn parse_score(payload: &Value) -> Result<Option<f64>, PublicError> {
    let Some(raw) = payload.get("opportunity_score").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    match number(Some(raw)) {
        Some(score) if (0.0..=100.0).contains(&score) => Ok(Some(score)),
        _ => Err(PublicError::invalid_upstream(
            "Meta returned an invalid opportunity score",
        )),
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| token(Some(item)))
                .take(MAX_RECOMMENDATION_TYPES)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_change_detail(raw: &Value) -> OpportunityScoreChangeDetail {
    OpportunityScoreChangeDetail {
        ad_object_id: numeric_id(raw.get("ad_object_id")),
        ad_object_type: token(raw.get("ad_object_type")),
        budget_then: token(raw.get("budget_then")),
        budget_now: token(raw.get("budget_now")),
        eligible_recommendation_types_then: string_list(
            raw.get("eligible_recommendation_types_then"),
        ),
        eligible_recommendation_types_now: string_list(
            raw.get("eligible_recommendation_types_now"),
        ),
        applied_recommendation_types_then: string_list(
            raw.get("applied_recommendation_types_then"),
        ),
        applied_recommendation_types_now: string_list(raw.get("applied_recommendation_types_now")),
    }
}

fn parse_history(
    payload: &Value,
    request: HistoryRequest,
) -> Result<OpportunityScoreHistory, PublicError> {
    let data = payload
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            PublicError::invalid_upstream("Meta returned an unexpected score history")
        })?;
    let mut truncated = data.len() > MAX_HISTORY_ENTRIES;
    let mut days = Vec::new();
    for entry in data.iter().take(MAX_HISTORY_ENTRIES) {
        let date = entry
            .get("date")
            .and_then(Value::as_str)
            .filter(|date| insights::valid_date(date))
            .ok_or_else(|| {
                PublicError::invalid_upstream("Meta returned a score history day without a date")
            })?;
        let changes = entry.get("changelog").and_then(Value::as_array).map(|log| {
            truncated |= log.len() > MAX_CHANGELOG_ENTRIES;
            log.iter()
                .take(MAX_CHANGELOG_ENTRIES)
                .map(|change| {
                    let details = change
                        .get("campaign_details")
                        .and_then(Value::as_array)
                        .map(|details| {
                            truncated |= details.len() > MAX_CHANGE_DETAILS;
                            details
                                .iter()
                                .take(MAX_CHANGE_DETAILS)
                                .map(parse_change_detail)
                                .collect()
                        })
                        .unwrap_or_default();
                    OpportunityScoreChange {
                        campaign_id: numeric_id(change.get("campaign_id")),
                        score_change: token(change.get("score_change")),
                        details,
                    }
                })
                .collect()
        });
        days.push(OpportunityScoreDay {
            date: date.to_owned(),
            opportunity_score: number(entry.get("opportunity_score")),
            changes: if request.reasons { changes } else { None },
        });
    }
    Ok(OpportunityScoreHistory {
        from_date: request.from_date,
        to_date: request.to_date,
        days,
        truncated,
    })
}

pub(crate) async fn read_opportunity_score(
    graph: &GraphClient,
    input: ReadOpportunityScoreInput,
    today: i64,
) -> ToolResponse<OpportunityScore> {
    let result = async {
        let account = account_id(&input.ad_account_id)?;
        let history = history_request(&input, today)?;
        let payload = graph
            .get_json(
                &account,
                &[("fields".to_owned(), "opportunity_score".to_owned())],
            )
            .await?;
        let opportunity_score = parse_score(&payload)?;
        let history = match history {
            Some(request) => {
                let mut query = vec![
                    ("from_date".to_owned(), request.from_date.clone()),
                    ("to_date".to_owned(), request.to_date.clone()),
                ];
                if request.reasons {
                    query.push(("get_reason".to_owned(), "true".to_owned()));
                }
                let payload = graph
                    .get_json(&format!("{account}/opportunity_score_history"), &query)
                    .await?;
                Some(parse_history(&payload, request)?)
            }
            None => None,
        };
        Ok::<_, PublicError>(OpportunityScore {
            ad_account_id: account,
            opportunity_score,
            history,
        })
    }
    .await;
    match result {
        Ok(score) => ToolResponse::success(score),
        Err(error) => ToolResponse::error(error),
    }
}

// ---- Delivery issues --------------------------------------------------------------

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticLevel {
    Campaign,
    Adset,
    Ad,
}

impl DiagnosticLevel {
    const fn edge(self) -> &'static str {
        match self {
            Self::Campaign => "campaigns",
            Self::Adset => "adsets",
            Self::Ad => "ads",
        }
    }

    const fn fields(self) -> &'static str {
        match self {
            Self::Campaign => CAMPAIGN_ISSUE_FIELDS,
            Self::Adset => ADSET_ISSUE_FIELDS,
            Self::Ad => AD_ISSUE_FIELDS,
        }
    }
}

/// Scan an ad account for campaigns, ad sets and ads that Meta flags with
/// delivery issues or review feedback. Deleted and archived objects are skipped.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListDeliveryIssuesInput {
    /// Numeric Meta ad-account ID, with or without the `act_` prefix.
    pub ad_account_id: String,
    /// Levels to scan. Defaults to campaign, adset and ad.
    #[schemars(length(min = 1, max = 3))]
    pub levels: Option<Vec<DiagnosticLevel>>,
    /// Objects per Graph page, 1 through 100. Defaults to 50.
    #[schemars(range(min = 1, max = 100))]
    pub page_size: Option<u16>,
    /// Pages to read per level, 1 through 10. Defaults to 4.
    #[schemars(range(min = 1, max = 10))]
    pub max_pages: Option<u16>,
    /// Flagged objects to return, 1 through 200. Defaults to 100.
    #[schemars(range(min = 1, max = 200))]
    pub max_results: Option<u16>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeliveryIssueReport {
    pub ad_account_id: String,
    pub objects: Vec<DeliveryIssueObject>,
    pub scanned: Vec<LevelScan>,
    /// True when more flagged objects existed than `max_results`.
    #[serde(skip_serializing_if = "is_false")]
    pub results_truncated: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LevelScan {
    pub level: DiagnosticLevel,
    pub objects_scanned: usize,
    pub objects_flagged: usize,
    /// True when `max_pages` stopped the scan before the last page.
    #[serde(skip_serializing_if = "is_false")]
    pub more_pages: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeliveryIssueObject {
    pub level: DiagnosticLevel,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adset_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configured_status: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<DeliveryIssue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_feedback: Option<ReviewFeedback>,
    #[serde(skip_serializing_if = "is_false")]
    pub content_truncated: bool,
}

/// One `issues_info` entry as Meta reports it for the object.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeliveryIssue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<i64>,
    /// `HARD_ERROR` or `SOFT_ERROR`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_type: Option<String>,
    /// Level the issue comes from: ad, ad set or campaign.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// Message ID to quote when reporting the issue to Meta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mid: Option<String>,
}

/// Ad review disapproval reasons.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReviewFeedback {
    /// Reasons across all platforms, keyed by reason.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub global: BTreeMap<String, String>,
    /// Reasons for one platform, such as `facebook` or `instagram`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub placement_specific: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, PartialEq, Eq)]
struct IssueScanPlan {
    account: String,
    levels: Vec<DiagnosticLevel>,
    page_size: u16,
    max_pages: u16,
    max_results: usize,
}

fn issue_scan_plan(input: &ListDeliveryIssuesInput) -> Result<IssueScanPlan, PublicError> {
    let account = account_id(&input.ad_account_id)?;
    let mut levels = input.levels.clone().unwrap_or_else(|| {
        vec![
            DiagnosticLevel::Campaign,
            DiagnosticLevel::Adset,
            DiagnosticLevel::Ad,
        ]
    });
    if levels.is_empty() {
        return Err(invalid(
            "levels must name at least one level",
            "Use campaign, adset and/or ad, or omit levels",
        ));
    }
    levels.sort();
    levels.dedup();
    let bounded = |value: Option<u16>, default: u16, max: u16, name: &str| {
        let value = value.unwrap_or(default);
        if (1..=max).contains(&value) {
            Ok(value)
        } else {
            Err(invalid(
                format!("{name} must be between 1 and {max}"),
                "Keep the scan bounded",
            ))
        }
    };
    Ok(IssueScanPlan {
        account,
        levels,
        page_size: bounded(
            input.page_size,
            DEFAULT_ISSUE_PAGE_SIZE,
            MAX_ISSUE_PAGE_SIZE,
            "page_size",
        )?,
        max_pages: bounded(
            input.max_pages,
            DEFAULT_ISSUE_PAGES,
            MAX_ISSUE_PAGES,
            "max_pages",
        )?,
        max_results: usize::from(bounded(
            input.max_results,
            DEFAULT_ISSUE_RESULTS,
            MAX_ISSUE_RESULTS,
            "max_results",
        )?),
    })
}

fn issue_page_query(
    level: DiagnosticLevel,
    page_size: u16,
    cursor: Option<&str>,
) -> Vec<(String, String)> {
    let mut query = vec![
        ("fields".to_owned(), level.fields().to_owned()),
        ("effective_status".to_owned(), LIVE_STATUSES.to_owned()),
        ("limit".to_owned(), page_size.to_string()),
    ];
    if let Some(cursor) = cursor {
        query.push(("after".to_owned(), cursor.to_owned()));
    }
    query
}

/// The `after` cursor when Meta says another page exists.
fn next_page_cursor(payload: &Value) -> Result<Option<String>, PublicError> {
    let paging = payload.get("paging");
    if paging.and_then(|paging| paging.get("next")).is_none() {
        return Ok(None);
    }
    let cursor = paging
        .and_then(|paging| paging.pointer("/cursors/after"))
        .and_then(Value::as_str)
        .filter(|cursor| !cursor.is_empty());
    match cursor {
        Some(cursor) if cursor.chars().count() <= MAX_CURSOR_CHARS => Ok(Some(cursor.to_owned())),
        Some(_) => Err(PublicError::invalid_upstream(
            "Meta returned an oversized pagination cursor",
        )),
        None => Ok(None),
    }
}

fn parse_issue(raw: &Value) -> Option<(DeliveryIssue, bool)> {
    let raw = raw.as_object()?;
    let (error_summary, summary_cut) = text(raw.get("error_summary"), MAX_MESSAGE_CHARS);
    let (error_message, message_cut) = text(raw.get("error_message"), MAX_MESSAGE_CHARS);
    let issue = DeliveryIssue {
        error_code: raw.get("error_code").and_then(|code| {
            code.as_i64()
                .or_else(|| code.as_str().and_then(|text| text.trim().parse().ok()))
        }),
        error_type: token(raw.get("error_type")),
        level: token(raw.get("level")),
        error_summary,
        error_message,
        mid: token(raw.get("mid")),
    };
    let empty = issue.error_code.is_none()
        && issue.error_type.is_none()
        && issue.error_summary.is_none()
        && issue.error_message.is_none();
    (!empty).then_some((issue, summary_cut || message_cut))
}

fn reason_map(raw: Option<&Value>, truncated: &mut bool) -> BTreeMap<String, String> {
    let Some(map) = raw.and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    *truncated |= map.len() > MAX_FEEDBACK_KEYS;
    map.iter()
        .take(MAX_FEEDBACK_KEYS)
        .filter_map(|(key, value)| {
            let (key, key_cut) = text(Some(&Value::String(key.clone())), MAX_TOKEN_CHARS);
            let (value, cut) = text(Some(value), MAX_MESSAGE_CHARS);
            *truncated |= key_cut || cut;
            Some((key?, value?))
        })
        .collect()
}

fn parse_review_feedback(raw: Option<&Value>, truncated: &mut bool) -> Option<ReviewFeedback> {
    let raw = raw?.as_object()?;
    let global = reason_map(raw.get("global"), truncated);
    let mut placement_specific = BTreeMap::new();
    if let Some(placements) = raw.get("placement_specific").and_then(Value::as_object) {
        *truncated |= placements.len() > MAX_FEEDBACK_KEYS;
        for (placement, reasons) in placements.iter().take(MAX_FEEDBACK_KEYS) {
            let Some(placement) = token(Some(&Value::String(placement.clone()))) else {
                continue;
            };
            let reasons = reason_map(Some(reasons), truncated);
            if !reasons.is_empty() {
                placement_specific.insert(placement, reasons);
            }
        }
    }
    (!global.is_empty() || !placement_specific.is_empty()).then_some(ReviewFeedback {
        global,
        placement_specific,
    })
}

/// The object when Meta flags it; `None` for a healthy object.
fn flagged_object(
    level: DiagnosticLevel,
    raw: &Map<String, Value>,
) -> Result<Option<DeliveryIssueObject>, PublicError> {
    let id = numeric_id(raw.get("id"))
        .ok_or_else(|| PublicError::invalid_upstream("Meta returned an object without an ID"))?;
    let mut truncated = false;
    let issues_raw = raw
        .get("issues_info")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    truncated |= issues_raw.len() > MAX_ISSUES_PER_OBJECT;
    let issues = issues_raw
        .iter()
        .take(MAX_ISSUES_PER_OBJECT)
        .filter_map(parse_issue)
        .map(|(issue, cut)| {
            truncated |= cut;
            issue
        })
        .collect::<Vec<_>>();
    let review_feedback = parse_review_feedback(raw.get("ad_review_feedback"), &mut truncated);
    let effective_status = token(raw.get("effective_status"));
    let blocked = matches!(
        effective_status.as_deref(),
        Some("DISAPPROVED" | "WITH_ISSUES")
    );
    if issues.is_empty() && review_feedback.is_none() && !blocked {
        return Ok(None);
    }
    let (name, name_cut) = text(raw.get("name"), MAX_NAME_CHARS);
    Ok(Some(DeliveryIssueObject {
        level,
        id,
        name,
        campaign_id: numeric_id(raw.get("campaign_id")),
        adset_id: numeric_id(raw.get("adset_id")),
        effective_status,
        configured_status: token(raw.get("configured_status")),
        issues,
        review_feedback,
        content_truncated: truncated || name_cut,
    }))
}

pub(crate) async fn list_delivery_issues(
    graph: &GraphClient,
    input: ListDeliveryIssuesInput,
) -> ToolResponse<DeliveryIssueReport> {
    let result = async {
        let plan = issue_scan_plan(&input)?;
        let mut objects = Vec::new();
        let mut scanned = Vec::with_capacity(plan.levels.len());
        let mut results_truncated = false;
        let endpoint_base = plan.account.clone();
        for level in plan.levels.iter().copied() {
            let endpoint = format!("{endpoint_base}/{}", level.edge());
            let mut scan = LevelScan {
                level,
                objects_scanned: 0,
                objects_flagged: 0,
                more_pages: false,
            };
            let mut cursor: Option<String> = None;
            for page in 0..plan.max_pages {
                let payload = graph
                    .get_json(
                        &endpoint,
                        &issue_page_query(level, plan.page_size, cursor.as_deref()),
                    )
                    .await?;
                let data = payload
                    .get("data")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        PublicError::invalid_upstream("Meta returned an unexpected object list")
                    })?;
                if data.len() > usize::from(plan.page_size) {
                    return Err(PublicError::invalid_upstream(
                        "Meta returned more objects than requested",
                    ));
                }
                for raw in data {
                    let raw = raw.as_object().ok_or_else(|| {
                        PublicError::invalid_upstream("Meta returned an invalid object")
                    })?;
                    scan.objects_scanned += 1;
                    if let Some(object) = flagged_object(level, raw)? {
                        scan.objects_flagged += 1;
                        if objects.len() < plan.max_results {
                            objects.push(object);
                        } else {
                            results_truncated = true;
                        }
                    }
                }
                cursor = next_page_cursor(&payload)?;
                if cursor.is_none() {
                    break;
                }
                if page + 1 == plan.max_pages {
                    scan.more_pages = true;
                }
            }
            scanned.push(scan);
        }
        Ok::<_, PublicError>(DeliveryIssueReport {
            ad_account_id: plan.account,
            objects,
            scanned,
            results_truncated,
        })
    }
    .await;
    match result {
        Ok(report) => ToolResponse::success(report),
        Err(error) => ToolResponse::error(error),
    }
}

// ---- Performance trend ------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrendGranularity {
    Daily,
    Weekly,
}

impl TrendGranularity {
    const fn days(self) -> u16 {
        match self {
            Self::Daily => 1,
            Self::Weekly => 7,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrendMetric {
    Spend,
    Impressions,
    Clicks,
    Ctr,
    Cpc,
    Cpm,
}

impl TrendMetric {
    const ALL: [Self; 6] = [
        Self::Spend,
        Self::Impressions,
        Self::Clicks,
        Self::Ctr,
        Self::Cpc,
        Self::Cpm,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Spend => "spend",
            Self::Impressions => "impressions",
            Self::Clicks => "clicks",
            Self::Ctr => "ctr",
            Self::Cpc => "cpc",
            Self::Cpm => "cpm",
        }
    }
}

/// Compare an object's current window with the previous window of equal length.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadPerformanceTrendInput {
    /// Numeric account (`act_` allowed), campaign, ad-set or ad ID. Results stay at this object's level.
    pub object_id: String,
    /// Days in each window, 1 through 90. Defaults to 7.
    #[schemars(range(min = 1, max = 90))]
    pub window_days: Option<u16>,
    /// Last day of the current window (YYYY-MM-DD), up to today. Defaults to yesterday (UTC).
    pub end_date: Option<String>,
    /// `daily` (default) or `weekly` buckets. Weekly needs window_days to be a multiple of 7.
    pub granularity: Option<TrendGranularity>,
    /// Metrics to compare. Defaults to spend, impressions, clicks, ctr, cpc and cpm.
    #[schemars(length(min = 1, max = 6))]
    pub metrics: Option<Vec<TrendMetric>>,
    /// Action types to count as results, e.g. `lead`, `purchase` or
    /// `onsite_conversion.messaging_conversation_started_7d`. Each adds `actions:<type>`
    /// and `cost_per_action:<type>`. At most 10.
    #[schemars(length(min = 1, max = 10), inner(length(min = 1, max = 128)))]
    pub action_types: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PerformanceTrend {
    pub object_id: String,
    pub granularity: TrendGranularity,
    pub current: TrendWindow,
    pub previous: TrendWindow,
    /// Current versus previous window, in the requested metric order.
    pub changes: Vec<MetricChange>,
    /// One point per bucket Meta reported, oldest first. Buckets without delivery are absent.
    pub series: Vec<TrendPoint>,
    #[serde(skip_serializing_if = "is_false")]
    pub series_truncated: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TrendWindow {
    pub since: String,
    pub until: String,
    /// Window totals. Ratios (ctr, cpc, cpm, cost_per_action) are recomputed from the
    /// summed spend, clicks, impressions and actions; a ratio without a denominator is absent.
    pub totals: BTreeMap<String, f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MetricChange {
    pub metric: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<f64>,
    /// Percent change from the previous window; absent when the previous value is zero or missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_percent: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrendWindowName {
    Previous,
    Current,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TrendPoint {
    pub date_start: String,
    pub date_stop: String,
    pub window: TrendWindowName,
    pub values: BTreeMap<String, f64>,
}

#[derive(Debug, PartialEq)]
struct TrendPlan {
    endpoint: String,
    object_id: String,
    granularity: TrendGranularity,
    metrics: Vec<TrendMetric>,
    action_types: Vec<String>,
    previous_since: i64,
    current_since: i64,
    until: i64,
    limit: u16,
    query: Vec<(String, String)>,
}

fn valid_action_type(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TOKEN_CHARS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
}

fn trend_plan(input: &ReadPerformanceTrendInput, today: i64) -> Result<TrendPlan, PublicError> {
    let object_id = insights::normalize_object_id(&input.object_id).ok_or_else(|| {
        invalid(
            "object_id must be a numeric Meta object ID",
            "Use a numeric account, campaign, ad-set or ad ID; account IDs may use act_",
        )
    })?;
    let window_days = input.window_days.unwrap_or(DEFAULT_WINDOW_DAYS);
    if !(1..=MAX_WINDOW_DAYS).contains(&window_days) {
        return Err(invalid(
            "window_days must be between 1 and 90",
            "Choose a shorter comparison window",
        ));
    }
    let granularity = input.granularity.unwrap_or(TrendGranularity::Daily);
    if !window_days.is_multiple_of(granularity.days()) {
        return Err(invalid(
            "Weekly buckets need window_days to be a multiple of 7",
            "Use window_days such as 7, 14 or 28, or daily granularity",
        ));
    }
    let until = match &input.end_date {
        Some(value) => date_input(value, "end_date")?,
        None => today - 1,
    };
    if until > today {
        return Err(invalid(
            "end_date cannot be in the future",
            "Use today or an earlier date",
        ));
    }
    let metrics = match &input.metrics {
        Some(metrics) if metrics.is_empty() => {
            return Err(invalid(
                "metrics must name at least one metric",
                "Omit metrics for the default set",
            ));
        }
        Some(metrics) => {
            let mut unique = Vec::with_capacity(metrics.len());
            for metric in metrics {
                if !unique.contains(metric) {
                    unique.push(*metric);
                }
            }
            unique
        }
        None => TrendMetric::ALL.to_vec(),
    };
    let mut action_types = Vec::new();
    if let Some(types) = &input.action_types {
        if types.is_empty() || types.len() > MAX_ACTION_TYPES {
            return Err(invalid(
                "action_types must contain 1 through 10 entries",
                "Track only the result actions that matter",
            ));
        }
        for action_type in types {
            let action_type = action_type.trim();
            if !valid_action_type(action_type) {
                return Err(invalid(
                    "action_types contains an invalid action type",
                    "Use Meta action types such as lead, purchase or offsite_conversion.fb_pixel_purchase",
                ));
            }
            if !action_types.iter().any(|known| known == action_type) {
                action_types.push(action_type.to_owned());
            }
        }
    }

    let window = i64::from(window_days);
    let current_since = until - window + 1;
    let previous_since = current_since - window;
    let limit = window_days * 2 / granularity.days();
    let mut fields = String::from("date_start,date_stop,spend,impressions,clicks");
    if !action_types.is_empty() {
        fields.push_str(",actions");
    }
    let time_range = serde_json::json!({
        "since": format_day(previous_since),
        "until": format_day(until),
    })
    .to_string();
    let query = vec![
        ("fields".to_owned(), fields),
        ("time_range".to_owned(), time_range),
        ("time_increment".to_owned(), granularity.days().to_string()),
        ("limit".to_owned(), limit.to_string()),
    ];
    Ok(TrendPlan {
        endpoint: format!("{object_id}/insights"),
        object_id,
        granularity,
        metrics,
        action_types,
        previous_since,
        current_since,
        until,
        limit,
        query,
    })
}

#[derive(Debug, Default, Clone, Copy)]
struct Sums {
    spend: f64,
    impressions: f64,
    clicks: f64,
}

fn parse_metric(value: Option<&String>) -> f64 {
    value
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

fn round(value: f64, decimals: i32) -> f64 {
    let factor = 10_f64.powi(decimals);
    (value * factor).round() / factor
}

fn ratio(numerator: f64, denominator: f64, scale: f64) -> Option<f64> {
    (denominator > 0.0).then(|| round(numerator / denominator * scale, 4))
}

fn metric_values(sums: Sums, actions: &[f64], plan: &TrendPlan) -> BTreeMap<String, f64> {
    let mut values = BTreeMap::new();
    for metric in &plan.metrics {
        let value = match metric {
            TrendMetric::Spend => Some(round(sums.spend, 2)),
            TrendMetric::Impressions => Some(sums.impressions),
            TrendMetric::Clicks => Some(sums.clicks),
            TrendMetric::Ctr => ratio(sums.clicks, sums.impressions, 100.0),
            TrendMetric::Cpc => ratio(sums.spend, sums.clicks, 1.0),
            TrendMetric::Cpm => ratio(sums.spend, sums.impressions, 1_000.0),
        };
        if let Some(value) = value {
            values.insert(metric.name().to_owned(), value);
        }
    }
    for (action_type, count) in plan.action_types.iter().zip(actions) {
        values.insert(format!("actions:{action_type}"), *count);
        if let Some(cost) = ratio(sums.spend, *count, 1.0) {
            values.insert(format!("cost_per_action:{action_type}"), cost);
        }
    }
    values
}

fn row_actions(row: &InsightRow, action_types: &[String]) -> Vec<f64> {
    action_types
        .iter()
        .map(|action_type| {
            row.actions
                .iter()
                .flatten()
                .filter(|metric| &metric.action_type == action_type)
                .map(|metric| parse_metric(metric.value.as_ref()))
                .sum()
        })
        .collect()
}

fn metric_order(plan: &TrendPlan) -> Vec<String> {
    let mut order = plan
        .metrics
        .iter()
        .map(|metric| metric.name().to_owned())
        .collect::<Vec<_>>();
    for action_type in &plan.action_types {
        order.push(format!("actions:{action_type}"));
        order.push(format!("cost_per_action:{action_type}"));
    }
    order
}

fn build_trend(plan: &TrendPlan, payload: Value) -> Result<PerformanceTrend, PublicError> {
    let page = insights::normalize_page(payload, usize::from(plan.limit))?;
    let mut totals = [Sums::default(); 2];
    let mut action_totals = [
        vec![0.0; plan.action_types.len()],
        vec![0.0; plan.action_types.len()],
    ];
    let mut series = Vec::with_capacity(page.rows.len());
    for row in &page.rows {
        let start = row
            .date_start
            .as_deref()
            .and_then(parse_day)
            .ok_or_else(|| PublicError::invalid_upstream("Meta returned a row without dates"))?;
        let stop = row
            .date_stop
            .as_deref()
            .and_then(parse_day)
            .unwrap_or(start);
        if start < plan.previous_since || start > plan.until {
            return Err(PublicError::invalid_upstream(
                "Meta returned a row outside the requested dates",
            ));
        }
        let (slot, window) = if start >= plan.current_since {
            (1, TrendWindowName::Current)
        } else {
            (0, TrendWindowName::Previous)
        };
        let sums = Sums {
            spend: parse_metric(row.spend.as_ref()),
            impressions: parse_metric(row.impressions.as_ref()),
            clicks: parse_metric(row.clicks.as_ref()),
        };
        let actions = row_actions(row, &plan.action_types);
        totals[slot].spend += sums.spend;
        totals[slot].impressions += sums.impressions;
        totals[slot].clicks += sums.clicks;
        for (total, count) in action_totals[slot].iter_mut().zip(&actions) {
            *total += count;
        }
        series.push(TrendPoint {
            date_start: format_day(start),
            date_stop: format_day(stop),
            window,
            values: metric_values(sums, &actions, plan),
        });
    }
    series.sort_by(|left, right| left.date_start.cmp(&right.date_start));
    let previous = metric_values(totals[0], &action_totals[0], plan);
    let current = metric_values(totals[1], &action_totals[1], plan);
    let changes = metric_order(plan)
        .into_iter()
        .map(|metric| {
            let now = current.get(&metric).copied();
            let before = previous.get(&metric).copied();
            let change_percent = match (now, before) {
                (Some(now), Some(before)) if before != 0.0 => {
                    Some(round((now - before) / before * 100.0, 2))
                }
                _ => None,
            };
            MetricChange {
                metric,
                current: now,
                previous: before,
                change_percent,
            }
        })
        .collect();
    Ok(PerformanceTrend {
        object_id: plan.object_id.clone(),
        granularity: plan.granularity,
        current: TrendWindow {
            since: format_day(plan.current_since),
            until: format_day(plan.until),
            totals: current,
        },
        previous: TrendWindow {
            since: format_day(plan.previous_since),
            until: format_day(plan.current_since - 1),
            totals: previous,
        },
        changes,
        series,
        series_truncated: page.next_cursor.is_some(),
    })
}

pub(crate) async fn read_performance_trend(
    graph: &GraphClient,
    input: ReadPerformanceTrendInput,
    today: i64,
) -> ToolResponse<PerformanceTrend> {
    let result = async {
        let plan = trend_plan(&input, today)?;
        let payload = graph.get_json(&plan.endpoint, &plan.query).await?;
        build_trend(&plan, payload)
    }
    .await;
    match result {
        Ok(trend) => ToolResponse::success(trend),
        Err(error) => ToolResponse::error(error),
    }
}

// ---- Tools ------------------------------------------------------------------------

#[tool_router(router = diagnostics_router, vis = "pub(crate)")]
impl MetaAdsServer {
    #[tool(
        name = "read_opportunity_score",
        description = "Read an ad account's opportunity score (0-100) and, optionally, its daily history for up to 45 days with the per-campaign reasons behind each change. Use list_recommendations for the recommendations that raise the score.",
        annotations(
            title = "Read Meta opportunity score",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_opportunity_score(
        &self,
        Parameters(input): Parameters<ReadOpportunityScoreInput>,
    ) -> Result<Json<ToolResponse<OpportunityScore>>, Json<ToolResponse<OpportunityScore>>> {
        let today = match today_utc() {
            Ok(today) => today,
            Err(error) => return ToolResponse::error(error).into_mcp_result(),
        };
        read_opportunity_score(&self.graph, input, today)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_delivery_issues",
        description = "Scan an ad account's campaigns, ad sets and ads (deleted and archived skipped, bounded pages) and return only those Meta flags: issues_info entries, ad review disapproval reasons, or DISAPPROVED/WITH_ISSUES status.",
        annotations(
            title = "List Meta delivery issues",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_delivery_issues(
        &self,
        Parameters(input): Parameters<ListDeliveryIssuesInput>,
    ) -> Result<Json<ToolResponse<DeliveryIssueReport>>, Json<ToolResponse<DeliveryIssueReport>>>
    {
        list_delivery_issues(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_performance_trend",
        description = "Compare an object's current window with the previous one of equal length: daily or weekly series plus totals and percent change for spend, impressions, clicks, ctr, cpc, cpm and chosen result actions.",
        annotations(
            title = "Read Meta performance trend",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_performance_trend(
        &self,
        Parameters(input): Parameters<ReadPerformanceTrendInput>,
    ) -> Result<Json<ToolResponse<PerformanceTrend>>, Json<ToolResponse<PerformanceTrend>>> {
        let today = match today_utc() {
            Ok(today) => today,
            Err(error) => return ToolResponse::error(error).into_mcp_result(),
        };
        read_performance_trend(&self.graph, input, today)
            .await
            .into_mcp_result()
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

    use super::*;
    use crate::config::MetaConfig;

    fn day(value: &str) -> i64 {
        parse_day(value).unwrap()
    }

    fn from_json<T: serde::de::DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).unwrap()
    }

    fn query_value<'a>(query: &'a [(String, String)], key: &str) -> Option<&'a str> {
        query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    async fn scripted_graph(
        responses: Vec<String>,
    ) -> (GraphClient, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::with_capacity(responses.len());
            for body in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                requests.push(read_request(&mut socket).await);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
            if request.windows(4).any(|part| part == b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8(request).unwrap()
    }

    fn request_line(request: &str) -> String {
        let line = request.lines().next().unwrap();
        let target = line.split(' ').nth(1).unwrap();
        decode(target)
    }

    fn decode(raw: &str) -> String {
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'%' if index + 2 < bytes.len() => {
                    let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap();
                    out.push(u8::from_str_radix(hex, 16).unwrap());
                    index += 3;
                }
                b'+' => {
                    out.push(b' ');
                    index += 1;
                }
                byte => {
                    out.push(byte);
                    index += 1;
                }
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn converts_calendar_days_both_ways() {
        assert_eq!(day("1970-01-01"), 0);
        assert_eq!(day("2026-03-01") - day("2026-02-28"), 1);
        assert_eq!(day("2024-03-01") - day("2024-02-28"), 2);
        assert_eq!(day("2027-01-01") - day("2026-12-31"), 1);
        for value in ["2026-01-01", "2024-02-29", "2026-12-31", "2000-03-01"] {
            assert_eq!(format_day(day(value)), value);
        }
        assert!(parse_day("2026-02-30").is_none());
        assert!(parse_day("26-1-1").is_none());
    }

    #[test]
    fn plans_opportunity_score_history_within_meta_limits() {
        let today = day("2026-12-03");
        let input = |value: Value| -> ReadOpportunityScoreInput {
            let mut base = json!({"ad_account_id": "act_42"});
            for (key, field) in value.as_object().unwrap() {
                base[key] = field.clone();
            }
            from_json(base)
        };
        assert_eq!(history_request(&input(json!({})), today).unwrap(), None);
        assert_eq!(
            history_request(&input(json!({"include_history": true})), today).unwrap(),
            Some(HistoryRequest {
                from_date: "2026-11-17".into(),
                to_date: "2026-12-01".into(),
                reasons: false,
            })
        );
        assert_eq!(
            history_request(
                &input(json!({"from_date": "2026-10-20", "to_date": "2026-12-02", "include_reasons": true})),
                today
            )
            .unwrap(),
            Some(HistoryRequest {
                from_date: "2026-10-20".into(),
                to_date: "2026-12-02".into(),
                reasons: true,
            })
        );
        for bad in [
            json!({"include_history": false, "from_date": "2026-11-01"}),
            json!({"to_date": "2026-12-03"}),
            json!({"from_date": "2026-11-30", "to_date": "2026-11-01"}),
            json!({"from_date": "2026-10-01", "to_date": "2026-12-01"}),
            json!({"from_date": "2026-13-01"}),
        ] {
            assert!(
                history_request(&input(bad.clone()), today).is_err(),
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn reads_score_and_bounded_history_from_graph() {
        let history = json!({"data": [
            {"date": "2026-11-30", "opportunity_score": "88"},
            {"date": "2026-12-01", "opportunity_score": "90", "changelog": [{
                "campaign_id": "12345",
                "score_change": "+2",
                "campaign_details": [{
                    "ad_object_id": "1001",
                    "ad_object_type": "ad_set",
                    "budget_then": "5000",
                    "budget_now": "6000",
                    "eligible_recommendation_types_then": ["advantage_plus_audience"],
                    "applied_recommendation_types_now": ["advantage_plus_audience", {"bad": 1}],
                    "url": "https://adsmanager.example/private"
                }]
            }]}
        ]});
        let (graph, server) = scripted_graph(vec![
            json!({"id": "act_42", "opportunity_score": 78}).to_string(),
            history.to_string(),
        ])
        .await;
        let response = read_opportunity_score(
            &graph,
            from_json(json!({
                "ad_account_id": "42",
                "from_date": "2026-11-30",
                "to_date": "2026-12-01",
                "include_reasons": true
            })),
            day("2026-12-03"),
        )
        .await;
        let ToolResponse::Success { data } = response else {
            panic!("score read should succeed");
        };
        assert_eq!(data.ad_account_id, "act_42");
        assert_eq!(data.opportunity_score, Some(78.0));
        let history = data.history.unwrap();
        assert_eq!(history.days.len(), 2);
        assert_eq!(history.days[1].opportunity_score, Some(90.0));
        let change = &history.days[1].changes.as_ref().unwrap()[0];
        assert_eq!(change.campaign_id.as_deref(), Some("12345"));
        assert_eq!(change.score_change.as_deref(), Some("+2"));
        let detail = &change.details[0];
        assert_eq!(detail.ad_object_type.as_deref(), Some("ad_set"));
        assert_eq!(
            detail.applied_recommendation_types_now,
            ["advantage_plus_audience"]
        );
        assert!(
            !serde_json::to_string(&history)
                .unwrap()
                .contains("adsmanager")
        );

        let requests = server.await.unwrap();
        let first = request_line(&requests[0]);
        assert!(first.starts_with("/act_42?"), "{first}");
        assert!(first.contains("fields=opportunity_score"));
        let second = request_line(&requests[1]);
        assert!(second.starts_with("/act_42/opportunity_score_history?"));
        assert!(second.contains("from_date=2026-11-30"));
        assert!(second.contains("to_date=2026-12-01"));
        assert!(second.contains("get_reason=true"));
    }

    #[tokio::test]
    async fn score_read_without_history_makes_one_call_and_rejects_bad_scores() {
        let (graph, server) = scripted_graph(vec![json!({"id": "act_42"}).to_string()]).await;
        let ToolResponse::Success { data } = read_opportunity_score(
            &graph,
            from_json(json!({"ad_account_id": "act_42"})),
            day("2026-12-03"),
        )
        .await
        else {
            panic!("a missing score is not an error");
        };
        assert!(data.opportunity_score.is_none() && data.history.is_none());
        assert_eq!(server.await.unwrap().len(), 1);

        assert!(parse_score(&json!({"opportunity_score": 140})).is_err());
        assert!(parse_score(&json!({"opportunity_score": "abc"})).is_err());
        assert_eq!(
            parse_score(&json!({"opportunity_score": "61.5"})).unwrap(),
            Some(61.5)
        );
    }

    #[test]
    fn validates_issue_scan_bounds_and_levels() {
        let plan = issue_scan_plan(&from_json(json!({
            "ad_account_id": "42",
            "levels": ["ad", "campaign", "ad"]
        })))
        .unwrap();
        assert_eq!(plan.account, "act_42");
        assert_eq!(
            plan.levels,
            [DiagnosticLevel::Campaign, DiagnosticLevel::Ad]
        );
        assert_eq!(
            (plan.page_size, plan.max_pages, plan.max_results),
            (50, 4, 100)
        );
        for bad in [
            json!({"ad_account_id": "abc"}),
            json!({"ad_account_id": "42", "levels": []}),
            json!({"ad_account_id": "42", "page_size": 0}),
            json!({"ad_account_id": "42", "page_size": 101}),
            json!({"ad_account_id": "42", "max_pages": 11}),
            json!({"ad_account_id": "42", "max_results": 201}),
        ] {
            assert!(
                issue_scan_plan(&from_json::<ListDeliveryIssuesInput>(bad.clone())).is_err(),
                "{bad}"
            );
        }
        let query = issue_page_query(DiagnosticLevel::Ad, 25, Some("CUR"));
        assert_eq!(query_value(&query, "fields"), Some(AD_ISSUE_FIELDS));
        assert_eq!(query_value(&query, "after"), Some("CUR"));
        let statuses: Vec<String> =
            serde_json::from_str(query_value(&query, "effective_status").unwrap()).unwrap();
        assert!(statuses.contains(&"WITH_ISSUES".to_owned()));
        assert!(!statuses.iter().any(|s| s == "DELETED" || s == "ARCHIVED"));
    }

    #[test]
    fn keeps_only_flagged_objects() {
        let healthy =
            json!({"id": "1", "name": "ok", "effective_status": "ACTIVE", "issues_info": []});
        assert!(
            flagged_object(DiagnosticLevel::Ad, healthy.as_object().unwrap())
                .unwrap()
                .is_none()
        );
        let disapproved = json!({"id": "2", "effective_status": "DISAPPROVED"});
        assert!(
            flagged_object(DiagnosticLevel::Ad, disapproved.as_object().unwrap())
                .unwrap()
                .is_some()
        );
        let long = "x".repeat(MAX_MESSAGE_CHARS + 5);
        let flagged = json!({
            "id": "3", "name": "Ad 3", "campaign_id": "7", "adset_id": "8",
            "effective_status": "ACTIVE", "configured_status": "ACTIVE",
            "issues_info": [{"error_code": 1815869, "error_type": "SOFT_ERROR", "level": "AD",
                             "error_summary": "Ad limited", "error_message": long, "mid": "abc-1"}, {}],
            "ad_review_feedback": {
                "global": {"Circumventing systems": "Your ad was rejected"},
                "placement_specific": {"instagram": {"Text": "Too much text"}, "facebook": {}}
            }
        });
        let object = flagged_object(DiagnosticLevel::Ad, flagged.as_object().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(object.issues.len(), 1);
        assert_eq!(object.issues[0].error_code, Some(1_815_869));
        assert_eq!(object.issues[0].mid.as_deref(), Some("abc-1"));
        assert!(object.content_truncated);
        let feedback = object.review_feedback.unwrap();
        assert_eq!(
            feedback.global["Circumventing systems"],
            "Your ad was rejected"
        );
        assert_eq!(
            feedback.placement_specific["instagram"]["Text"],
            "Too much text"
        );
        assert!(!feedback.placement_specific.contains_key("facebook"));
        assert!(
            flagged_object(
                DiagnosticLevel::Ad,
                json!({"name": "no id"}).as_object().unwrap()
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn scans_pages_per_level_and_reports_remaining_pages() {
        let campaigns = json!({"data": [
            {"id": "10", "name": "C", "effective_status": "WITH_ISSUES",
             "issues_info": [{"error_code": 2490, "error_summary": "Billing"}]},
            {"id": "11", "name": "OK", "effective_status": "ACTIVE"}
        ]});
        let ads_page_1 = json!({
            "data": [{"id": "30", "effective_status": "ACTIVE"}],
            "paging": {"cursors": {"after": "A1"}, "next": "https://graph.example/next"}
        });
        let ads_page_2 = json!({
            "data": [{"id": "31", "effective_status": "DISAPPROVED", "campaign_id": "10", "adset_id": "20",
                      "ad_review_feedback": {"global": {"ADULT_CONTENT": "Not allowed"}}}],
            "paging": {"cursors": {"after": "A2"}, "next": "https://graph.example/next2"}
        });
        let (graph, server) = scripted_graph(vec![
            campaigns.to_string(),
            ads_page_1.to_string(),
            ads_page_2.to_string(),
        ])
        .await;
        let response = list_delivery_issues(
            &graph,
            from_json(json!({"ad_account_id": "act_42", "levels": ["campaign", "ad"], "max_pages": 2, "page_size": 10})),
        )
        .await;
        let ToolResponse::Success { data } = response else {
            panic!("scan should succeed");
        };
        assert_eq!(
            data.objects
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            ["10", "31"]
        );
        assert_eq!(
            data.objects[1].review_feedback.as_ref().unwrap().global["ADULT_CONTENT"],
            "Not allowed"
        );
        assert_eq!(data.scanned[0].objects_scanned, 2);
        assert!(!data.scanned[0].more_pages);
        assert_eq!(
            (
                data.scanned[1].objects_scanned,
                data.scanned[1].objects_flagged
            ),
            (2, 1)
        );
        assert!(data.scanned[1].more_pages);

        let requests = server.await.unwrap();
        let lines = requests.iter().map(|r| request_line(r)).collect::<Vec<_>>();
        assert!(lines[0].starts_with("/act_42/campaigns?"));
        assert!(lines[0].contains(CAMPAIGN_ISSUE_FIELDS));
        assert!(lines[1].starts_with("/act_42/ads?"));
        assert!(!lines[1].contains("after="));
        assert!(lines[2].contains("after=A1"));
        assert!(lines[2].contains("limit=10"));
    }

    fn trend_input(value: Value) -> ReadPerformanceTrendInput {
        from_json(value)
    }

    #[test]
    fn plans_equal_windows_and_validates_trend_input() {
        let today = day("2026-12-03");
        let plan = trend_plan(&trend_input(json!({"object_id": "act_42"})), today).unwrap();
        assert_eq!(plan.endpoint, "act_42/insights");
        assert_eq!(format_day(plan.until), "2026-12-02");
        assert_eq!(format_day(plan.current_since), "2026-11-26");
        assert_eq!(format_day(plan.previous_since), "2026-11-19");
        assert_eq!(plan.limit, 14);
        assert_eq!(
            query_value(&plan.query, "time_range"),
            Some(r#"{"since":"2026-11-19","until":"2026-12-02"}"#)
        );
        assert_eq!(query_value(&plan.query, "time_increment"), Some("1"));
        assert_eq!(
            query_value(&plan.query, "fields"),
            Some("date_start,date_stop,spend,impressions,clicks")
        );
        assert!(query_value(&plan.query, "level").is_none());

        let weekly = trend_plan(
            &trend_input(
                json!({"object_id": "120", "window_days": 28, "granularity": "weekly",
                                "end_date": "2026-11-30", "action_types": ["lead", "lead"],
                                "metrics": ["spend", "spend", "cpm"]}),
            ),
            today,
        )
        .unwrap();
        assert_eq!(weekly.limit, 8);
        assert_eq!(weekly.action_types, ["lead"]);
        assert_eq!(weekly.metrics, [TrendMetric::Spend, TrendMetric::Cpm]);
        assert_eq!(query_value(&weekly.query, "time_increment"), Some("7"));
        assert!(
            query_value(&weekly.query, "fields")
                .unwrap()
                .ends_with(",actions")
        );

        for bad in [
            json!({"object_id": "abc"}),
            json!({"object_id": "1", "window_days": 0}),
            json!({"object_id": "1", "window_days": 91}),
            json!({"object_id": "1", "window_days": 10, "granularity": "weekly"}),
            json!({"object_id": "1", "end_date": "2026-12-04"}),
            json!({"object_id": "1", "metrics": []}),
            json!({"object_id": "1", "action_types": ["lead;drop"]}),
            json!({"object_id": "1", "action_types": []}),
        ] {
            assert!(
                trend_plan(&trend_input(bad.clone()), today).is_err(),
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn compares_windows_and_recomputes_ratios_from_sums() {
        let rows = json!({"data": [
            {"date_start": "2026-11-28", "date_stop": "2026-11-28", "spend": "30", "impressions": "3000", "clicks": "60",
             "actions": [{"action_type": "lead", "value": "6"}, {"action_type": "link_click", "value": "50"}]},
            {"date_start": "2026-11-27", "date_stop": "2026-11-27", "spend": "10", "impressions": "1000", "clicks": "10",
             "actions": [{"action_type": "lead", "value": "1"}]},
            {"date_start": "2026-11-29", "date_stop": "2026-11-29", "spend": "50", "impressions": "4000", "clicks": "40",
             "actions": [{"action_type": "lead", "value": "10"}]}
        ]});
        let (graph, server) = scripted_graph(vec![rows.to_string()]).await;
        let response = read_performance_trend(
            &graph,
            trend_input(
                json!({"object_id": "120", "window_days": 2, "end_date": "2026-11-30",
                               "action_types": ["lead"]}),
            ),
            day("2026-12-03"),
        )
        .await;
        let ToolResponse::Success { data } = response else {
            panic!("trend should succeed");
        };
        assert_eq!(
            (data.previous.since.as_str(), data.previous.until.as_str()),
            ("2026-11-27", "2026-11-28")
        );
        assert_eq!(
            (data.current.since.as_str(), data.current.until.as_str()),
            ("2026-11-29", "2026-11-30")
        );
        assert_eq!(data.previous.totals["spend"], 40.0);
        assert_eq!(data.previous.totals["ctr"], 1.75);
        assert_eq!(data.previous.totals["cpc"], round(40.0 / 70.0, 4));
        assert_eq!(data.previous.totals["actions:lead"], 7.0);
        assert_eq!(data.current.totals["cpm"], 12.5);
        assert_eq!(data.current.totals["cost_per_action:lead"], 5.0);
        let spend = data.changes.iter().find(|c| c.metric == "spend").unwrap();
        assert_eq!(spend.change_percent, Some(25.0));
        let leads = data
            .changes
            .iter()
            .find(|c| c.metric == "actions:lead")
            .unwrap();
        assert_eq!(
            leads.change_percent,
            Some(round((10.0 - 7.0) / 7.0 * 100.0, 2))
        );
        assert_eq!(
            data.series
                .iter()
                .map(|p| p.date_start.as_str())
                .collect::<Vec<_>>(),
            ["2026-11-27", "2026-11-28", "2026-11-29"]
        );
        assert!(matches!(data.series[2].window, TrendWindowName::Current));
        assert!(!data.series_truncated);

        let request = request_line(&server.await.unwrap()[0]);
        assert!(request.starts_with("/120/insights?"));
        assert!(request.contains(r#"time_range={"since":"2026-11-27","until":"2026-11-30"}"#));
        assert!(request.contains("time_increment=1"));
        assert!(request.contains("limit=4"));
    }

    #[test]
    fn empty_windows_have_zero_totals_and_no_ratios_or_change() {
        let plan = trend_plan(
            &trend_input(json!({"object_id": "1", "end_date": "2026-11-30"})),
            day("2026-12-03"),
        )
        .unwrap();
        let trend = build_trend(&plan, json!({"data": []})).unwrap();
        assert_eq!(trend.current.totals["spend"], 0.0);
        assert!(!trend.current.totals.contains_key("ctr"));
        assert!(trend.changes.iter().all(|c| c.change_percent.is_none()));
        assert!(
            build_trend(
                &plan,
                json!({"data": [{"date_start": "2026-01-01", "date_stop": "2026-01-01"}]})
            )
            .is_err()
        );
    }
}
