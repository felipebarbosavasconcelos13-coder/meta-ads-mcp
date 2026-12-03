use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    error::{PublicError, ToolResponse},
    graph::GraphClient,
    meta_ids::{MAX_DIGITS, ad_account as normalize_account_id},
};

const MAX_COUNTRIES: usize = 250;
const MAX_GEO_REGIONS: usize = 200;
const MAX_GEO_CITIES: usize = 250;
const MAX_GEO_ZIPS: usize = 1_000;
const MAX_GEO_CUSTOM_LOCATIONS: usize = 200;
const MAX_TARGETING_IDS: usize = 500;
const MAX_FLEXIBLE_GROUPS: usize = 25;
const MAX_FLEXIBLE_ITEMS: usize = 1_000;
const MAX_PLACEMENTS: usize = 32;
const MAX_TARGETING_BYTES: usize = 64 * 1024;

type EstimateRequest = (String, Vec<(String, String)>);

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EstimateAudienceSizeInput {
    /// Numeric Meta ad-account ID, with or without the `act_` prefix.
    pub ad_account_id: String,
    /// Bounded common v27 targeting. At least one location is required.
    pub targeting: AudienceEstimateTargeting,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudienceEstimateTargeting {
    pub geo_locations: EstimateGeoLocations,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_min: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_max: Option<u8>,
    /// Suggested age range for Advantage+ audience, as `[minimum, maximum]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_range: Option<[u8; 2]>,
    /// `1` targets men and `2` targets women. Omit for all genders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genders: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_audiences: Option<Vec<TargetingId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excluded_custom_audiences: Option<Vec<TargetingId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interests: Option<Vec<TargetingId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behaviors: Option<Vec<TargetingId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flexible_spec: Option<Vec<FlexibleTargetingGroup>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_platforms: Option<Vec<DevicePlatform>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher_platforms: Option<Vec<PublisherPlatform>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facebook_positions: Option<Vec<FacebookPosition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instagram_positions: Option<Vec<InstagramPosition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threads_positions: Option<Vec<ThreadsPosition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audience_network_positions: Option<Vec<AudienceNetworkPosition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messenger_positions: Option<Vec<MessengerPosition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_age_unknown: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targeting_automation: Option<TargetingAutomation>,
}

/// Where to deliver. Set at least one of `countries`, `regions`, `cities`, `zips`, or
/// `custom_locations`; region, city, and zip keys come from `search_geo_locations`.
/// Meta rejects overlapping locations (such as a country plus one of its regions).
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EstimateGeoLocations {
    /// Up to 250 two-letter uppercase country codes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 250), inner(length(min = 2, max = 2)))]
    pub countries: Vec<String>,
    /// Up to 200 states, provinces, or regions by numeric key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 200))]
    pub regions: Option<Vec<GeoRegion>>,
    /// Up to 250 cities by numeric key, optionally with a delivery radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 250))]
    pub cities: Option<Vec<GeoCity>>,
    /// Up to 1,000 postal codes keyed as `CC:code`, such as `US:94304`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 1_000))]
    pub zips: Option<Vec<GeoZip>>,
    /// Up to 200 latitude/longitude points with a radius.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 200))]
    pub custom_locations: Option<Vec<GeoCustomLocation>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeoRegion {
    /// Numeric region key from `search_geo_locations`.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub key: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeoCity {
    /// Numeric city key from `search_geo_locations`.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub key: String,
    /// Radius around the city: 10 through 50 miles or 17 through 80 kilometers.
    /// Set together with `distance_unit`; omit both for the city alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 10, max = 80))]
    pub radius: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_unit: Option<DistanceUnit>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeoZip {
    /// Postal-code key `CC:code` from `search_geo_locations`, such as `US:94304`.
    #[schemars(length(min = 4, max = 24))]
    pub key: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeoCustomLocation {
    #[schemars(range(min = -90.0, max = 90.0))]
    pub latitude: f64,
    #[schemars(range(min = -180.0, max = 180.0))]
    pub longitude: f64,
    /// Radius around the point: 0.63 through 50 miles or 1 through 80 kilometers.
    #[schemars(range(min = 0.63, max = 80.0))]
    pub radius: f64,
    pub distance_unit: DistanceUnit,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DistanceUnit {
    Mile,
    Kilometer,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetingId {
    /// Numeric Meta targeting or audience ID.
    pub id: String,
}

/// Common flexible-targeting dimensions used by the Python server.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlexibleTargetingGroup {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_audiences: Option<Vec<TargetingId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interests: Option<Vec<TargetingId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behaviors: Option<Vec<TargetingId>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetingAutomation {
    /// Explicit Advantage+ audience intent. Sent to Meta as `1` or `0`.
    pub advantage_audience: bool,
    /// Per-dimension automation switches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub individual_setting: Option<IndividualAutomationSetting>,
    /// Let Meta pair each creative with the audience it suits best. Off when
    /// omitted. Sent to Meta as `1` or `0`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "bool_as_flag"
    )]
    pub creative_audience_pairing: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndividualAutomationSetting {
    /// "Reach more people across other mobile devices" (v27). For Sales ad sets that
    /// target `user_device` or `user_os`, Meta turns it on when omitted; send `false`
    /// to keep delivery on the targeted devices/OS. Sent to Meta as `1` or `0`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "bool_as_flag"
    )]
    pub device: Option<bool>,
}

fn bool_as_flag<S: serde::Serializer>(
    value: &Option<bool>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(enabled) => serializer.serialize_u8(u8::from(*enabled)),
        None => serializer.serialize_none(),
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DevicePlatform {
    ConnectedTv,
    Desktop,
    Mobile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PublisherPlatform {
    Facebook,
    Instagram,
    Threads,
    Messenger,
    AudienceNetwork,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FacebookPosition {
    Feed,
    RightHandColumn,
    Marketplace,
    Story,
    Search,
    InstreamVideo,
    FacebookReels,
    FacebookReelsOverlay,
    ProfileFeed,
    Notification,
}

/// Current v26 positions; removed Instagram `explore` is rejected.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstagramPosition {
    Stream,
    Story,
    ExploreHome,
    Reels,
    ProfileFeed,
    IgSearch,
    ProfileReels,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThreadsPosition {
    ThreadsStream,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudienceNetworkPosition {
    Classic,
    RewardedVideo,
}

/// Current v26 positions; removed Messenger `story` is rejected.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MessengerPosition {
    SponsoredMessages,
}

/// Meta's range estimate. `-1` bounds mean unavailable, not zero.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AudienceSizeEstimate {
    pub estimate_ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub users_lower_bound: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub users_upper_bound: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RawEstimatePage {
    data: Vec<RawEstimate>,
}

#[derive(Debug, Deserialize)]
struct RawEstimate {
    estimate_ready: Option<bool>,
    users_lower_bound: Option<i64>,
    users_upper_bound: Option<i64>,
}

pub(crate) async fn estimate_audience_size(
    graph: &GraphClient,
    input: EstimateAudienceSizeInput,
) -> ToolResponse<AudienceSizeEstimate> {
    let (endpoint, query) = match build_request(&input) {
        Ok(request) => request,
        Err(error) => return ToolResponse::error(error),
    };
    let payload = match graph.get_json(&endpoint, &query).await {
        Ok(payload) => payload,
        Err(error) => return ToolResponse::error(error),
    };

    match parse_estimate(payload) {
        Ok(estimate) => ToolResponse::success(estimate),
        Err(error) => ToolResponse::error(error),
    }
}

fn build_request(input: &EstimateAudienceSizeInput) -> Result<EstimateRequest, PublicError> {
    let account_id = normalize_account_id(&input.ad_account_id).ok_or_else(|| {
        PublicError::invalid_input(
            "ad_account_id must be a numeric Meta account ID",
            "Use an ID such as `act_123456789` or `123456789`",
        )
    })?;
    validate_targeting(&input.targeting)?;

    let mut targeting = serde_json::to_value(&input.targeting).map_err(|_| {
        PublicError::invalid_input(
            "targeting could not be encoded",
            "Use the typed targeting fields",
        )
    })?;
    if let Some(enabled) = input
        .targeting
        .targeting_automation
        .as_ref()
        .map(|automation| automation.advantage_audience)
        && let Some(setting) = targeting.pointer_mut("/targeting_automation/advantage_audience")
    {
        *setting = Value::from(u8::from(enabled));
    }
    let targeting_json = serde_json::to_string(&targeting).map_err(|_| {
        PublicError::invalid_input(
            "targeting could not be encoded",
            "Use the typed targeting fields",
        )
    })?;
    if targeting_json.len() > MAX_TARGETING_BYTES {
        return Err(PublicError::invalid_input(
            "targeting exceeds the 64 KiB safety limit",
            "Narrow the targeting specification",
        ));
    }

    Ok((
        format!("{account_id}/reachestimate"),
        vec![("targeting_spec".to_owned(), targeting_json)],
    ))
}

fn validate_targeting(targeting: &AudienceEstimateTargeting) -> Result<(), PublicError> {
    validate_geo_locations(&targeting.geo_locations)?;
    if targeting
        .age_min
        .is_some_and(|age| !(13..=65).contains(&age))
        || targeting
            .age_max
            .is_some_and(|age| !(13..=65).contains(&age))
        || targeting
            .age_min
            .zip(targeting.age_max)
            .is_some_and(|(minimum, maximum)| minimum > maximum)
        || targeting.age_range.is_some_and(|[minimum, maximum]| {
            !(18..=65).contains(&minimum) || maximum > 65 || minimum > maximum
        })
    {
        return Err(PublicError::invalid_input(
            "age targeting is outside Meta's supported range",
            "Use ordered ages from 13 through 65; Advantage+ age_range starts at 18",
        ));
    }
    if targeting.genders.as_ref().is_some_and(|values| {
        values.is_empty() || values.len() > 2 || values.iter().any(|value| !matches!(value, 1 | 2))
    }) {
        return Err(PublicError::invalid_input(
            "genders must contain only `1` and/or `2`",
            "Omit genders for all genders",
        ));
    }

    for ids in [
        targeting.custom_audiences.as_deref(),
        targeting.excluded_custom_audiences.as_deref(),
        targeting.interests.as_deref(),
        targeting.behaviors.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        validate_ids(ids, MAX_TARGETING_IDS)?;
    }
    validate_flexible_spec(targeting.flexible_spec.as_deref())?;
    validate_nonempty_lists(targeting)?;
    Ok(())
}

fn validate_ids(ids: &[TargetingId], maximum: usize) -> Result<(), PublicError> {
    if ids.is_empty() || ids.len() > maximum || ids.iter().any(|item| !valid_numeric_id(&item.id)) {
        return Err(PublicError::invalid_input(
            "targeting lists must contain bounded numeric Meta IDs",
            format!("Provide 1 through {maximum} numeric IDs per list"),
        ));
    }
    Ok(())
}

fn validate_flexible_spec(groups: Option<&[FlexibleTargetingGroup]>) -> Result<(), PublicError> {
    let Some(groups) = groups else {
        return Ok(());
    };
    if groups.is_empty() || groups.len() > MAX_FLEXIBLE_GROUPS {
        return Err(PublicError::invalid_input(
            "flexible_spec must contain 1 through 25 groups",
            "Split or simplify the flexible targeting expression",
        ));
    }
    for group in groups {
        let lists = [
            group.custom_audiences.as_deref(),
            group.interests.as_deref(),
            group.behaviors.as_deref(),
        ];
        let item_count = lists
            .iter()
            .flatten()
            .map(|items| items.len())
            .sum::<usize>();
        if item_count == 0 || item_count > MAX_FLEXIBLE_ITEMS {
            return Err(PublicError::invalid_input(
                "each flexible_spec group must contain 1 through 1,000 items",
                "Remove empty groups or narrow large groups",
            ));
        }
        for ids in lists.into_iter().flatten() {
            validate_ids(ids, MAX_FLEXIBLE_ITEMS)?;
        }
    }
    Ok(())
}

fn validate_nonempty_lists(targeting: &AudienceEstimateTargeting) -> Result<(), PublicError> {
    let lengths = [
        targeting.device_platforms.as_ref().map(Vec::len),
        targeting.publisher_platforms.as_ref().map(Vec::len),
        targeting.facebook_positions.as_ref().map(Vec::len),
        targeting.instagram_positions.as_ref().map(Vec::len),
        targeting.threads_positions.as_ref().map(Vec::len),
        targeting.audience_network_positions.as_ref().map(Vec::len),
        targeting.messenger_positions.as_ref().map(Vec::len),
    ];
    if lengths
        .into_iter()
        .flatten()
        .any(|length| length == 0 || length > MAX_PLACEMENTS)
    {
        return Err(PublicError::invalid_input(
            "placement lists must contain 1 through 32 values",
            "Omit a placement field to use Meta's defaults",
        ));
    }
    if let Some(platforms) = &targeting.publisher_platforms {
        let missing_platform = (targeting.facebook_positions.is_some()
            && !platforms.contains(&PublisherPlatform::Facebook))
            || (targeting.instagram_positions.is_some()
                && !platforms.contains(&PublisherPlatform::Instagram))
            || (targeting.threads_positions.is_some()
                && !platforms.contains(&PublisherPlatform::Threads))
            || (targeting.audience_network_positions.is_some()
                && !platforms.contains(&PublisherPlatform::AudienceNetwork))
            || (targeting.messenger_positions.is_some()
                && !platforms.contains(&PublisherPlatform::Messenger));
        if missing_platform {
            return Err(PublicError::invalid_input(
                "a positions list lacks its matching publisher platform",
                "Add the publisher platform or omit publisher_platforms to use Meta's defaults",
            ));
        }
    }
    Ok(())
}

fn parse_estimate(payload: Value) -> Result<AudienceSizeEstimate, PublicError> {
    let mut page = serde_json::from_value::<RawEstimatePage>(payload).map_err(|_| {
        PublicError::invalid_upstream("Meta returned an unexpected reach-estimate response")
    })?;
    if page.data.len() != 1 {
        return Err(PublicError::invalid_upstream(
            "Meta did not return exactly one reach estimate",
        ));
    }
    let raw = page
        .data
        .pop()
        .ok_or_else(|| PublicError::invalid_upstream("Meta returned no reach estimate"))?;
    let estimate_ready = raw
        .estimate_ready
        .ok_or_else(|| PublicError::invalid_upstream("Meta omitted reach-estimate readiness"))?;
    let valid_bounds = match (raw.users_lower_bound, raw.users_upper_bound) {
        (Some(-1), Some(-1)) => true,
        (Some(lower), Some(upper)) => lower >= 0 && lower <= upper,
        (None, None) => !estimate_ready,
        _ => false,
    };
    if !valid_bounds {
        return Err(PublicError::invalid_upstream(
            "Meta returned inconsistent reach-estimate bounds",
        ));
    }

    Ok(AudienceSizeEstimate {
        estimate_ready,
        users_lower_bound: raw.users_lower_bound,
        users_upper_bound: raw.users_upper_bound,
    })
}

/// Validate `geo_locations` against Meta's v27 location-targeting limits.
pub(crate) fn validate_geo_locations(geo: &EstimateGeoLocations) -> Result<(), PublicError> {
    let countries = &geo.countries;
    if countries.len() > MAX_COUNTRIES
        || countries.iter().any(|country| {
            country.len() != 2 || !country.bytes().all(|byte| byte.is_ascii_uppercase())
        })
    {
        return Err(PublicError::invalid_input(
            "countries must contain up to 250 two-letter uppercase codes",
            "Use codes such as `US`, `GB`, or `CA`",
        ));
    }
    if countries.is_empty()
        && geo.regions.is_none()
        && geo.cities.is_none()
        && geo.zips.is_none()
        && geo.custom_locations.is_none()
    {
        return Err(PublicError::invalid_input(
            "geo_locations must include at least one location",
            "Set countries, regions, cities, zips, or custom_locations",
        ));
    }
    if let Some(regions) = &geo.regions
        && (regions.is_empty()
            || regions.len() > MAX_GEO_REGIONS
            || regions.iter().any(|region| !valid_numeric_id(&region.key)))
    {
        return Err(PublicError::invalid_input(
            "regions must contain 1 through 200 numeric region keys",
            "Look up region keys with search_geo_locations",
        ));
    }
    if let Some(cities) = &geo.cities {
        if cities.is_empty()
            || cities.len() > MAX_GEO_CITIES
            || cities.iter().any(|city| !valid_numeric_id(&city.key))
        {
            return Err(PublicError::invalid_input(
                "cities must contain 1 through 250 numeric city keys",
                "Look up city keys with search_geo_locations",
            ));
        }
        for city in cities {
            let valid = match (city.radius, city.distance_unit) {
                (None, None) => true,
                (Some(radius), Some(DistanceUnit::Mile)) => (10..=50).contains(&radius),
                (Some(radius), Some(DistanceUnit::Kilometer)) => (17..=80).contains(&radius),
                _ => false,
            };
            if !valid {
                return Err(PublicError::invalid_input(
                    "city radius must be 10-50 miles or 17-80 kilometers, set with distance_unit",
                    "Set radius and distance_unit together, or omit both for the city alone",
                ));
            }
        }
    }
    if let Some(zips) = &geo.zips
        && (zips.is_empty()
            || zips.len() > MAX_GEO_ZIPS
            || zips.iter().any(|zip| !valid_zip_key(&zip.key)))
    {
        return Err(PublicError::invalid_input(
            "zips must contain 1 through 1,000 `CC:code` postal keys",
            "Look up postal-code keys with search_geo_locations, such as `US:94304`",
        ));
    }
    if let Some(locations) = &geo.custom_locations {
        if locations.is_empty() || locations.len() > MAX_GEO_CUSTOM_LOCATIONS {
            return Err(PublicError::invalid_input(
                "custom_locations must contain 1 through 200 points",
                "Split very large point lists across ad sets",
            ));
        }
        for location in locations {
            let radius_range = match location.distance_unit {
                DistanceUnit::Mile => 0.63..=50.0,
                DistanceUnit::Kilometer => 1.0..=80.0,
            };
            if !(-90.0..=90.0).contains(&location.latitude)
                || !(-180.0..=180.0).contains(&location.longitude)
                || !radius_range.contains(&location.radius)
            {
                return Err(PublicError::invalid_input(
                    "custom location is outside Meta's coordinate or radius limits",
                    "Use latitude -90..90, longitude -180..180, and a radius of 0.63-50 miles or 1-80 kilometers",
                ));
            }
        }
    }
    Ok(())
}

fn valid_zip_key(key: &str) -> bool {
    let Some((country, code)) = key.split_once(':') else {
        return false;
    };
    country.len() == 2
        && country.bytes().all(|byte| byte.is_ascii_uppercase())
        && (1..=20).contains(&code.len())
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b' ' || byte == b'-')
}

fn valid_numeric_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_DIGITS
        && value.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{AudienceSizeEstimate, EstimateAudienceSizeInput, build_request, parse_estimate};

    fn minimal_input() -> EstimateAudienceSizeInput {
        serde_json::from_value(json!({
            "ad_account_id": "123",
            "targeting": {
                "geo_locations": {"countries": ["US"]},
                "age_min": 20,
                "age_max": 40,
                "targeting_automation": {"advantage_audience": false}
            }
        }))
        .expect("valid input")
    }

    #[test]
    fn builds_only_the_current_reach_estimate_request() {
        let (endpoint, query) = build_request(&minimal_input()).expect("valid request");
        assert_eq!(endpoint, "act_123/reachestimate");
        assert_eq!(query.len(), 1);
        assert_eq!(query[0].0, "targeting_spec");
        let targeting: Value = serde_json::from_str(&query[0].1).expect("targeting JSON");
        assert_eq!(targeting["geo_locations"]["countries"], json!(["US"]));
        assert_eq!(targeting["targeting_automation"]["advantage_audience"], 0);
        assert!(targeting.get("access_token").is_none());
        assert!(targeting.get("age_range").is_none());
    }

    #[test]
    fn encodes_the_v27_device_automation_opt_out_as_a_flag() {
        let input: EstimateAudienceSizeInput = serde_json::from_value(json!({
            "ad_account_id": "123",
            "targeting": {
                "geo_locations": {"countries": ["US"]},
                "targeting_automation": {
                    "advantage_audience": false,
                    "individual_setting": {"device": false},
                    "creative_audience_pairing": true
                }
            }
        }))
        .expect("valid input");
        let (_, query) = build_request(&input).expect("valid request");
        let targeting: Value = serde_json::from_str(&query[0].1).expect("targeting JSON");
        assert_eq!(
            targeting["targeting_automation"],
            json!({"advantage_audience": 0, "individual_setting": {"device": 0}, "creative_audience_pairing": 1})
        );

        let omitted = minimal_input();
        let (_, query) = build_request(&omitted).expect("valid request");
        let targeting: Value = serde_json::from_str(&query[0].1).expect("targeting JSON");
        assert!(
            targeting["targeting_automation"]
                .get("individual_setting")
                .is_none()
        );
    }

    #[test]
    fn rejects_removed_placements_and_credential_fields() {
        let mut input = serde_json::to_value(minimal_input()).expect("serialize input");
        input["targeting"]["instagram_positions"] = json!(["explore"]);
        assert!(serde_json::from_value::<EstimateAudienceSizeInput>(input).is_err());

        let mut input = serde_json::to_value(minimal_input()).expect("serialize input");
        input["targeting"]["messenger_positions"] = json!(["story"]);
        assert!(serde_json::from_value::<EstimateAudienceSizeInput>(input).is_err());

        let mut input = serde_json::to_value(minimal_input()).expect("serialize input");
        input["targeting"]["facebook_positions"] = json!(["video_feeds"]);
        assert!(serde_json::from_value::<EstimateAudienceSizeInput>(input).is_err());

        let mut input = serde_json::to_value(minimal_input()).expect("serialize input");
        input["meta_access_token"] = json!("secret");
        assert!(serde_json::from_value::<EstimateAudienceSizeInput>(input).is_err());
    }

    #[test]
    fn requires_countries_and_numeric_ids() {
        let mut input = minimal_input();
        input.targeting.geo_locations.countries.clear();
        assert!(build_request(&input).is_err());

        let mut input = minimal_input();
        input.targeting.interests = Some(vec![super::TargetingId {
            id: "not-an-id".to_owned(),
        }]);
        assert!(build_request(&input).is_err());
    }

    #[test]
    fn estimates_city_radius_targeting_without_countries() {
        let mut input = serde_json::to_value(minimal_input()).expect("serialize input");
        input["targeting"]["geo_locations"] =
            json!({"cities": [{"key": "2420605", "radius": 17, "distance_unit": "kilometer"}]});
        let input: EstimateAudienceSizeInput = serde_json::from_value(input).expect("valid input");
        let (_, query) = build_request(&input).expect("valid request");
        let targeting: Value = serde_json::from_str(&query[0].1).expect("targeting JSON");
        assert_eq!(
            targeting["geo_locations"],
            json!({"cities": [{"key": "2420605", "radius": 17, "distance_unit": "kilometer"}]})
        );
    }

    #[test]
    fn requires_matching_publisher_platforms() {
        let mut input = minimal_input();
        input.targeting.publisher_platforms = Some(vec![super::PublisherPlatform::Facebook]);
        input.targeting.instagram_positions = Some(vec![super::InstagramPosition::Stream]);
        assert!(build_request(&input).is_err());
    }

    #[test]
    fn preserves_bounds_without_computing_a_midpoint() {
        let AudienceSizeEstimate {
            estimate_ready,
            users_lower_bound,
            users_upper_bound,
        } = parse_estimate(json!({
            "data": [{
                "estimate_ready": true,
                "users_lower_bound": 100,
                "users_upper_bound": 301
            }]
        }))
        .expect("valid estimate");
        assert!(estimate_ready);
        assert_eq!(users_lower_bound, Some(100));
        assert_eq!(users_upper_bound, Some(301));
    }

    #[test]
    fn preserves_documented_unavailable_and_pending_states() {
        let unavailable = parse_estimate(json!({
            "data": [{
                "estimate_ready": true,
                "users_lower_bound": -1,
                "users_upper_bound": -1
            }]
        }))
        .expect("documented unavailable estimate");
        assert_eq!(unavailable.users_lower_bound, Some(-1));
        assert_eq!(unavailable.users_upper_bound, Some(-1));

        let pending = parse_estimate(json!({
            "data": [{"estimate_ready": false}]
        }))
        .expect("pending estimate");
        assert_eq!(pending.users_lower_bound, None);
        assert_eq!(pending.users_upper_bound, None);
    }
}
