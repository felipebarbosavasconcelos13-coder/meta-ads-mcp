// SPDX-License-Identifier: AGPL-3.0-only

//! One-step Instagram post boost (`boost_instagram_post`).
//!
//! Creates a Meta Ads delivery chain for an existing organic Instagram post:
//! campaign -> ad set -> ad creative (`source_instagram_media_id` +
//! `instagram_user_id`, with optional `object_id` and `call_to_action`) -> ad.
//! Every created delivery object defaults to `PAUSED`.
//!
//! Reuses [`crate::campaign_mutations::create_campaign`],
//! [`crate::adset_mutations::create_ad_set`], and
//! [`crate::ad_mutations::create_ad`] directly. Step 3 posts to
//! `/{ad_account_id}/adcreatives` directly so `instagram_user_id`, optional
//! `object_id`, and optional `call_to_action` are sent per Marketing API v27.
//! On mid-flow failure, returns the already-created IDs and failed step without
//! attempting automatic rollback.

use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::Url;
use rmcp::{
    Json,
    handler::server::wrapper::Parameters,
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ad_mutations::{AdCreateStatus, CreateAdInput, create_ad},
    adset_mutations::{
        AdSetBillingEvent, AdSetCreateStatus, AdSetDestinationType, AdSetOptimizationGoal,
        CreateAdSetBudget, CreateAdSetInput, create_ad_set,
    },
    audience_estimate::{
        AudienceEstimateTargeting, EstimateGeoLocations, PublisherPlatform, TargetingAutomation,
    },
    bounded_json::credential_value,
    campaign_mutations::{
        CampaignBudget, CampaignCreateStatus, CampaignObjective, CreateCampaignInput,
        create_campaign,
    },
    error::{PublicError, ToolResponse},
    graph::GraphClient,
    meta_ids::{
        ad_account as normalize_ad_account_id, numeric_owned as normalize_numeric_id,
        numeric_value as normalize_numeric_value,
    },
    mutation_plan::APPLY_ACKNOWLEDGEMENT,
    mutation_result::{ambiguous_mutation_result, mutation_error_without_blind_retry},
    server::MetaAdsServer,
};

const MAX_BASE_NAME_CHARS: usize = 220;
const MAX_DURATION_DAYS: u16 = 365;
const SECONDS_PER_DAY: u64 = 86_400;
const MAX_UNIX_TIME: u64 = 4_102_444_800; // 2100-01-01T00:00:00Z
const MAX_COUNTRIES: usize = 250;
const MAX_URL_CHARS: usize = 4_096;
const MAX_URL_TAGS_CHARS: usize = 2_048;
const MAX_NESTED_SPEC_BYTES: usize = 64 * 1024;
const MAX_BUDGET_MINOR_UNITS: u64 = i64::MAX as u64;

/// Boost an existing organic Instagram post in one call: creates campaign,
/// ad set, ad creative, and ad, all `PAUSED` by default. Non-atomic and
/// non-idempotent: on failure, already-created IDs are returned without
/// rollback. Setting `status=ACTIVE` requires `apply_acknowledgement`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoostInstagramPostInput {
    /// Numeric Meta ad-account ID, with or without the `act_` prefix.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Numeric Instagram professional-account ID (`instagram_user_id` in v27).
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub instagram_user_id: String,
    /// Numeric existing Instagram media ID (`source_instagram_media_id` in v27).
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub source_instagram_media_id: String,
    /// Optional numeric Facebook Page ID linked to the Instagram account
    /// (sent as `object_id` on the creative when provided).
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub page_id: Option<String>,
    /// Optional base name (1 through 220 plain characters) for the created
    /// campaign, ad set, creative, and ad. Defaults to `IG Boost <media_id>`.
    #[schemars(length(min = 1, max = 220))]
    pub name: Option<String>,
    /// Simple v27 outcome objective: `OUTCOME_ENGAGEMENT`, `OUTCOME_TRAFFIC`,
    /// or `OUTCOME_AWARENESS`.
    pub objective: BoostObjective,
    /// Ad-set budget (`daily` or `lifetime`) in account-currency minor units.
    pub budget: BoostBudget,
    /// Boost duration in whole days (1 through 365); computes `end_time`.
    #[schemars(range(min = 1, max = 365))]
    pub duration_days: u16,
    /// Optional UTC Unix start time, through 2100-01-01. Defaults to now when
    /// computing `end_time`.
    #[schemars(range(min = 1, max = 4_102_444_800_u64))]
    pub start_time: Option<u64>,
    /// One through 250 two-letter ISO country codes, e.g. `["BR"]` or `["US"]`.
    #[schemars(
        length(min = 1, max = 250),
        inner(length(min = 2, max = 2), regex(pattern = "^[A-Za-z]{2}$"))
    )]
    pub countries: Vec<String>,
    /// Optional minimum age (13 through 65).
    #[schemars(range(min = 13, max = 65))]
    pub age_min: Option<u8>,
    /// Optional maximum age (13 through 65).
    #[schemars(range(min = 13, max = 65))]
    pub age_max: Option<u8>,
    /// Optional genders: `1` (men) and/or `2` (women). Omit for all genders.
    #[schemars(length(min = 1, max = 2), inner(range(min = 1, max = 2)))]
    pub genders: Option<Vec<u8>>,
    /// Explicit Advantage+ audience setting (`targeting_automation.advantage_audience`).
    /// Defaults to `false`.
    pub advantage_audience: Option<bool>,
    /// Limit placements to Instagram (`publisher_platforms: ["instagram"]`).
    /// Defaults to `true`; set `false` for Meta automatic placements.
    pub instagram_only: Option<bool>,
    /// Optional call-to-action button and HTTPS destination link.
    /// For `OUTCOME_TRAFFIC`, omit it to optimize for Instagram profile visits
    /// (`instagram_only` must stay true), or provide it for website link clicks.
    pub call_to_action: Option<BoostCallToAction>,
    /// Optional query-string tags without a leading `?`; never include secrets.
    #[schemars(length(min = 1, max = 2048))]
    pub url_tags: Option<String>,
    /// Delivery status for the created campaign, ad set, and ad. Defaults to
    /// `PAUSED`. Passing `ACTIVE` requires `apply_acknowledgement`.
    #[serde(default)]
    #[schemars(default)]
    pub status: BoostStatus,
    /// Required when `status` is `ACTIVE`: exact phrase
    /// `APPLY_LIVE_META_ADS_CHANGES` after explicit operator approval.
    #[schemars(
        length(min = 27, max = 27),
        regex(pattern = "^APPLY_LIVE_META_ADS_CHANGES$")
    )]
    pub apply_acknowledgement: Option<String>,
}

/// Supported outcome-based campaign objectives for one-step Instagram boosting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum BoostObjective {
    #[serde(rename = "OUTCOME_ENGAGEMENT")]
    Engagement,
    #[serde(rename = "OUTCOME_TRAFFIC")]
    Traffic,
    #[serde(rename = "OUTCOME_AWARENESS")]
    Awareness,
}

impl BoostObjective {
    const fn to_campaign_objective(self) -> CampaignObjective {
        match self {
            Self::Engagement => CampaignObjective::Engagement,
            Self::Traffic => CampaignObjective::Traffic,
            Self::Awareness => CampaignObjective::Awareness,
        }
    }
}

/// Explicit budget mode for the created ad set.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BoostBudget {
    /// Daily ad-set budget in account-currency minor units.
    Daily {
        #[schemars(range(min = 1))]
        amount: u64,
    },
    /// Lifetime ad-set budget across `duration_days` in account-currency minor units.
    Lifetime {
        #[schemars(range(min = 1))]
        amount: u64,
    },
}

/// Delivery status applied to the created campaign, ad set, and ad.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BoostStatus {
    Active,
    #[default]
    Paused,
}

impl BoostStatus {
    const fn campaign_status(self) -> CampaignCreateStatus {
        match self {
            Self::Active => CampaignCreateStatus::Active,
            Self::Paused => CampaignCreateStatus::Paused,
        }
    }

    const fn ad_set_status(self) -> AdSetCreateStatus {
        match self {
            Self::Active => AdSetCreateStatus::Active,
            Self::Paused => AdSetCreateStatus::Paused,
        }
    }

    const fn ad_status(self) -> AdCreateStatus {
        match self {
            Self::Active => AdCreateStatus::Active,
            Self::Paused => AdCreateStatus::Paused,
        }
    }
}

/// Optional link call to action attached to the boosted Instagram post creative.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoostCallToAction {
    /// Call-to-action button from the bounded v27 link-CTA set.
    pub button: BoostCallToActionType,
    /// Public credential-free HTTPS destination URL.
    #[schemars(length(min = 1, max = 4096), url)]
    pub link_url: String,
}

/// Bounded v27 link call-to-action button types for boosted Instagram posts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BoostCallToActionType {
    AddToCart,
    ApplyNow,
    BookNow,
    BookTravel,
    BuyNow,
    ContactUs,
    DonateNow,
    Download,
    GetOffer,
    GetQuote,
    LearnMore,
    OrderNow,
    ShopNow,
    SignUp,
    Subscribe,
    WatchMore,
}

impl BoostCallToActionType {
    const fn as_str(self) -> &'static str {
        match self {
            Self::AddToCart => "ADD_TO_CART",
            Self::ApplyNow => "APPLY_NOW",
            Self::BookNow => "BOOK_NOW",
            Self::BookTravel => "BOOK_TRAVEL",
            Self::BuyNow => "BUY_NOW",
            Self::ContactUs => "CONTACT_US",
            Self::DonateNow => "DONATE_NOW",
            Self::Download => "DOWNLOAD",
            Self::GetOffer => "GET_OFFER",
            Self::GetQuote => "GET_QUOTE",
            Self::LearnMore => "LEARN_MORE",
            Self::OrderNow => "ORDER_NOW",
            Self::ShopNow => "SHOP_NOW",
            Self::SignUp => "SIGN_UP",
            Self::Subscribe => "SUBSCRIBE",
            Self::WatchMore => "WATCH_MORE",
        }
    }
}

/// Execution step in the four-step boost sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoostStep {
    Campaign,
    AdSet,
    Creative,
    Ad,
}

/// Details of the step that stopped the boost flow.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoostStepFailure {
    /// Step where execution failed; earlier created objects are left untouched.
    pub step: BoostStep,
    pub error: PublicError,
}

/// Outcome of `boost_instagram_post`, including partial IDs when a mid-flow
/// step fails.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoostInstagramPostResult {
    /// True when campaign, ad set, creative, and ad were all created.
    pub completed: bool,
    /// Configured delivery status applied to created delivery objects.
    pub status: BoostStatus,
    pub objective: BoostObjective,
    pub optimization_goal: AdSetOptimizationGoal,
    pub billing_event: AdSetBillingEvent,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_type: Option<AdSetDestinationType>,
    /// UTC Unix end time computed from `start_time` (or now) plus `duration_days`.
    pub end_time: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ad_set_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ad_creative_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ad_id: Option<String>,
    /// Present when a step failed; no automatic rollback is attempted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<BoostStepFailure>,
    /// Remaining steps skipped after `failed`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_attempted: Vec<BoostStep>,
}

#[derive(Debug, Serialize)]
struct RawCallToAction {
    #[serde(rename = "type")]
    kind: &'static str,
    value: RawCallToActionValue,
}

#[derive(Debug, Serialize)]
struct RawCallToActionValue {
    link: String,
}

#[derive(Debug, Clone, Copy)]
struct BoostSummary {
    status: BoostStatus,
    objective: BoostObjective,
    optimization_goal: AdSetOptimizationGoal,
    billing_event: AdSetBillingEvent,
    destination_type: Option<AdSetDestinationType>,
    end_time: u64,
}

#[derive(Debug)]
struct PreparedBoost {
    ad_account_id: String,
    summary: BoostSummary,
    start_time: Option<u64>,
    campaign_name: String,
    ad_set_name: String,
    ad_name: String,
    budget: CreateAdSetBudget,
    targeting: AudienceEstimateTargeting,
    creative_endpoint: String,
    creative_form: Vec<(String, String)>,
}

#[derive(Default)]
struct CreatedIds {
    campaign_id: Option<String>,
    ad_set_id: Option<String>,
    ad_creative_id: Option<String>,
    ad_id: Option<String>,
}

pub(crate) async fn boost_instagram_post(
    graph: &GraphClient,
    input: BoostInstagramPostInput,
) -> ToolResponse<BoostInstagramPostResult> {
    boost_instagram_post_at(graph, input, now_seconds()).await
}

async fn boost_instagram_post_at(
    graph: &GraphClient,
    input: BoostInstagramPostInput,
    now: u64,
) -> ToolResponse<BoostInstagramPostResult> {
    let prepared = match prepare_boost(&input, now) {
        Ok(prepared) => prepared,
        Err(error) => return ToolResponse::error(error),
    };
    execute_boost(graph, prepared).await
}

async fn execute_boost(
    graph: &GraphClient,
    prepared: PreparedBoost,
) -> ToolResponse<BoostInstagramPostResult> {
    let PreparedBoost {
        ad_account_id,
        summary,
        start_time,
        campaign_name,
        ad_set_name,
        ad_name,
        budget,
        targeting,
        creative_endpoint,
        creative_form,
    } = prepared;
    let mut created = CreatedIds::default();

    let campaign_response = create_campaign(
        graph,
        CreateCampaignInput {
            ad_account_id: ad_account_id.clone(),
            name: campaign_name,
            objective: summary.objective.to_campaign_objective(),
            budget: CampaignBudget::AdSetLevel {
                share_across_ad_sets: false,
            },
            status: Some(summary.status.campaign_status()),
            special_ad_categories: None,
            special_ad_category_countries: None,
            bid_strategy: None,
            spend_cap: None,
            is_pca_unified: None,
        },
    )
    .await;
    match campaign_response {
        ToolResponse::Success { data } => {
            created.campaign_id = Some(data.campaign_id);
        }
        // Nothing was created yet: a plain error is the whole story.
        ToolResponse::Error { error } => return ToolResponse::error(error),
    }

    let Some(campaign_id) = created.campaign_id.clone() else {
        return ToolResponse::error(PublicError::internal("missing campaign_id after step 1"));
    };

    let ad_set_response = create_ad_set(
        graph,
        CreateAdSetInput {
            ad_account_id: ad_account_id.clone(),
            campaign_id,
            name: ad_set_name,
            optimization_goal: summary.optimization_goal,
            billing_event: summary.billing_event,
            budget,
            targeting,
            status: summary.status.ad_set_status(),
            bid: None,
            start_time,
            end_time: Some(summary.end_time),
            promoted_object: None,
            destination_type: summary.destination_type,
            is_dynamic_creative: None,
            placement_soft_opt_out: None,
            attribution_spec: None,
            frequency_control_specs: None,
            dsa_beneficiary: None,
            dsa_payor: None,
            value_rule_set_id: None,
            value_rules_applied: None,
            adset_schedule: None,
        },
    )
    .await;
    match ad_set_response {
        ToolResponse::Success { data } => {
            created.ad_set_id = Some(data.ad_set_id);
        }
        ToolResponse::Error { error } => {
            return ToolResponse::success(partial_failure(
                summary,
                created,
                BoostStep::AdSet,
                error,
                &[BoostStep::Creative, BoostStep::Ad],
            ));
        }
    }

    match create_boost_creative(graph, &creative_endpoint, &creative_form).await {
        Ok(ad_creative_id) => {
            created.ad_creative_id = Some(ad_creative_id);
        }
        Err(error) => {
            return ToolResponse::success(partial_failure(
                summary,
                created,
                BoostStep::Creative,
                error,
                &[BoostStep::Ad],
            ));
        }
    }

    let (Some(ad_set_id), Some(ad_creative_id)) =
        (created.ad_set_id.clone(), created.ad_creative_id.clone())
    else {
        return ToolResponse::error(PublicError::internal(
            "missing ad_set_id or ad_creative_id after step 3",
        ));
    };

    let ad_response = create_ad(
        graph,
        CreateAdInput {
            ad_account_id,
            name: ad_name,
            ad_set_id,
            ad_creative_id,
            status: summary.status.ad_status(),
            bid_amount: None,
            conversion_domain: None,
            pixel_tracking: None,
        },
    )
    .await;
    match ad_response {
        ToolResponse::Success { data } => {
            created.ad_id = Some(data.ad_id);
        }
        ToolResponse::Error { error } => {
            return ToolResponse::success(partial_failure(
                summary,
                created,
                BoostStep::Ad,
                error,
                &[],
            ));
        }
    }

    ToolResponse::success(BoostInstagramPostResult {
        completed: true,
        status: summary.status,
        objective: summary.objective,
        optimization_goal: summary.optimization_goal,
        billing_event: summary.billing_event,
        destination_type: summary.destination_type,
        end_time: summary.end_time,
        campaign_id: created.campaign_id,
        ad_set_id: created.ad_set_id,
        ad_creative_id: created.ad_creative_id,
        ad_id: created.ad_id,
        failed: None,
        not_attempted: Vec::new(),
    })
}

/// A partial run keeps its created IDs in structured content but is still
/// flagged as an error (`isError=true`) so clients do not read it as success.
#[allow(clippy::result_large_err)] // Same shape as the rmcp tool handler's return.
fn boost_mcp_result(
    response: ToolResponse<BoostInstagramPostResult>,
) -> Result<
    Json<ToolResponse<BoostInstagramPostResult>>,
    Json<ToolResponse<BoostInstagramPostResult>>,
> {
    if matches!(&response, ToolResponse::Success { data } if !data.completed) {
        Err(Json(response))
    } else {
        response.into_mcp_result()
    }
}

fn partial_failure(
    summary: BoostSummary,
    created: CreatedIds,
    step: BoostStep,
    error: PublicError,
    not_attempted: &[BoostStep],
) -> BoostInstagramPostResult {
    BoostInstagramPostResult {
        completed: false,
        status: summary.status,
        objective: summary.objective,
        optimization_goal: summary.optimization_goal,
        billing_event: summary.billing_event,
        destination_type: summary.destination_type,
        end_time: summary.end_time,
        campaign_id: created.campaign_id,
        ad_set_id: created.ad_set_id,
        ad_creative_id: created.ad_creative_id,
        ad_id: created.ad_id,
        failed: Some(BoostStepFailure { step, error }),
        not_attempted: not_attempted.to_vec(),
    }
}

async fn create_boost_creative(
    graph: &GraphClient,
    endpoint: &str,
    form: &[(String, String)],
) -> Result<String, PublicError> {
    let payload = graph
        .post_form_json(endpoint, form)
        .await
        .map_err(|error| {
            mutation_error_without_blind_retry(
                error,
                "Check the Meta creative library before trying again",
            )
        })?;
    if payload.get("error").is_some()
        || payload.get("success").and_then(Value::as_bool) == Some(false)
    {
        return Err(ambiguous_mutation_result(
            "Meta did not confirm the new ad creative",
            "Check the Meta creative library before trying again",
        ));
    }
    payload
        .get("id")
        .and_then(normalize_numeric_value)
        .ok_or_else(|| {
            ambiguous_mutation_result(
                "Meta did not confirm the new ad creative ID",
                "Check the Meta creative library before trying again",
            )
        })
}

/// Validate all four steps up front so invalid input never leaves a half-created
/// campaign or ad set in Meta Ads Manager.
fn prepare_boost(input: &BoostInstagramPostInput, now: u64) -> Result<PreparedBoost, PublicError> {
    validate_apply_acknowledgement(input.status, input.apply_acknowledgement.as_deref())?;

    let ad_account_id = normalize_ad_account_id(&input.ad_account_id).ok_or_else(|| {
        PublicError::invalid_input(
            "ad_account_id must be a numeric Meta account ID",
            "Use an ID such as `act_123456789` or `123456789`",
        )
    })?;
    let instagram_user_id = required_id(
        &input.instagram_user_id,
        "instagram_user_id",
        "Use the numeric Instagram professional-account ID",
    )?;
    let source_instagram_media_id = required_id(
        &input.source_instagram_media_id,
        "source_instagram_media_id",
        "Use the numeric Instagram media ID returned by Meta",
    )?;
    let page_id = input
        .page_id
        .as_deref()
        .map(|raw| required_id(raw, "page_id", "Use the numeric Facebook Page ID"))
        .transpose()?;

    let base_name = match input.name.as_deref() {
        Some(raw) => bounded_name(raw)?,
        None => format!("IG Boost {source_instagram_media_id}"),
    };
    let campaign_name = base_name.clone();
    let ad_set_name = format!("{base_name} - Ad Set");
    let creative_name = format!("{base_name} - Creative");
    let ad_name = format!("{base_name} - Ad");

    let (start_time, end_time) = compute_schedule(input.start_time, input.duration_days, now)?;
    let budget = normalize_budget(input.budget)?;
    let countries = normalize_countries(&input.countries)?;
    validate_ages(input.age_min, input.age_max)?;
    let genders = normalize_genders(input.genders.as_deref())?;

    let instagram_only = input.instagram_only.unwrap_or(true);
    let advantage_audience = input.advantage_audience.unwrap_or(false);
    let (optimization_goal, billing_event, destination_type) = resolve_delivery_config(
        input.objective,
        input.call_to_action.is_some(),
        instagram_only,
    )?;

    let mut creative_form = vec![
        ("name".to_owned(), creative_name),
        ("instagram_user_id".to_owned(), instagram_user_id),
        (
            "source_instagram_media_id".to_owned(),
            source_instagram_media_id,
        ),
    ];
    if let Some(page_id) = page_id {
        creative_form.push(("object_id".to_owned(), page_id));
    }
    if let Some(cta) = &input.call_to_action {
        let link = https_url(&cta.link_url, "call_to_action.link_url")?;
        let encoded_cta = encode_nested(&RawCallToAction {
            kind: cta.button.as_str(),
            value: RawCallToActionValue { link },
        })?;
        creative_form.push(("call_to_action".to_owned(), encoded_cta));
    }
    if let Some(url_tags) = &input.url_tags {
        creative_form.push(("url_tags".to_owned(), bounded_url_tags(url_tags)?));
    }

    let targeting = AudienceEstimateTargeting {
        geo_locations: EstimateGeoLocations {
            countries,
            ..EstimateGeoLocations::default()
        },
        age_min: input.age_min,
        age_max: input.age_max,
        age_range: None,
        genders,
        custom_audiences: None,
        excluded_custom_audiences: None,
        interests: None,
        behaviors: None,
        flexible_spec: None,
        device_platforms: None,
        publisher_platforms: instagram_only.then(|| vec![PublisherPlatform::Instagram]),
        facebook_positions: None,
        instagram_positions: None,
        threads_positions: None,
        audience_network_positions: None,
        messenger_positions: None,
        user_age_unknown: None,
        targeting_automation: Some(TargetingAutomation {
            advantage_audience,
            individual_setting: None,
            creative_audience_pairing: None,
        }),
    };

    Ok(PreparedBoost {
        creative_endpoint: format!("{ad_account_id}/adcreatives"),
        ad_account_id,
        summary: BoostSummary {
            status: input.status,
            objective: input.objective,
            optimization_goal,
            billing_event,
            destination_type,
            end_time,
        },
        start_time,
        campaign_name,
        ad_set_name,
        ad_name,
        budget,
        targeting,
        creative_form,
    })
}

fn resolve_delivery_config(
    objective: BoostObjective,
    has_cta: bool,
    instagram_only: bool,
) -> Result<
    (
        AdSetOptimizationGoal,
        AdSetBillingEvent,
        Option<AdSetDestinationType>,
    ),
    PublicError,
> {
    match objective {
        BoostObjective::Engagement => Ok((
            AdSetOptimizationGoal::PostEngagement,
            AdSetBillingEvent::Impressions,
            Some(AdSetDestinationType::OnPost),
        )),
        BoostObjective::Traffic if has_cta => Ok((
            AdSetOptimizationGoal::LinkClicks,
            AdSetBillingEvent::Impressions,
            Some(AdSetDestinationType::Website),
        )),
        BoostObjective::Traffic => {
            if !instagram_only {
                return Err(PublicError::invalid_input(
                    "OUTCOME_TRAFFIC without call_to_action optimizes for Instagram profile visits and requires instagram_only=true",
                    "Keep instagram_only enabled or provide call_to_action with an HTTPS link_url",
                ));
            }
            Ok((
                AdSetOptimizationGoal::VisitInstagramProfile,
                AdSetBillingEvent::Impressions,
                Some(AdSetDestinationType::InstagramProfile),
            ))
        }
        BoostObjective::Awareness => Ok((
            AdSetOptimizationGoal::Reach,
            AdSetBillingEvent::Impressions,
            None,
        )),
    }
}

fn validate_apply_acknowledgement(
    status: BoostStatus,
    acknowledgement: Option<&str>,
) -> Result<(), PublicError> {
    if acknowledgement.is_some_and(|value| value != APPLY_ACKNOWLEDGEMENT) {
        return Err(invalid_apply_acknowledgement());
    }
    if status == BoostStatus::Active && acknowledgement.is_none() {
        return Err(invalid_apply_acknowledgement());
    }
    Ok(())
}

fn invalid_apply_acknowledgement() -> PublicError {
    PublicError::invalid_input(
        "Creating an ACTIVE boost requires explicit apply_acknowledgement",
        "Keep status PAUSED, or obtain explicit operator approval and pass APPLY_LIVE_META_ADS_CHANGES as apply_acknowledgement",
    )
}

fn compute_schedule(
    start_time: Option<u64>,
    duration_days: u16,
    now: u64,
) -> Result<(Option<u64>, u64), PublicError> {
    if duration_days == 0 || duration_days > MAX_DURATION_DAYS {
        return Err(PublicError::invalid_input(
            format!("duration_days must be between 1 and {MAX_DURATION_DAYS}"),
            "Provide a whole number of days from 1 through 365",
        ));
    }
    if start_time.is_some_and(|value| value == 0 || value > MAX_UNIX_TIME) {
        return Err(PublicError::invalid_input(
            "start_time must be a positive UTC Unix timestamp through 2100",
            "Omit start_time or pass a valid UTC Unix timestamp",
        ));
    }
    let anchor = match start_time {
        Some(start) => start,
        None if now > 0 && now <= MAX_UNIX_TIME => now,
        None => {
            return Err(PublicError::internal(
                "system clock produced an out-of-range Unix timestamp",
            ));
        }
    };
    let duration_seconds = u64::from(duration_days) * SECONDS_PER_DAY;
    let end_time = anchor
        .checked_add(duration_seconds)
        .filter(|&end| end > anchor && end <= MAX_UNIX_TIME)
        .ok_or_else(|| {
            PublicError::invalid_input(
                "boost end_time exceeds Meta's supported schedule horizon",
                "Use an earlier start_time or shorter duration_days",
            )
        })?;
    Ok((start_time, end_time))
}

fn normalize_budget(budget: BoostBudget) -> Result<CreateAdSetBudget, PublicError> {
    match budget {
        BoostBudget::Daily { amount } => {
            ensure_positive_budget(amount, "daily budget")?;
            Ok(CreateAdSetBudget::Daily { amount })
        }
        BoostBudget::Lifetime { amount } => {
            ensure_positive_budget(amount, "lifetime budget")?;
            Ok(CreateAdSetBudget::Lifetime { amount })
        }
    }
}

fn ensure_positive_budget(amount: u64, field: &str) -> Result<(), PublicError> {
    if amount == 0 || amount > MAX_BUDGET_MINOR_UNITS {
        return Err(PublicError::invalid_input(
            format!("{field} must be a positive Meta-compatible integer"),
            "Use account-currency minor units within signed 64-bit range",
        ));
    }
    Ok(())
}

fn normalize_countries(values: &[String]) -> Result<Vec<String>, PublicError> {
    if values.is_empty() || values.len() > MAX_COUNTRIES {
        return Err(PublicError::invalid_input(
            "countries must contain 1 through 250 two-letter ISO codes",
            "Use codes such as `BR`, `US`, or `GB`",
        ));
    }
    let mut output = Vec::with_capacity(values.len());
    for raw in values {
        let code = raw.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_uppercase()) {
            return Err(PublicError::invalid_input(
                "countries must contain two-letter ISO country codes",
                "Use codes such as `BR`, `US`, or `GB`",
            ));
        }
        if !output.contains(&code) {
            output.push(code);
        }
    }
    Ok(output)
}

fn validate_ages(age_min: Option<u8>, age_max: Option<u8>) -> Result<(), PublicError> {
    if age_min.is_some_and(|age| !(13..=65).contains(&age))
        || age_max.is_some_and(|age| !(13..=65).contains(&age))
        || age_min
            .zip(age_max)
            .is_some_and(|(minimum, maximum)| minimum > maximum)
    {
        return Err(PublicError::invalid_input(
            "age targeting is outside Meta's supported range",
            "Use ordered ages from 13 through 65",
        ));
    }
    Ok(())
}

fn normalize_genders(values: Option<&[u8]>) -> Result<Option<Vec<u8>>, PublicError> {
    let Some(values) = values else {
        return Ok(None);
    };
    if values.is_empty() || values.len() > 2 || values.iter().any(|value| !matches!(value, 1 | 2)) {
        return Err(PublicError::invalid_input(
            "genders must contain only `1` and/or `2`",
            "Omit genders for all genders",
        ));
    }
    let mut output = Vec::with_capacity(values.len());
    for &value in values {
        if !output.contains(&value) {
            output.push(value);
        }
    }
    Ok(Some(output))
}

fn required_id(raw: &str, field: &str, action: &str) -> Result<String, PublicError> {
    normalize_numeric_id(raw).ok_or_else(|| {
        PublicError::invalid_input(format!("{field} must be a numeric Meta ID"), action)
    })
}

fn bounded_name(raw: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    if value.is_empty()
        || value.chars().count() > MAX_BASE_NAME_CHARS
        || value.chars().any(char::is_control)
        || credential_value(value)
    {
        return Err(PublicError::invalid_input(
            format!(
                "name must contain 1 to {MAX_BASE_NAME_CHARS} plain characters without credentials"
            ),
            "Provide a shorter plain-text base name",
        ));
    }
    Ok(value.to_owned())
}

fn https_url(raw: &str, field: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    if value.is_empty()
        || value.chars().count() > MAX_URL_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(PublicError::invalid_input(
            format!("{field} is empty, invalid, or too long"),
            "Use a bounded public HTTPS URL",
        ));
    }
    let url = Url::parse(value).map_err(|_| {
        PublicError::invalid_input(
            format!("{field} must be an absolute HTTPS URL"),
            "Use a URL such as https://example.com/landing-page",
        )
    })?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || credential_value(value)
    {
        return Err(PublicError::invalid_input(
            format!("{field} must be a credential-free public HTTPS URL"),
            "Remove embedded credentials and use a supported public HTTPS destination",
        ));
    }
    Ok(url.to_string())
}

fn bounded_url_tags(raw: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    if value.is_empty()
        || value.starts_with('?')
        || value.contains('#')
        || value.chars().count() > MAX_URL_TAGS_CHARS
        || value.chars().any(char::is_control)
        || credential_value(&format!("https://tags.invalid/?{value}"))
    {
        return Err(PublicError::invalid_input(
            "url_tags must be credential-free, non-empty, and at most 2048 characters",
            "Use a bounded query string such as utm_source=meta",
        ));
    }
    Ok(value.to_owned())
}

fn encode_nested<T: Serialize>(value: &T) -> Result<String, PublicError> {
    let encoded = serde_json::to_string(value).map_err(|_| {
        PublicError::invalid_input(
            "the nested Meta specification could not be encoded",
            "Use the typed call-to-action fields",
        )
    })?;
    if encoded.len() > MAX_NESTED_SPEC_BYTES {
        return Err(PublicError::invalid_input(
            "the nested Meta specification exceeds 64 KiB",
            "Shorten the call-to-action URL",
        ));
    }
    Ok(encoded)
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[tool_router(router = ig_boost_router, vis = "pub(crate)")]
impl MetaAdsServer {
    #[tool(
        name = "boost_instagram_post",
        description = "Boost an existing Instagram post in one call: creates campaign, ad set, creative (source_instagram_media_id + instagram_user_id), and ad, all PAUSED by default. Passing status=ACTIVE requires apply_acknowledgement=APPLY_LIVE_META_ADS_CHANGES. Not atomic: mid-flow failures return already-created IDs without rollback.",
        annotations(
            title = "Boost Instagram post",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn boost_instagram_post(
        &self,
        Parameters(input): Parameters<BoostInstagramPostInput>,
    ) -> Result<
        Json<ToolResponse<BoostInstagramPostResult>>,
        Json<ToolResponse<BoostInstagramPostResult>>,
    > {
        boost_mcp_result(boost_instagram_post(&self.graph, input).await)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmcp::schemars::schema_for;
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;
    use crate::config::MetaConfig;

    const NOW: u64 = 1_800_000_000;

    fn parse_input(value: Value) -> BoostInstagramPostInput {
        serde_json::from_value(value).unwrap()
    }

    fn base_input() -> Value {
        json!({
            "ad_account_id": "act_123456",
            "instagram_user_id": "17841400001",
            "source_instagram_media_id": "17999900002",
            "page_id": "987654",
            "name": "Spring Reel Boost",
            "objective": "OUTCOME_TRAFFIC",
            "budget": { "kind": "lifetime", "amount": 5000 },
            "duration_days": 5,
            "start_time": 1_800_010_000,
            "countries": ["br", "US", "BR"],
            "age_min": 21,
            "age_max": 45,
            "genders": [2, 2],
            "call_to_action": {
                "button": "LEARN_MORE",
                "link_url": "https://example.com/offer"
            },
            "url_tags": "utm_source=ig_boost"
        })
    }

    #[derive(Debug)]
    struct RecordedRequest {
        method_and_path: String,
        body: String,
    }

    impl RecordedRequest {
        fn form_pairs(&self) -> Vec<(String, String)> {
            url_decode_form(&self.body)
        }

        fn form_value(&self, key: &str) -> Option<String> {
            self.form_pairs()
                .into_iter()
                .find_map(|(k, v)| (k == key).then_some(v))
        }
    }

    fn url_decode_form(body: &str) -> Vec<(String, String)> {
        let parsed = Url::parse(&format!("https://form.invalid/?{body}")).unwrap();
        parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    async fn spawn_fake_graph(
        responses: Vec<(u16, String)>,
    ) -> (String, tokio::task::JoinHandle<Vec<RecordedRequest>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let mut recorded = Vec::with_capacity(responses.len());
            for (status, body) in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let raw = read_http_request(&mut socket).await;
                let method_and_path = raw.lines().next().unwrap_or_default().to_owned();
                let req_body = raw
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b.to_owned())
                    .unwrap_or_default();
                recorded.push(RecordedRequest {
                    method_and_path,
                    body: req_body,
                });
                let reason = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let http = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(http.as_bytes()).await.unwrap();
            }
            assert!(
                tokio::time::timeout(Duration::from_millis(150), listener.accept())
                    .await
                    .is_err(),
                "unexpected extra HTTP request reached fake Graph"
            );
            recorded
        });
        (format!("http://{address}"), handle)
    }

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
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
                let length = text[..end]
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

    fn fake_graph_client(base_url: &str) -> GraphClient {
        GraphClient::new(&MetaConfig::for_test(
            base_url,
            Some("test-access-token-1234567890"),
        ))
        .unwrap()
    }

    #[test]
    fn maps_objectives_schedules_and_defaults_to_paused() {
        let engagement = prepare_boost(
            &parse_input(json!({
                "ad_account_id": "123",
                "instagram_user_id": "17841400001",
                "source_instagram_media_id": "17999900002",
                "objective": "OUTCOME_ENGAGEMENT",
                "budget": { "kind": "daily", "amount": 2000 },
                "duration_days": 7,
                "countries": ["br", "us", "BR"]
            })),
            NOW,
        )
        .unwrap();
        assert_eq!(engagement.ad_account_id, "act_123");
        assert_eq!(engagement.summary.status, BoostStatus::Paused);
        assert_eq!(engagement.campaign_name, "IG Boost 17999900002");
        assert_eq!(engagement.ad_set_name, "IG Boost 17999900002 - Ad Set");
        assert_eq!(engagement.ad_name, "IG Boost 17999900002 - Ad");
        assert_eq!(
            engagement.summary.optimization_goal,
            AdSetOptimizationGoal::PostEngagement
        );
        assert!(matches!(
            engagement.summary.billing_event,
            AdSetBillingEvent::Impressions
        ));
        assert!(matches!(
            engagement.summary.destination_type,
            Some(AdSetDestinationType::OnPost)
        ));
        assert_eq!(engagement.start_time, None);
        assert_eq!(engagement.summary.end_time, NOW + 7 * SECONDS_PER_DAY);
        assert_eq!(
            engagement.targeting.geo_locations.countries,
            vec!["BR".to_owned(), "US".to_owned()]
        );
        assert_eq!(
            engagement.targeting.publisher_platforms,
            Some(vec![PublisherPlatform::Instagram])
        );
        assert!(
            !engagement
                .targeting
                .targeting_automation
                .as_ref()
                .unwrap()
                .advantage_audience
        );

        let profile_traffic = prepare_boost(
            &parse_input(json!({
                "ad_account_id": "act_123",
                "instagram_user_id": "17841400001",
                "source_instagram_media_id": "17999900002",
                "objective": "OUTCOME_TRAFFIC",
                "budget": { "kind": "daily", "amount": 1500 },
                "duration_days": 3,
                "countries": ["US"]
            })),
            NOW,
        )
        .unwrap();
        assert_eq!(
            profile_traffic.summary.optimization_goal,
            AdSetOptimizationGoal::VisitInstagramProfile
        );
        assert!(matches!(
            profile_traffic.summary.destination_type,
            Some(AdSetDestinationType::InstagramProfile)
        ));

        let awareness = prepare_boost(
            &parse_input(json!({
                "ad_account_id": "act_123",
                "instagram_user_id": "17841400001",
                "source_instagram_media_id": "17999900002",
                "objective": "OUTCOME_AWARENESS",
                "budget": { "kind": "lifetime", "amount": 10000 },
                "duration_days": 10,
                "countries": ["US"],
                "instagram_only": false,
                "advantage_audience": true
            })),
            NOW,
        )
        .unwrap();
        assert_eq!(
            awareness.summary.optimization_goal,
            AdSetOptimizationGoal::Reach
        );
        assert!(awareness.summary.destination_type.is_none());
        assert_eq!(awareness.targeting.publisher_platforms, None);
        assert!(
            awareness
                .targeting
                .targeting_automation
                .as_ref()
                .unwrap()
                .advantage_audience
        );
    }

    #[tokio::test]
    async fn validates_inputs_fail_fast_before_any_network_call() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let graph = fake_graph_client(&format!("http://{address}"));

        let invalid_cases = [
            json!({"ad_account_id": "bad", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "ig_1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2/bad", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "page_id": "abc", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 0}, "duration_days": 3, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 0, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 366, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "start_time": 0, "countries": ["BR"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": []}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BRA"]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "age_min": 30, "age_max": 20}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "genders": [3]}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_TRAFFIC", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "instagram_only": false}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_TRAFFIC", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "call_to_action": {"button": "LEARN_MORE", "link_url": "http://example.com"}}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_TRAFFIC", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "call_to_action": {"button": "LEARN_MORE", "link_url": "https://example.com/?access_token=secret"}}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "url_tags": "?utm_source=ig"}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "status": "ACTIVE"}),
            json!({"ad_account_id": "123", "instagram_user_id": "1", "source_instagram_media_id": "2", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "daily", "amount": 1000}, "duration_days": 3, "countries": ["BR"], "status": "PAUSED", "apply_acknowledgement": "yes"}),
        ];

        for case in invalid_cases {
            let response = boost_instagram_post_at(&graph, parse_input(case.clone()), NOW).await;
            let ToolResponse::Error { error } = response else {
                panic!("expected invalid input error for {case}");
            };
            assert_eq!(error.code, "INVALID_INPUT", "{case}");
        }

        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "validation failures must not hit the network"
        );
    }

    #[tokio::test]
    async fn boosts_instagram_post_in_four_paused_steps_against_fake_graph() {
        let (base_url, server) = spawn_fake_graph(vec![
            (200, r#"{"id":"1001"}"#.to_owned()),
            (200, r#"{"id":"2002"}"#.to_owned()),
            (200, r#"{"id":"3003"}"#.to_owned()),
            (200, r#"{"id":"4004"}"#.to_owned()),
        ])
        .await;
        let graph = fake_graph_client(&base_url);

        let response = boost_instagram_post_at(&graph, parse_input(base_input()), NOW).await;
        let ToolResponse::Success { data } = response else {
            panic!("boost should succeed");
        };
        assert!(data.completed);
        assert_eq!(data.status, BoostStatus::Paused);
        assert_eq!(data.objective, BoostObjective::Traffic);
        assert_eq!(data.optimization_goal, AdSetOptimizationGoal::LinkClicks);
        assert!(matches!(data.billing_event, AdSetBillingEvent::Impressions));
        assert!(matches!(
            data.destination_type,
            Some(AdSetDestinationType::Website)
        ));
        assert_eq!(data.end_time, 1_800_010_000 + 5 * SECONDS_PER_DAY);
        assert_eq!(data.campaign_id.as_deref(), Some("1001"));
        assert_eq!(data.ad_set_id.as_deref(), Some("2002"));
        assert_eq!(data.ad_creative_id.as_deref(), Some("3003"));
        assert_eq!(data.ad_id.as_deref(), Some("4004"));
        assert!(data.failed.is_none());
        assert!(data.not_attempted.is_empty());

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 4);

        assert!(
            requests[0]
                .method_and_path
                .starts_with("POST /act_123456/campaigns ")
        );
        assert_eq!(
            requests[0].form_value("name").as_deref(),
            Some("Spring Reel Boost")
        );
        assert_eq!(
            requests[0].form_value("objective").as_deref(),
            Some("OUTCOME_TRAFFIC")
        );
        assert_eq!(requests[0].form_value("status").as_deref(), Some("PAUSED"));
        assert_eq!(
            requests[0]
                .form_value("is_adset_budget_sharing_enabled")
                .as_deref(),
            Some("false")
        );
        assert_eq!(
            requests[0].form_value("special_ad_categories").as_deref(),
            Some("[]")
        );

        assert!(
            requests[1]
                .method_and_path
                .starts_with("POST /act_123456/adsets ")
        );
        assert_eq!(
            requests[1].form_value("campaign_id").as_deref(),
            Some("1001")
        );
        assert_eq!(
            requests[1].form_value("optimization_goal").as_deref(),
            Some("LINK_CLICKS")
        );
        assert_eq!(
            requests[1].form_value("billing_event").as_deref(),
            Some("IMPRESSIONS")
        );
        assert_eq!(
            requests[1].form_value("destination_type").as_deref(),
            Some("WEBSITE")
        );
        assert_eq!(requests[1].form_value("status").as_deref(), Some("PAUSED"));
        assert_eq!(
            requests[1].form_value("lifetime_budget").as_deref(),
            Some("5000")
        );
        assert_eq!(
            requests[1].form_value("start_time").as_deref(),
            Some("1800010000")
        );
        assert_eq!(
            requests[1].form_value("end_time").as_deref(),
            Some("1800442000")
        );
        let targeting: Value =
            serde_json::from_str(&requests[1].form_value("targeting").unwrap()).unwrap();
        assert_eq!(targeting["geo_locations"]["countries"], json!(["BR", "US"]));
        assert_eq!(targeting["age_min"], 21);
        assert_eq!(targeting["age_max"], 45);
        assert_eq!(targeting["genders"], json!([2]));
        assert_eq!(targeting["publisher_platforms"], json!(["instagram"]));
        assert_eq!(targeting["targeting_automation"]["advantage_audience"], 0);

        assert!(
            requests[2]
                .method_and_path
                .starts_with("POST /act_123456/adcreatives ")
        );
        assert_eq!(
            requests[2].form_value("name").as_deref(),
            Some("Spring Reel Boost - Creative")
        );
        assert_eq!(
            requests[2].form_value("instagram_user_id").as_deref(),
            Some("17841400001")
        );
        assert_eq!(
            requests[2]
                .form_value("source_instagram_media_id")
                .as_deref(),
            Some("17999900002")
        );
        assert_eq!(
            requests[2].form_value("object_id").as_deref(),
            Some("987654")
        );
        let cta: Value =
            serde_json::from_str(&requests[2].form_value("call_to_action").unwrap()).unwrap();
        assert_eq!(
            cta,
            json!({
                "type": "LEARN_MORE",
                "value": { "link": "https://example.com/offer" }
            })
        );
        assert_eq!(
            requests[2].form_value("url_tags").as_deref(),
            Some("utm_source=ig_boost")
        );

        assert!(
            requests[3]
                .method_and_path
                .starts_with("POST /act_123456/ads ")
        );
        assert_eq!(requests[3].form_value("adset_id").as_deref(), Some("2002"));
        assert_eq!(requests[3].form_value("status").as_deref(), Some("PAUSED"));
        let creative_ref: Value =
            serde_json::from_str(&requests[3].form_value("creative").unwrap()).unwrap();
        assert_eq!(creative_ref, json!({"creative_id": "3003"}));

        for req in &requests {
            assert!(!req.body.contains("test-access-token"));
        }
    }

    #[tokio::test]
    async fn boosts_active_post_when_apply_acknowledgement_is_provided() {
        let (base_url, server) = spawn_fake_graph(vec![
            (200, r#"{"id":"11"}"#.to_owned()),
            (200, r#"{"id":"22"}"#.to_owned()),
            (200, r#"{"id":"33"}"#.to_owned()),
            (200, r#"{"id":"44"}"#.to_owned()),
        ])
        .await;
        let graph = fake_graph_client(&base_url);

        let response = boost_instagram_post_at(
            &graph,
            parse_input(json!({
                "ad_account_id": "123456",
                "instagram_user_id": "17841400001",
                "source_instagram_media_id": "17999900002",
                "objective": "OUTCOME_ENGAGEMENT",
                "budget": { "kind": "daily", "amount": 2500 },
                "duration_days": 4,
                "countries": ["BR"],
                "status": "ACTIVE",
                "apply_acknowledgement": "APPLY_LIVE_META_ADS_CHANGES"
            })),
            NOW,
        )
        .await;
        let ToolResponse::Success { data } = response else {
            panic!("active boost with acknowledgement should succeed");
        };
        assert!(data.completed);
        assert_eq!(data.status, BoostStatus::Active);
        assert_eq!(data.campaign_id.as_deref(), Some("11"));
        assert_eq!(data.ad_set_id.as_deref(), Some("22"));
        assert_eq!(data.ad_creative_id.as_deref(), Some("33"));
        assert_eq!(data.ad_id.as_deref(), Some("44"));

        let requests = server.await.unwrap();
        assert_eq!(requests[0].form_value("status").as_deref(), Some("ACTIVE"));
        assert_eq!(requests[1].form_value("status").as_deref(), Some("ACTIVE"));
        assert_eq!(
            requests[1].form_value("daily_budget").as_deref(),
            Some("2500")
        );
        assert_eq!(requests[1].form_value("start_time"), None);
        assert_eq!(
            requests[1].form_value("end_time"),
            Some((NOW + 4 * SECONDS_PER_DAY).to_string())
        );
        assert_eq!(requests[2].form_value("object_id"), None);
        assert_eq!(requests[2].form_value("call_to_action"), None);
        assert_eq!(requests[3].form_value("status").as_deref(), Some("ACTIVE"));
    }

    #[tokio::test]
    async fn returns_partial_ids_and_sanitized_error_when_ad_set_step_fails() {
        let (base_url, server) = spawn_fake_graph(vec![
            (200, r#"{"id":"1001"}"#.to_owned()),
            (
                400,
                r#"{"error":{"code":100,"error_subcode":1487390,"message":"SECRET_PROVIDER_PROSE","type":"OAuthException","fbtrace_id":"Trace123"}}"#
                    .to_owned(),
            ),
        ])
        .await;
        let graph = fake_graph_client(&base_url);

        let response = boost_instagram_post_at(&graph, parse_input(base_input()), NOW).await;
        let ToolResponse::Success { data } = response else {
            panic!("partial failure should return structured result");
        };
        assert!(!data.completed);
        assert_eq!(data.campaign_id.as_deref(), Some("1001"));
        assert_eq!(data.ad_set_id, None);
        assert_eq!(data.ad_creative_id, None);
        assert_eq!(data.ad_id, None);
        let failure = data.failed.as_ref().unwrap();
        assert_eq!(failure.step, BoostStep::AdSet);
        assert_eq!(failure.error.code, "META_API_ERROR");
        assert!(!failure.error.retryable);
        let meta = failure.error.details.meta.as_ref().unwrap();
        assert_eq!(meta.code, Some(100));
        assert_eq!(meta.error_subcode, Some(1_487_390));
        assert_eq!(meta.fbtrace_id.as_deref(), Some("Trace123"));
        assert_eq!(data.not_attempted, vec![BoostStep::Creative, BoostStep::Ad]);

        let serialized = serde_json::to_string(&data).unwrap();
        assert!(!serialized.contains("SECRET_PROVIDER_PROSE"));

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 2, "no rollback or further steps attempted");
    }

    #[tokio::test]
    async fn returns_partial_ids_when_creative_step_fails_without_rollback() {
        let (base_url, server) = spawn_fake_graph(vec![
            (200, r#"{"id":"1001"}"#.to_owned()),
            (200, r#"{"id":"2002"}"#.to_owned()),
            (
                500,
                r#"{"error":{"code":2,"message":"INTERNAL_META_SECRET_TEXT","is_transient":true,"fbtrace_id":"Trace500"}}"#
                    .to_owned(),
            ),
        ])
        .await;
        let graph = fake_graph_client(&base_url);

        let response = boost_instagram_post_at(&graph, parse_input(base_input()), NOW).await;
        let ToolResponse::Success { data } = response else {
            panic!("partial failure should return structured result");
        };
        assert!(!data.completed);
        assert_eq!(data.campaign_id.as_deref(), Some("1001"));
        assert_eq!(data.ad_set_id.as_deref(), Some("2002"));
        assert_eq!(data.ad_creative_id, None);
        assert_eq!(data.ad_id, None);
        let failure = data.failed.as_ref().unwrap();
        assert_eq!(failure.step, BoostStep::Creative);
        assert!(
            !failure.error.retryable,
            "writes must never invite blind retry"
        );
        assert!(failure.error.action.is_some());
        assert_eq!(data.not_attempted, vec![BoostStep::Ad]);

        let serialized = serde_json::to_string(&data).unwrap();
        assert!(!serialized.contains("INTERNAL_META_SECRET_TEXT"));

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 3, "no rollback or ad creation attempted");
    }

    #[tokio::test]
    async fn returns_partial_ids_when_ad_step_fails_without_rollback() {
        let (base_url, server) = spawn_fake_graph(vec![
            (200, r#"{"id":"1001"}"#.to_owned()),
            (200, r#"{"id":"2002"}"#.to_owned()),
            (200, r#"{"id":"3003"}"#.to_owned()),
            (
                400,
                r#"{"error":{"code":100,"message":"AD_PRIVATE_ERROR_PROSE","type":"OAuthException"}}"#
                    .to_owned(),
            ),
        ])
        .await;
        let graph = fake_graph_client(&base_url);

        let response = boost_instagram_post_at(&graph, parse_input(base_input()), NOW).await;
        let Err(Json(flagged)) = boost_mcp_result(response) else {
            panic!("a partial boost must be flagged isError=true");
        };
        let ToolResponse::Success { data } = flagged else {
            panic!("partial failure should keep the structured result");
        };
        assert!(!data.completed);
        assert_eq!(data.campaign_id.as_deref(), Some("1001"));
        assert_eq!(data.ad_set_id.as_deref(), Some("2002"));
        assert_eq!(data.ad_creative_id.as_deref(), Some("3003"));
        assert_eq!(data.ad_id, None);
        let failure = data.failed.as_ref().unwrap();
        assert_eq!(failure.step, BoostStep::Ad);
        assert_eq!(failure.error.code, "META_API_ERROR");
        assert!(data.not_attempted.is_empty());
        assert!(
            !serde_json::to_string(&data)
                .unwrap()
                .contains("AD_PRIVATE_ERROR_PROSE")
        );

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 4, "no rollback attempted");
    }

    #[tokio::test]
    async fn campaign_step_failure_is_a_plain_error_with_nothing_created() {
        let (base_url, server) = spawn_fake_graph(vec![(
            400,
            r#"{"error":{"code":100,"message":"CAMPAIGN_SECRET_PROSE","type":"OAuthException"}}"#
                .to_owned(),
        )])
        .await;
        let graph = fake_graph_client(&base_url);

        let response = boost_instagram_post_at(&graph, parse_input(base_input()), NOW).await;
        let Err(Json(ToolResponse::Error { error })) = boost_mcp_result(response) else {
            panic!("a boost that created nothing must be a plain error");
        };
        assert_eq!(error.code, "META_API_ERROR");
        assert!(
            !serde_json::to_string(&error)
                .unwrap()
                .contains("CAMPAIGN_SECRET_PROSE")
        );
        assert_eq!(server.await.unwrap().len(), 1);
    }

    #[test]
    fn completed_boost_is_not_flagged_as_error() {
        let response = ToolResponse::success(BoostInstagramPostResult {
            completed: true,
            status: BoostStatus::default(),
            objective: BoostObjective::Engagement,
            optimization_goal: AdSetOptimizationGoal::PostEngagement,
            billing_event: AdSetBillingEvent::Impressions,
            destination_type: None,
            end_time: NOW,
            campaign_id: Some("1".to_owned()),
            ad_set_id: Some("2".to_owned()),
            ad_creative_id: Some("3".to_owned()),
            ad_id: Some("4".to_owned()),
            failed: None,
            not_attempted: Vec::new(),
        });
        assert!(boost_mcp_result(response).is_ok());
    }

    #[tokio::test]
    async fn returns_auth_required_error_when_unauthenticated() {
        let graph = GraphClient::new(&MetaConfig::for_test(
            "https://graph.facebook.com/v27.0",
            None,
        ))
        .unwrap();
        let response = boost_instagram_post_at(&graph, parse_input(base_input()), NOW).await;
        let ToolResponse::Error { error } = response else {
            panic!("unauthenticated boost must fail with AUTH_REQUIRED");
        };
        assert_eq!(error.code, "AUTH_REQUIRED");
    }

    #[test]
    fn schema_publishes_bounded_acknowledgement_and_country_limits() {
        let schema = serde_json::to_value(schema_for!(BoostInstagramPostInput)).unwrap();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema.pointer("/properties/countries/minItems"),
            Some(&json!(1))
        );
        assert_eq!(
            schema.pointer("/properties/countries/maxItems"),
            Some(&json!(250))
        );
        let acknowledgement = schema.pointer("/properties/apply_acknowledgement").unwrap();
        assert_eq!(acknowledgement["minLength"], 27);
        assert_eq!(acknowledgement["maxLength"], 27);
        assert_eq!(acknowledgement["pattern"], "^APPLY_LIVE_META_ADS_CHANGES$");
    }
}
