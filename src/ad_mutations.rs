// Copyright (C) 2025 ArmaVita LLC
// SPDX-License-Identifier: AGPL-3.0-only

use reqwest::Url;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use serde_json::Value;

use crate::{
    bounded_json::credential_value,
    error::{PublicError, ToolResponse},
    graph::GraphClient,
    meta_ids::{
        ad_account, numeric_owned as normalize_numeric_id, numeric_value as normalize_numeric_value,
    },
    mutation_result::{ambiguous_mutation_result, mutation_error_without_blind_retry},
    node_identity::{MetaNodeKind, verify_meta_node},
};

const MAX_NAME_CHARS: usize = 256;
const MAX_PRIMARY_TEXT_CHARS: usize = 2_000;
const MAX_HEADLINE_CHARS: usize = 255;
const MAX_DESCRIPTION_CHARS: usize = 1_000;
const MAX_URL_CHARS: usize = 4_096;
const MAX_URL_TAGS_CHARS: usize = 2_048;
const MAX_HASH_CHARS: usize = 128;
const MAX_TEXT_VARIANTS: usize = 5;
const MAX_FLEX_IMAGES: usize = 10;
const MIN_CAROUSEL_CARDS: usize = 2;
const MAX_CAROUSEL_CARDS: usize = 10;
const MAX_RENAME_CHARS: usize = 100;
const MAX_NESTED_SPEC_BYTES: usize = 64 * 1024;
const MAX_DISPLAY_LINK_CHARS: usize = 255;

/// Create an ad from an existing creative. This non-idempotent external mutation
/// defaults to `PAUSED`; a repeated call can create another ad.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateAdInput {
    /// Numeric Meta ad-account ID, with or without the `act_` prefix.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Ad name, from 1 through 256 characters.
    #[schemars(length(min = 1, max = 256))]
    pub name: String,
    /// Numeric destination ad-set ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub ad_set_id: String,
    /// Numeric existing ad-creative ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub ad_creative_id: String,
    /// Delivery status. Defaults to `PAUSED`; `ACTIVE` can begin delivery.
    #[serde(default)]
    #[schemars(default)]
    pub status: AdCreateStatus,
    /// Optional bid amount in account-currency minor units.
    #[schemars(range(min = 1))]
    pub bid_amount: Option<u32>,
    /// Optional website conversion domain without a scheme or path.
    #[schemars(length(min = 1, max = 253))]
    pub conversion_domain: Option<String>,
    /// Optional bounded pixel tracking for offsite conversions.
    pub pixel_tracking: Option<PixelTracking>,
}

/// Update stable writable ad fields. This is idempotent for an unchanged input;
/// setting `ACTIVE` can begin delivery.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAdInput {
    /// Expected owner ad-account ID, with or without the `act_` prefix.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Numeric Meta ad ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub ad_id: String,
    /// New ad name, from 1 through 256 characters.
    #[schemars(length(min = 1, max = 256))]
    pub name: Option<String>,
    /// New delivery status. Deletion is intentionally not exposed here.
    pub status: Option<AdUpdateStatus>,
    /// New bid amount in account-currency minor units.
    #[schemars(range(min = 1))]
    pub bid_amount: Option<u32>,
    /// New website conversion domain without a scheme or path.
    #[schemars(length(min = 1, max = 253))]
    pub conversion_domain: Option<String>,
    /// Swap to this numeric existing ad-creative ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub ad_creative_id: Option<String>,
    /// Replace tracking with bounded offsite-conversion pixel tracking.
    pub pixel_tracking: Option<PixelTracking>,
}

/// Copy an ad through Meta's v26 `/copies` edge. This non-idempotent mutation
/// defaults to `PAUSED`; a repeated call can create another copy.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloneAdInput {
    /// Expected source ad-account ID, with or without the `act_` prefix.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Numeric source ad ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub ad_id: String,
    /// Optional numeric destination ad-set ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub target_ad_set_id: Option<String>,
    /// Status for the copy. Defaults to `PAUSED`; other values can begin delivery.
    #[serde(default)]
    #[schemars(default)]
    pub status: AdCopyStatus,
    /// Optional copy-name suffix. Omit for Meta's localized default.
    #[schemars(length(min = 1, max = 100))]
    pub name_suffix: Option<String>,
}

/// Create an independently reusable ad creative. This non-idempotent external
/// mutation can create another creative if retried after an ambiguous failure.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateAdCreativeInput {
    /// Numeric Meta ad-account ID, with or without the `act_` prefix.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Creative name, from 1 through 256 characters.
    #[schemars(length(min = 1, max = 256))]
    pub name: String,
    /// One closed, typed creative content mode.
    pub content: AdCreativeContent,
    /// Optional query-string tags without a leading `?`; never include secrets.
    #[schemars(length(min = 1, max = 2048))]
    pub url_tags: Option<String>,
    /// Set `true` to opt out of product extensions (Product showcase), which Meta
    /// can enable automatically on eligible creatives since v27. Omit to keep Meta's default.
    pub opt_out_product_extensions: Option<bool>,
    /// Advantage+ creative features to opt in or out of, e.g.
    /// `{"image_touchups": "OPT_IN", "text_optimizations": "OPT_OUT"}`. Meta silently
    /// drops an opt-in the creative is not eligible for; read the creative back to
    /// see what applied. Generative AI features (`creative_stickers`, `image_animation`,
    /// `image_background_gen`, `image_templates`, `image_uncrop`, `text_generation`,
    /// `translate_voiceover`, `video_uncrop`) must be previewed before the ad runs,
    /// so keep ads using them PAUSED until reviewed.
    pub creative_features: Option<BTreeMap<CreativeFeature, FeatureEnrollment>>,
}

/// Advantage+ creative feature keys documented for Graph v27.
#[derive(
    Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum CreativeFeature {
    AdaptToPlacement,
    AddTextOverlay,
    CreativeStickers,
    DescriptionAutomation,
    EnhanceCta,
    ImageAnimation,
    ImageBackgroundGen,
    ImageBrightnessAndContrast,
    ImageTemplates,
    ImageTextTranslation,
    ImageTouchups,
    ImageUncrop,
    InlineComment,
    MediaTypeAutomation,
    PacRelaxation,
    ProductExtensions,
    RevealDetailsOverTime,
    TextGeneration,
    TextOptimizations,
    TextTranslation,
    TranslateVoiceover,
    VideoAutoCrop,
    VideoFiltering,
    VideoUncrop,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FeatureEnrollment {
    OptIn,
    OptOut,
}

/// Build `degrees_of_freedom_spec` from the feature map and the product-extension
/// opt-out. Returns `None` when neither asks for anything.
fn degrees_of_freedom_spec(
    features: Option<&BTreeMap<CreativeFeature, FeatureEnrollment>>,
    opt_out_product_extensions: Option<bool>,
) -> Result<Option<String>, PublicError> {
    let mut features = features.cloned().unwrap_or_default();
    if opt_out_product_extensions == Some(true) {
        if features.get(&CreativeFeature::ProductExtensions) == Some(&FeatureEnrollment::OptIn) {
            return Err(PublicError::invalid_input(
                "opt_out_product_extensions conflicts with product_extensions OPT_IN",
                "Keep one of the two settings",
            ));
        }
        features.insert(
            CreativeFeature::ProductExtensions,
            FeatureEnrollment::OptOut,
        );
    }
    if features.is_empty() {
        return Ok(None);
    }
    let mut spec = serde_json::Map::new();
    for (feature, enrollment) in features {
        let key = serde_json::to_value(feature)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or_else(|| {
                PublicError::invalid_input(
                    "creative_features could not be encoded",
                    "Use the documented feature names",
                )
            })?;
        let mut entry = serde_json::Map::new();
        let status = match enrollment {
            FeatureEnrollment::OptIn => "OPT_IN",
            FeatureEnrollment::OptOut => "OPT_OUT",
        };
        entry.insert("enroll_status".to_owned(), Value::String(status.to_owned()));
        if feature == CreativeFeature::ProductExtensions {
            entry.insert(
                "action_metadata".to_owned(),
                serde_json::json!({"type": "MANUAL"}),
            );
        }
        spec.insert(key, Value::Object(entry));
    }
    serde_json::to_string(&serde_json::json!({"creative_features_spec": spec}))
        .map(Some)
        .map_err(|_| {
            PublicError::invalid_input(
                "creative_features could not be encoded",
                "Use the documented feature names",
            )
        })
}

/// Rename an existing creative. Meta v26 does not permit content/spec updates on
/// the AdCreative node; create a new creative and swap the ad instead.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAdCreativeInput {
    /// Expected owner ad-account ID, with or without the `act_` prefix.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Numeric Meta ad-creative ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub ad_creative_id: String,
    /// New creative name, from 1 through 256 characters.
    #[schemars(length(min = 1, max = 256))]
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PixelTracking {
    /// Numeric Meta pixel/dataset ID for `offsite_conversion` tracking.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub pixel_id: String,
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AdCreateStatus {
    Active,
    #[default]
    Paused,
}

impl AdCreateStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Paused => "PAUSED",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AdUpdateStatus {
    Active,
    Archived,
    Paused,
}

impl AdUpdateStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Archived => "ARCHIVED",
            Self::Paused => "PAUSED",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AdCopyStatus {
    Active,
    InheritedFromSource,
    #[default]
    Paused,
}

impl AdCopyStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::InheritedFromSource => "INHERITED_FROM_SOURCE",
            Self::Paused => "PAUSED",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdCreativeContent {
    /// Reuse an existing Page post identified as `page_id_post_id`.
    ExistingPost {
        #[schemars(
            length(min = 3, max = 129),
            regex(pattern = "^[0-9]{1,64}_[0-9]{1,64}$")
        )]
        object_story_id: String,
    },
    /// Reuse authorized existing Instagram media, including partnership content.
    InstagramMedia {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        source_instagram_media_id: String,
    },
    /// One image with link/story copy.
    Image {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        page_id: String,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        instagram_user_id: Option<String>,
        image: CreativeImageSource,
        #[schemars(length(min = 1, max = 4096), url)]
        link_url: String,
        #[schemars(length(min = 1, max = 2000))]
        primary_text: Option<String>,
        #[schemars(length(min = 1, max = 255))]
        headline: Option<String>,
        #[schemars(length(min = 1, max = 1000))]
        description: Option<String>,
        call_to_action: Option<CreativeCallToAction>,
        /// Display link shown instead of the destination URL (Meta `link_data.caption`),
        /// such as `example.com/offer`. It must reflect the real destination.
        #[schemars(length(min = 1, max = 255))]
        display_link: Option<String>,
        /// Two to five primary texts shown in this one ad, chosen per person by
        /// Meta ("multiple text options"). Use instead of `primary_text`.
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 2000)))]
        primary_text_options: Vec<String>,
        /// Two to five headlines for the same ad. Use instead of `headline`.
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 255)))]
        headline_options: Vec<String>,
        /// Two to five descriptions for the same ad. Use instead of `description`.
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 1000)))]
        description_options: Vec<String>,
    },
    /// One existing Meta video with a required link call to action.
    Video {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        page_id: String,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        instagram_user_id: Option<String>,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        video_id: String,
        /// HTTPS thumbnail image URL. Provide exactly one of `thumbnail_url`
        /// and `thumbnail_image_hash`.
        #[schemars(length(min = 1, max = 4096), url)]
        thumbnail_url: Option<String>,
        /// Thumbnail from the ad account image library (hash from list_ad_images).
        /// Provide exactly one of `thumbnail_url` and `thumbnail_image_hash`.
        #[schemars(length(min = 1, max = 128), regex(pattern = "^[A-Za-z0-9_-]{1,128}$"))]
        thumbnail_image_hash: Option<String>,
        #[schemars(length(min = 1, max = 4096), url)]
        link_url: String,
        #[schemars(length(min = 1, max = 2000))]
        primary_text: Option<String>,
        #[schemars(length(min = 1, max = 255))]
        headline: Option<String>,
        #[schemars(length(min = 1, max = 1000))]
        description: Option<String>,
        call_to_action: CreativeCallToAction,
        /// Display link shown with the call to action (Meta
        /// `call_to_action.value.link_caption`), such as `example.com/watch`.
        #[schemars(length(min = 1, max = 255))]
        display_link: Option<String>,
        /// Two to five primary texts shown in this one ad, chosen per person by
        /// Meta ("multiple text options"). Use instead of `primary_text`.
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 2000)))]
        primary_text_options: Vec<String>,
        /// Two to five headlines for the same ad. Use instead of `headline`.
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 255)))]
        headline_options: Vec<String>,
        /// Two to five descriptions for the same ad. Use instead of `description`.
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 1000)))]
        description_options: Vec<String>,
    },
    /// A bounded two-to-ten-card link carousel.
    Carousel {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        page_id: String,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        instagram_user_id: Option<String>,
        #[schemars(length(min = 1, max = 4096), url)]
        link_url: String,
        #[schemars(length(min = 1, max = 2000))]
        primary_text: Option<String>,
        call_to_action: Option<CreativeCallToAction>,
        /// Display link shown instead of the destination URL (Meta `link_data.caption`).
        #[schemars(length(min = 1, max = 255))]
        display_link: Option<String>,
        #[schemars(length(min = 2, max = 10))]
        cards: Vec<CarouselCard>,
    },
    /// Bounded image and text variants using the documented v26 asset-feed shape.
    FlexibleImage {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        page_id: String,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        instagram_user_id: Option<String>,
        #[schemars(length(min = 1, max = 4096), url)]
        link_url: String,
        #[schemars(length(min = 1, max = 10))]
        images: Vec<CreativeImageSource>,
        #[schemars(length(min = 1, max = 5), inner(length(min = 1, max = 2000)))]
        primary_texts: Vec<String>,
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 255)))]
        headlines: Vec<String>,
        #[serde(default)]
        #[schemars(default, length(max = 5), inner(length(min = 1, max = 1000)))]
        descriptions: Vec<String>,
        call_to_action: Option<CreativeCallToActionType>,
    },
    /// A product-set creative with one closed catalog template.
    Catalog {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        page_id: String,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        instagram_user_id: Option<String>,
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        product_set_id: String,
        #[schemars(length(min = 1, max = 4096), url)]
        link_url: String,
        #[schemars(length(min = 1, max = 2000))]
        primary_text: Option<String>,
        #[schemars(length(min = 1, max = 255))]
        headline: Option<String>,
        #[schemars(length(min = 1, max = 1000))]
        description: Option<String>,
        call_to_action: Option<CreativeCallToActionType>,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CreativeImageSource {
    /// Reuse an image from the ad account's image library.
    Hash {
        #[schemars(length(min = 1, max = 128), regex(pattern = "^[A-Za-z0-9_-]{1,128}$"))]
        hash: String,
    },
    /// Ask Meta to fetch an HTTPS image URL.
    Url {
        #[schemars(length(min = 1, max = 4096), url)]
        url: String,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CarouselCard {
    /// Card destination URL.
    #[schemars(length(min = 1, max = 4096), url)]
    pub link_url: String,
    /// Card headline.
    #[schemars(length(min = 1, max = 255))]
    pub headline: String,
    /// Optional card description.
    #[schemars(length(min = 1, max = 1000))]
    pub description: Option<String>,
    /// Exactly one card media source.
    pub media: CarouselMedia,
    /// Optional card-specific call to action.
    pub call_to_action: Option<CreativeCallToAction>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CarouselMedia {
    Image {
        #[schemars(length(min = 1, max = 128), regex(pattern = "^[A-Za-z0-9_-]{1,128}$"))]
        hash: String,
    },
    Video {
        #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
        video_id: String,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreativeCallToAction {
    /// Button type from the bounded commonly used set.
    pub button: CreativeCallToActionType,
    /// Optional numeric lead-generation form ID.
    #[schemars(length(min = 1, max = 64), regex(pattern = "^[0-9]{1,64}$"))]
    pub lead_form_id: Option<String>,
    /// Messaging app opened by the button (`value.app_destination`). Defaults to
    /// WHATSAPP for WHATSAPP_MESSAGE, INSTAGRAM_DIRECT for INSTAGRAM_MESSAGE and
    /// MESSENGER for MESSAGE_PAGE. Pair messaging buttons with a matching ad-set
    /// `destination_type` and the documented link (for example
    /// `https://api.whatsapp.com/send`).
    pub app_destination: Option<CreativeAppDestination>,
    /// Required for CALL_NOW and only allowed there: an E.164 number such as
    /// `+5511999999999`, sent as the `tel:` button link.
    #[schemars(length(min = 8, max = 16), regex(pattern = "^\\+[1-9][0-9]{6,14}$"))]
    pub phone_number: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreativeAppDestination {
    Messenger,
    Whatsapp,
    InstagramDirect,
}

impl CreativeAppDestination {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Messenger => "MESSENGER",
            Self::Whatsapp => "WHATSAPP",
            Self::InstagramDirect => "INSTAGRAM_DIRECT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreativeCallToActionType {
    AddToCart,
    ApplyNow,
    BookNow,
    /// Meta's "Book now" button for appointment and booking links.
    BookTravel,
    BuyNow,
    /// Phone call button; requires `phone_number`.
    CallNow,
    ContactUs,
    DonateNow,
    Download,
    GetOffer,
    GetQuote,
    /// Instagram Direct conversation button.
    InstagramMessage,
    LearnMore,
    /// Messenger (or Instagram Direct) conversation button.
    MessagePage,
    /// No button is rendered.
    NoButton,
    OrderNow,
    ShopNow,
    SignUp,
    Subscribe,
    WatchMore,
    /// WhatsApp conversation button.
    WhatsappMessage,
}

impl CreativeCallToActionType {
    const fn as_str(self) -> &'static str {
        match self {
            Self::AddToCart => "ADD_TO_CART",
            Self::ApplyNow => "APPLY_NOW",
            Self::BookNow => "BOOK_NOW",
            Self::BookTravel => "BOOK_TRAVEL",
            Self::BuyNow => "BUY_NOW",
            Self::CallNow => "CALL_NOW",
            Self::ContactUs => "CONTACT_US",
            Self::DonateNow => "DONATE_NOW",
            Self::Download => "DOWNLOAD",
            Self::GetOffer => "GET_OFFER",
            Self::GetQuote => "GET_QUOTE",
            Self::InstagramMessage => "INSTAGRAM_MESSAGE",
            Self::LearnMore => "LEARN_MORE",
            Self::MessagePage => "MESSAGE_PAGE",
            Self::NoButton => "NO_BUTTON",
            Self::OrderNow => "ORDER_NOW",
            Self::ShopNow => "SHOP_NOW",
            Self::SignUp => "SIGN_UP",
            Self::Subscribe => "SUBSCRIBE",
            Self::WatchMore => "WATCH_MORE",
            Self::WhatsappMessage => "WHATSAPP_MESSAGE",
        }
    }

    /// Buttons whose value needs more than a type (a `tel:` link or an app
    /// destination) and therefore cannot be used as a bare asset-feed type.
    const fn needs_value(self) -> bool {
        matches!(
            self,
            Self::CallNow | Self::InstagramMessage | Self::MessagePage | Self::WhatsappMessage
        )
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CreatedAd {
    pub ad_id: String,
    /// Requested configured status, not effective review/delivery state.
    pub status: AdCreateStatus,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UpdatedAd {
    pub ad_id: String,
    pub updated: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ClonedAd {
    pub ad_id: String,
    /// Requested configured status, not effective review/delivery state.
    pub status: AdCopyStatus,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CreatedAdCreative {
    pub ad_creative_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UpdatedAdCreative {
    pub ad_creative_id: String,
    pub updated: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct MutationRequest {
    endpoint: String,
    form: Vec<(String, String)>,
}

#[derive(Debug, Serialize)]
struct CreativeReference<'a> {
    creative_id: &'a str,
}

#[derive(Debug, Serialize)]
struct RawStorySpec {
    page_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    instagram_user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_data: Option<RawLinkData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_data: Option<RawVideoData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template_data: Option<RawTemplateData>,
}

#[derive(Debug, Serialize)]
struct RawTemplateData {
    link: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_to_action: Option<RawCallToActionType>,
}

#[derive(Debug, Serialize)]
struct RawCallToActionType {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Debug, Serialize)]
struct RawLinkData {
    link: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_to_action: Option<RawCallToAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    child_attachments: Option<Vec<RawCarouselCard>>,
}

#[derive(Debug, Serialize)]
struct RawVideoData {
    video_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_to_action: Option<RawCallToAction>,
}

#[derive(Debug, Serialize)]
struct RawCarouselCard {
    link: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_to_action: Option<RawCallToAction>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    lead_gen_form_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_destination: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_caption: Option<String>,
}

#[derive(Debug, Serialize)]
struct RawAssetFeedSpec {
    images: Vec<RawAssetImage>,
    bodies: Vec<RawTextAsset>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    titles: Vec<RawTextAsset>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    descriptions: Vec<RawTextAsset>,
    link_urls: Vec<RawLinkAsset>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    call_to_action_types: Vec<&'static str>,
    ad_formats: [&'static str; 1],
}

/// `asset_feed_spec` for one image or video carrying several text options.
/// The media and the call to action stay in `object_story_spec`.
#[derive(Debug, Serialize)]
struct RawTextOptionsFeed {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bodies: Vec<RawTextAsset>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    titles: Vec<RawTextAsset>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    descriptions: Vec<RawTextAsset>,
    optimization_type: &'static str,
}

/// Copy for a single-media creative: either plain fields in
/// `object_story_spec`, or text options in an `asset_feed_spec`.
#[derive(Debug, Default)]
struct SingleMediaCopy {
    message: Option<String>,
    title: Option<String>,
    description: Option<String>,
    feed: Option<RawTextOptionsFeed>,
}

struct CopyField<'a> {
    single: Option<&'a str>,
    options: &'a [String],
    max_chars: usize,
    field: &'static str,
    options_field: &'static str,
    allow_newlines: bool,
}

impl CopyField<'_> {
    fn single(&self) -> Result<Option<String>, PublicError> {
        self.single
            .map(|value| bounded_text(value, self.max_chars, self.field, self.allow_newlines))
            .transpose()
    }

    fn assets(&self) -> Result<Vec<RawTextAsset>, PublicError> {
        if self.options.is_empty() {
            return Ok(self
                .single()?
                .map(|text| vec![RawTextAsset { text }])
                .unwrap_or_default());
        }
        if self.single.is_some() {
            return Err(PublicError::invalid_input(
                format!(
                    "{} and {} cannot be used together",
                    self.field, self.options_field
                ),
                format!("Put every variant in {}", self.options_field),
            ));
        }
        normalized_text_assets(
            self.options,
            2,
            MAX_TEXT_VARIANTS,
            self.max_chars,
            self.options_field,
            self.allow_newlines,
        )
    }
}

fn single_media_copy(
    primary: &CopyField<'_>,
    headline: &CopyField<'_>,
    description: &CopyField<'_>,
) -> Result<SingleMediaCopy, PublicError> {
    let with_options = [primary, headline, description]
        .iter()
        .any(|field| !field.options.is_empty());
    if !with_options {
        return Ok(SingleMediaCopy {
            message: primary.single()?,
            title: headline.single()?,
            description: description.single()?,
            feed: None,
        });
    }
    Ok(SingleMediaCopy {
        feed: Some(RawTextOptionsFeed {
            bodies: primary.assets()?,
            titles: headline.assets()?,
            descriptions: description.assets()?,
            optimization_type: "DEGREES_OF_FREEDOM",
        }),
        ..SingleMediaCopy::default()
    })
}

#[derive(Debug, Serialize)]
struct RawAssetImage {
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Debug, Serialize)]
struct RawTextAsset {
    text: String,
}

#[derive(Debug, Serialize)]
struct RawLinkAsset {
    website_url: String,
}

pub(crate) async fn create_ad(
    graph: &GraphClient,
    input: CreateAdInput,
) -> ToolResponse<CreatedAd> {
    let status = input.status;
    let request = match build_create_ad_request(&input) {
        Ok(request) => request,
        Err(error) => return ToolResponse::error(error),
    };
    let payload = match graph.post_form_json(&request.endpoint, &request.form).await {
        Ok(payload) => payload,
        Err(error) => {
            return ToolResponse::error(mutation_error_without_blind_retry(
                error,
                "Check Meta Ads Manager for the ad before trying again",
            ));
        }
    };
    match created_id(&payload, "ad") {
        Ok(ad_id) => ToolResponse::success(CreatedAd { ad_id, status }),
        Err(error) => ToolResponse::error(error),
    }
}

pub(crate) async fn update_ad(
    graph: &GraphClient,
    input: UpdateAdInput,
) -> ToolResponse<UpdatedAd> {
    let request = match build_update_ad_request(&input) {
        Ok(request) => request,
        Err(error) => return ToolResponse::error(error),
    };
    let ad_id = request.endpoint.clone();
    if let Err(error) =
        verify_meta_node(graph, &ad_id, MetaNodeKind::Ad, Some(&input.ad_account_id)).await
    {
        return ToolResponse::error(error);
    }
    let payload = match graph.post_form_json(&request.endpoint, &request.form).await {
        Ok(payload) => payload,
        Err(error) => return ToolResponse::error(error),
    };
    match confirmed_update(&payload, &ad_id, "ad") {
        Ok(()) => ToolResponse::success(UpdatedAd {
            ad_id,
            updated: true,
        }),
        Err(error) => ToolResponse::error(error),
    }
}

pub(crate) async fn clone_ad(graph: &GraphClient, input: CloneAdInput) -> ToolResponse<ClonedAd> {
    let status = input.status;
    let request = match build_clone_ad_request(&input) {
        Ok(request) => request,
        Err(error) => return ToolResponse::error(error),
    };
    let Some(ad_id) = request.endpoint.strip_suffix("/copies") else {
        return ToolResponse::error(PublicError::internal("unexpected /copies endpoint"));
    };
    if let Err(error) =
        verify_meta_node(graph, ad_id, MetaNodeKind::Ad, Some(&input.ad_account_id)).await
    {
        return ToolResponse::error(error);
    }
    let payload = match graph.post_form_json(&request.endpoint, &request.form).await {
        Ok(payload) => payload,
        Err(error) => {
            return ToolResponse::error(mutation_error_without_blind_retry(
                error,
                "Check Meta Ads Manager for the copied ad before trying again",
            ));
        }
    };
    match copied_ad_id(&payload) {
        Ok(ad_id) => ToolResponse::success(ClonedAd { ad_id, status }),
        Err(error) => ToolResponse::error(error),
    }
}

pub(crate) async fn create_ad_creative(
    graph: &GraphClient,
    input: CreateAdCreativeInput,
) -> ToolResponse<CreatedAdCreative> {
    let request = match build_create_creative_request(&input) {
        Ok(request) => request,
        Err(error) => return ToolResponse::error(error),
    };
    let payload = match graph.post_form_json(&request.endpoint, &request.form).await {
        Ok(payload) => payload,
        Err(error) => {
            return ToolResponse::error(mutation_error_without_blind_retry(
                error,
                "Check the Meta creative library before trying again",
            ));
        }
    };
    match created_id(&payload, "ad creative") {
        Ok(ad_creative_id) => ToolResponse::success(CreatedAdCreative { ad_creative_id }),
        Err(error) => ToolResponse::error(error),
    }
}

pub(crate) async fn update_ad_creative(
    graph: &GraphClient,
    input: UpdateAdCreativeInput,
) -> ToolResponse<UpdatedAdCreative> {
    let request = match build_update_creative_request(&input) {
        Ok(request) => request,
        Err(error) => return ToolResponse::error(error),
    };
    let ad_creative_id = request.endpoint.clone();
    if let Err(error) = verify_meta_node(
        graph,
        &ad_creative_id,
        MetaNodeKind::AdCreative,
        Some(&input.ad_account_id),
    )
    .await
    {
        return ToolResponse::error(error);
    }
    let payload = match graph.post_form_json(&request.endpoint, &request.form).await {
        Ok(payload) => payload,
        Err(error) => return ToolResponse::error(error),
    };
    match confirmed_update(&payload, &ad_creative_id, "ad creative") {
        Ok(()) => ToolResponse::success(UpdatedAdCreative {
            ad_creative_id,
            updated: true,
        }),
        Err(error) => ToolResponse::error(error),
    }
}

fn build_create_ad_request(input: &CreateAdInput) -> Result<MutationRequest, PublicError> {
    let account_id = required_account_id(&input.ad_account_id)?;
    let ad_set_id = required_id(&input.ad_set_id, "ad_set_id", "Use an ID returned by Meta")?;
    let creative_id = required_id(
        &input.ad_creative_id,
        "ad_creative_id",
        "Use the ID returned by create_ad_creative",
    )?;
    let mut form = vec![
        (
            "name".to_owned(),
            required_text(&input.name, MAX_NAME_CHARS, "name")?,
        ),
        ("adset_id".to_owned(), ad_set_id),
        (
            "creative".to_owned(),
            encode_nested(&CreativeReference {
                creative_id: &creative_id,
            })?,
        ),
        ("status".to_owned(), input.status.as_str().to_owned()),
    ];
    append_ad_options(
        &mut form,
        input.bid_amount,
        input.conversion_domain.as_deref(),
        input.pixel_tracking.as_ref(),
    )?;
    Ok(MutationRequest {
        endpoint: format!("{account_id}/ads"),
        form,
    })
}

fn build_update_ad_request(input: &UpdateAdInput) -> Result<MutationRequest, PublicError> {
    let ad_id = required_id(&input.ad_id, "ad_id", "Use the ID returned by list_ads")?;
    let mut form = Vec::with_capacity(6);
    if let Some(name) = &input.name {
        form.push((
            "name".to_owned(),
            required_text(name, MAX_NAME_CHARS, "name")?,
        ));
    }
    if let Some(status) = input.status {
        form.push(("status".to_owned(), status.as_str().to_owned()));
    }
    append_ad_options(
        &mut form,
        input.bid_amount,
        input.conversion_domain.as_deref(),
        input.pixel_tracking.as_ref(),
    )?;
    if let Some(creative_id) = &input.ad_creative_id {
        let creative_id = required_id(
            creative_id,
            "ad_creative_id",
            "Use the ID returned by create_ad_creative",
        )?;
        form.push((
            "creative".to_owned(),
            encode_nested(&CreativeReference {
                creative_id: &creative_id,
            })?,
        ));
    }
    if form.is_empty() {
        return Err(PublicError::invalid_input(
            "at least one ad field must be provided",
            "Set name, status, bid amount, conversion domain, creative, or pixel tracking",
        ));
    }
    Ok(MutationRequest {
        endpoint: ad_id,
        form,
    })
}

fn build_clone_ad_request(input: &CloneAdInput) -> Result<MutationRequest, PublicError> {
    let ad_id = required_id(
        &input.ad_id,
        "ad_id",
        "Use the source ID returned by list_ads",
    )?;
    let mut form = vec![("status_option".to_owned(), input.status.as_str().to_owned())];
    if let Some(ad_set_id) = &input.target_ad_set_id {
        form.push((
            "adset_id".to_owned(),
            required_id(
                ad_set_id,
                "target_ad_set_id",
                "Use a numeric Meta ad-set ID",
            )?,
        ));
    }
    if let Some(suffix) = &input.name_suffix {
        let suffix = bounded_affix(suffix)?;
        #[derive(Serialize)]
        struct RenameOptions<'a> {
            rename_strategy: &'static str,
            rename_suffix: &'a str,
        }
        form.push((
            "rename_options".to_owned(),
            encode_nested(&RenameOptions {
                rename_strategy: "ONLY_TOP_LEVEL_RENAME",
                rename_suffix: &suffix,
            })?,
        ));
    }
    Ok(MutationRequest {
        endpoint: format!("{ad_id}/copies"),
        form,
    })
}

fn build_create_creative_request(
    input: &CreateAdCreativeInput,
) -> Result<MutationRequest, PublicError> {
    let account_id = required_account_id(&input.ad_account_id)?;
    let mut form = vec![(
        "name".to_owned(),
        required_text(&input.name, MAX_NAME_CHARS, "name")?,
    )];
    append_creative_content(&mut form, &input.content)?;
    if let Some(url_tags) = &input.url_tags {
        form.push(("url_tags".to_owned(), bounded_url_tags(url_tags)?));
    }
    if let Some(spec) = degrees_of_freedom_spec(
        input.creative_features.as_ref(),
        input.opt_out_product_extensions,
    )? {
        form.push(("degrees_of_freedom_spec".to_owned(), spec));
    }
    Ok(MutationRequest {
        endpoint: format!("{account_id}/adcreatives"),
        form,
    })
}

fn build_update_creative_request(
    input: &UpdateAdCreativeInput,
) -> Result<MutationRequest, PublicError> {
    let creative_id = required_id(
        &input.ad_creative_id,
        "ad_creative_id",
        "Use the ID returned by list_ad_creatives",
    )?;
    Ok(MutationRequest {
        endpoint: creative_id,
        form: vec![(
            "name".to_owned(),
            required_text(&input.name, MAX_NAME_CHARS, "name")?,
        )],
    })
}

fn append_ad_options(
    form: &mut Vec<(String, String)>,
    bid_amount: Option<u32>,
    conversion_domain: Option<&str>,
    pixel_tracking: Option<&PixelTracking>,
) -> Result<(), PublicError> {
    if let Some(bid_amount) = bid_amount {
        if bid_amount == 0 {
            return Err(PublicError::invalid_input(
                "bid_amount must be greater than zero",
                "Use a positive account-currency minor-unit amount",
            ));
        }
        form.push(("bid_amount".to_owned(), bid_amount.to_string()));
    }
    if let Some(domain) = conversion_domain {
        form.push(("conversion_domain".to_owned(), normalized_domain(domain)?));
    }
    if let Some(tracking) = pixel_tracking {
        let pixel_id = required_id(
            &tracking.pixel_id,
            "pixel_tracking.pixel_id",
            "Use a numeric pixel/dataset ID",
        )?;
        #[derive(Serialize)]
        struct TrackingSpec<'a> {
            #[serde(rename = "action.type")]
            action_type: [&'static str; 1],
            fb_pixel: [&'a str; 1],
        }
        form.push((
            "tracking_specs".to_owned(),
            encode_nested(&[TrackingSpec {
                action_type: ["offsite_conversion"],
                fb_pixel: [&pixel_id],
            }])?,
        ));
    }
    Ok(())
}

fn append_creative_content(
    form: &mut Vec<(String, String)>,
    content: &AdCreativeContent,
) -> Result<(), PublicError> {
    match content {
        AdCreativeContent::ExistingPost { object_story_id } => {
            form.push((
                "object_story_id".to_owned(),
                normalized_story_id(object_story_id)?,
            ));
        }
        AdCreativeContent::InstagramMedia {
            source_instagram_media_id,
        } => {
            form.push((
                "source_instagram_media_id".to_owned(),
                required_id(
                    source_instagram_media_id,
                    "source_instagram_media_id",
                    "Use an authorized media ID returned by the partnership or Instagram reads",
                )?,
            ));
        }
        AdCreativeContent::Image {
            page_id,
            instagram_user_id,
            image,
            link_url,
            primary_text,
            headline,
            description,
            call_to_action,
            display_link,
            primary_text_options,
            headline_options,
            description_options,
        } => {
            let link = https_url(link_url, "link_url")?;
            let (image_hash, picture) = image_link_fields(image)?;
            let caption = optional_display_link(display_link.as_deref())?;
            let copy = copy_fields(
                primary_text.as_deref(),
                primary_text_options,
                headline.as_deref(),
                headline_options,
                description.as_deref(),
                description_options,
            )?;
            let story = RawStorySpec {
                page_id: required_id(page_id, "page_id", "Use a numeric Facebook Page ID")?,
                instagram_user_id: optional_id(instagram_user_id.as_deref(), "instagram_user_id")?,
                link_data: Some(RawLinkData {
                    link: link.clone(),
                    image_hash,
                    picture,
                    message: copy.message,
                    name: copy.title,
                    description: copy.description,
                    caption,
                    call_to_action: raw_call_to_action(call_to_action.as_ref(), &link, None)?,
                    child_attachments: None,
                }),
                video_data: None,
                template_data: None,
            };
            form.push(("object_story_spec".to_owned(), encode_nested(&story)?));
            if let Some(feed) = copy.feed {
                form.push(("asset_feed_spec".to_owned(), encode_nested(&feed)?));
            }
        }
        AdCreativeContent::Video {
            page_id,
            instagram_user_id,
            video_id,
            thumbnail_url,
            thumbnail_image_hash,
            link_url,
            primary_text,
            headline,
            description,
            call_to_action,
            display_link,
            primary_text_options,
            headline_options,
            description_options,
        } => {
            let link = https_url(link_url, "link_url")?;
            let (image_url, image_hash) =
                video_thumbnail(thumbnail_url.as_deref(), thumbnail_image_hash.as_deref())?;
            let copy = copy_fields(
                primary_text.as_deref(),
                primary_text_options,
                headline.as_deref(),
                headline_options,
                description.as_deref(),
                description_options,
            )?;
            let story = RawStorySpec {
                page_id: required_id(page_id, "page_id", "Use a numeric Facebook Page ID")?,
                instagram_user_id: optional_id(instagram_user_id.as_deref(), "instagram_user_id")?,
                link_data: None,
                video_data: Some(RawVideoData {
                    video_id: required_id(video_id, "video_id", "Use a numeric Meta video ID")?,
                    image_url,
                    image_hash,
                    message: copy.message,
                    title: copy.title,
                    link_description: copy.description,
                    call_to_action: raw_call_to_action(
                        Some(call_to_action),
                        &link,
                        optional_display_link(display_link.as_deref())?,
                    )?,
                }),
                template_data: None,
            };
            form.push(("object_story_spec".to_owned(), encode_nested(&story)?));
            if let Some(feed) = copy.feed {
                form.push(("asset_feed_spec".to_owned(), encode_nested(&feed)?));
            }
        }
        AdCreativeContent::Carousel {
            page_id,
            instagram_user_id,
            link_url,
            primary_text,
            call_to_action,
            display_link,
            cards,
        } => {
            if !(MIN_CAROUSEL_CARDS..=MAX_CAROUSEL_CARDS).contains(&cards.len()) {
                return Err(PublicError::invalid_input(
                    "carousel cards must contain between 2 and 10 items",
                    "Provide a bounded Meta carousel",
                ));
            }
            let link = https_url(link_url, "link_url")?;
            let mut raw_cards = Vec::with_capacity(cards.len());
            for card in cards {
                let card_link = https_url(&card.link_url, "cards.link_url")?;
                let (image_hash, video_id) = match &card.media {
                    CarouselMedia::Image { hash } => (Some(normalized_hash(hash)?), None),
                    CarouselMedia::Video { video_id } => (
                        None,
                        Some(required_id(
                            video_id,
                            "cards.media.video_id",
                            "Use a numeric Meta video ID",
                        )?),
                    ),
                };
                raw_cards.push(RawCarouselCard {
                    link: card_link.clone(),
                    name: required_text(&card.headline, MAX_HEADLINE_CHARS, "cards.headline")?,
                    description: optional_text(
                        card.description.as_deref(),
                        MAX_DESCRIPTION_CHARS,
                        "cards.description",
                    )?,
                    image_hash,
                    video_id,
                    call_to_action: raw_call_to_action(
                        card.call_to_action.as_ref(),
                        &card_link,
                        None,
                    )?,
                });
            }
            let story = RawStorySpec {
                page_id: required_id(page_id, "page_id", "Use a numeric Facebook Page ID")?,
                instagram_user_id: optional_id(instagram_user_id.as_deref(), "instagram_user_id")?,
                link_data: Some(RawLinkData {
                    link: link.clone(),
                    image_hash: None,
                    picture: None,
                    message: optional_copy_text(
                        primary_text.as_deref(),
                        MAX_PRIMARY_TEXT_CHARS,
                        "primary_text",
                    )?,
                    name: None,
                    description: None,
                    caption: optional_display_link(display_link.as_deref())?,
                    call_to_action: raw_call_to_action(call_to_action.as_ref(), &link, None)?,
                    child_attachments: Some(raw_cards),
                }),
                video_data: None,
                template_data: None,
            };
            form.push(("object_story_spec".to_owned(), encode_nested(&story)?));
        }
        AdCreativeContent::FlexibleImage {
            page_id,
            instagram_user_id,
            link_url,
            images,
            primary_texts,
            headlines,
            descriptions,
            call_to_action,
        } => {
            if images.is_empty() || images.len() > MAX_FLEX_IMAGES {
                return Err(PublicError::invalid_input(
                    "flexible images must contain between 1 and 10 items",
                    "Use bounded image variants",
                ));
            }
            let link = https_url(link_url, "link_url")?;
            let bodies = normalized_text_assets(
                primary_texts,
                1,
                MAX_TEXT_VARIANTS,
                MAX_PRIMARY_TEXT_CHARS,
                "primary_texts",
                true,
            )?;
            let titles = normalized_text_assets(
                headlines,
                0,
                MAX_TEXT_VARIANTS,
                MAX_HEADLINE_CHARS,
                "headlines",
                false,
            )?;
            let descriptions = normalized_text_assets(
                descriptions,
                0,
                MAX_TEXT_VARIANTS,
                MAX_DESCRIPTION_CHARS,
                "descriptions",
                false,
            )?;
            let raw_images = images
                .iter()
                .map(raw_asset_image)
                .collect::<Result<Vec<_>, _>>()?;
            let story = RawStorySpec {
                page_id: required_id(page_id, "page_id", "Use a numeric Facebook Page ID")?,
                instagram_user_id: optional_id(instagram_user_id.as_deref(), "instagram_user_id")?,
                link_data: None,
                video_data: None,
                template_data: None,
            };
            let feed = RawAssetFeedSpec {
                images: raw_images,
                bodies,
                titles,
                descriptions,
                link_urls: vec![RawLinkAsset { website_url: link }],
                call_to_action_types: type_only_call_to_action(*call_to_action)?
                    .map(|cta| vec![cta.as_str()])
                    .unwrap_or_default(),
                ad_formats: ["SINGLE_IMAGE"],
            };
            form.push(("object_story_spec".to_owned(), encode_nested(&story)?));
            form.push(("asset_feed_spec".to_owned(), encode_nested(&feed)?));
        }
        AdCreativeContent::Catalog {
            page_id,
            instagram_user_id,
            product_set_id,
            link_url,
            primary_text,
            headline,
            description,
            call_to_action,
        } => {
            let link = https_url(link_url, "link_url")?;
            let story = RawStorySpec {
                page_id: required_id(page_id, "page_id", "Use a numeric Facebook Page ID")?,
                instagram_user_id: optional_id(instagram_user_id.as_deref(), "instagram_user_id")?,
                link_data: None,
                video_data: None,
                template_data: Some(RawTemplateData {
                    link,
                    message: optional_copy_text(
                        primary_text.as_deref(),
                        MAX_PRIMARY_TEXT_CHARS,
                        "primary_text",
                    )?,
                    name: optional_text(headline.as_deref(), MAX_HEADLINE_CHARS, "headline")?,
                    description: optional_text(
                        description.as_deref(),
                        MAX_DESCRIPTION_CHARS,
                        "description",
                    )?,
                    call_to_action: type_only_call_to_action(*call_to_action)?
                        .map(|cta| RawCallToActionType { kind: cta.as_str() }),
                }),
            };
            form.push((
                "product_set_id".to_owned(),
                required_id(
                    product_set_id,
                    "product_set_id",
                    "Use an ID returned by list_product_sets",
                )?,
            ));
            form.push(("object_story_spec".to_owned(), encode_nested(&story)?));
        }
    }
    Ok(())
}

fn raw_call_to_action(
    input: Option<&CreativeCallToAction>,
    link: &str,
    link_caption: Option<String>,
) -> Result<Option<RawCallToAction>, PublicError> {
    let Some(input) = input else {
        return Ok(None);
    };
    let button = input.button;
    let lead_gen_form_id =
        optional_id(input.lead_form_id.as_deref(), "call_to_action.lead_form_id")?;
    let phone = input.phone_number.as_deref().map(e164_phone).transpose()?;
    let value_link = match (button, phone) {
        (CreativeCallToActionType::CallNow, Some(phone)) => format!("tel:{phone}"),
        (CreativeCallToActionType::CallNow, None) => {
            return Err(PublicError::invalid_input(
                "CALL_NOW requires call_to_action.phone_number",
                "Provide an E.164 number such as +5511999999999",
            ));
        }
        (_, Some(_)) => {
            return Err(PublicError::invalid_input(
                "call_to_action.phone_number is only used with CALL_NOW",
                "Remove phone_number or use the CALL_NOW button",
            ));
        }
        (_, None) => link.to_owned(),
    };
    let app_destination = cta_app_destination(button, input.app_destination)?;
    if lead_gen_form_id.is_some()
        && (app_destination.is_some()
            || matches!(
                button,
                CreativeCallToActionType::CallNow | CreativeCallToActionType::NoButton
            ))
    {
        return Err(PublicError::invalid_input(
            "call_to_action.lead_form_id cannot be combined with messaging, call, or no-button CTAs",
            "Use a lead-form button such as SIGN_UP or remove lead_form_id",
        ));
    }
    Ok(Some(RawCallToAction {
        kind: button.as_str(),
        value: RawCallToActionValue {
            link: value_link,
            lead_gen_form_id,
            app_destination: app_destination.map(CreativeAppDestination::as_str),
            link_caption,
        },
    }))
}

/// Resolve `value.app_destination` following Meta's messaging-ads guides:
/// WHATSAPP_MESSAGE opens WhatsApp, INSTAGRAM_MESSAGE opens Instagram Direct and
/// MESSAGE_PAGE opens Messenger (or Instagram Direct).
fn cta_app_destination(
    button: CreativeCallToActionType,
    requested: Option<CreativeAppDestination>,
) -> Result<Option<CreativeAppDestination>, PublicError> {
    use CreativeAppDestination as Destination;
    use CreativeCallToActionType as Button;
    let mismatch = |expected: &str| {
        Err(PublicError::invalid_input(
            format!(
                "call_to_action.app_destination does not match the {} button",
                button.as_str()
            ),
            format!("Use {expected} or omit app_destination"),
        ))
    };
    match (button, requested) {
        (Button::WhatsappMessage, None | Some(Destination::Whatsapp)) => {
            Ok(Some(Destination::Whatsapp))
        }
        (Button::WhatsappMessage, Some(_)) => mismatch("WHATSAPP"),
        (Button::InstagramMessage, None | Some(Destination::InstagramDirect)) => {
            Ok(Some(Destination::InstagramDirect))
        }
        (Button::InstagramMessage, Some(_)) => mismatch("INSTAGRAM_DIRECT"),
        (Button::MessagePage, None | Some(Destination::Messenger)) => {
            Ok(Some(Destination::Messenger))
        }
        (Button::MessagePage, Some(Destination::InstagramDirect)) => {
            Ok(Some(Destination::InstagramDirect))
        }
        (Button::MessagePage, Some(Destination::Whatsapp)) => {
            mismatch("MESSENGER or INSTAGRAM_DIRECT (WhatsApp uses WHATSAPP_MESSAGE)")
        }
        (Button::CallNow | Button::NoButton, Some(_)) => Err(PublicError::invalid_input(
            format!(
                "call_to_action.app_destination is not used with {}",
                button.as_str()
            ),
            "Remove app_destination",
        )),
        (_, requested) => Ok(requested),
    }
}

/// Asset-feed and catalog-template buttons carry only a type, so buttons that
/// need a `tel:` link or an app destination are refused there.
fn type_only_call_to_action(
    button: Option<CreativeCallToActionType>,
) -> Result<Option<CreativeCallToActionType>, PublicError> {
    match button {
        Some(button) if button.needs_value() => Err(PublicError::invalid_input(
            format!(
                "{} is not available for this creative kind",
                button.as_str()
            ),
            "Use an image, video, or carousel creative for messaging and call buttons",
        )),
        other => Ok(other),
    }
}

fn e164_phone(raw: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    let digits = value.strip_prefix('+').unwrap_or_default();
    if !(7..=15).contains(&digits.len())
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || digits.starts_with('0')
    {
        return Err(PublicError::invalid_input(
            "call_to_action.phone_number must be an E.164 number",
            "Use + followed by the country code and number, such as +5511999999999",
        ));
    }
    Ok(value.to_owned())
}

fn video_thumbnail(
    url: Option<&str>,
    hash: Option<&str>,
) -> Result<(Option<String>, Option<String>), PublicError> {
    match (url, hash) {
        (Some(url), None) => Ok((Some(https_url(url, "thumbnail_url")?), None)),
        (None, Some(hash)) => Ok((None, Some(normalized_hash(hash)?))),
        _ => Err(PublicError::invalid_input(
            "video creatives need exactly one of thumbnail_url and thumbnail_image_hash",
            "Provide an HTTPS thumbnail URL or an image hash from list_ad_images",
        )),
    }
}

fn optional_display_link(raw: Option<&str>) -> Result<Option<String>, PublicError> {
    raw.map(display_link).transpose()
}

/// Meta requires the display link to be an actual URL that reflects the
/// destination; a bare host with an optional path (`example.com/offer`) or an
/// HTTPS URL is accepted and sent as given.
fn display_link(raw: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    let refuse = || {
        PublicError::invalid_input(
            "display_link must be a short credential-free URL such as example.com/offer",
            "Use a host with an optional path that reflects the real destination",
        )
    };
    if value.is_empty()
        || value.chars().count() > MAX_DISPLAY_LINK_CHARS
        || value
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        || credential_value(value)
    {
        return Err(refuse());
    }
    let candidate = if value.contains("://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    };
    let url = Url::parse(&candidate).map_err(|_| refuse())?;
    let host_ok = url
        .host_str()
        .is_some_and(|host| host.contains('.') && !host.starts_with('.') && !host.ends_with('.'));
    if url.scheme() != "https"
        || !host_ok
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(refuse());
    }
    Ok(value.to_owned())
}

fn image_link_fields(
    image: &CreativeImageSource,
) -> Result<(Option<String>, Option<String>), PublicError> {
    match image {
        CreativeImageSource::Hash { hash } => Ok((Some(normalized_hash(hash)?), None)),
        CreativeImageSource::Url { url } => Ok((None, Some(https_url(url, "image.url")?))),
    }
}

fn copy_fields(
    primary_text: Option<&str>,
    primary_text_options: &[String],
    headline: Option<&str>,
    headline_options: &[String],
    description: Option<&str>,
    description_options: &[String],
) -> Result<SingleMediaCopy, PublicError> {
    single_media_copy(
        &CopyField {
            single: primary_text,
            options: primary_text_options,
            max_chars: MAX_PRIMARY_TEXT_CHARS,
            field: "primary_text",
            options_field: "primary_text_options",
            allow_newlines: true,
        },
        &CopyField {
            single: headline,
            options: headline_options,
            max_chars: MAX_HEADLINE_CHARS,
            field: "headline",
            options_field: "headline_options",
            allow_newlines: false,
        },
        &CopyField {
            single: description,
            options: description_options,
            max_chars: MAX_DESCRIPTION_CHARS,
            field: "description",
            options_field: "description_options",
            allow_newlines: false,
        },
    )
}

fn raw_asset_image(image: &CreativeImageSource) -> Result<RawAssetImage, PublicError> {
    let (hash, url) = image_link_fields(image)?;
    Ok(RawAssetImage { hash, url })
}

fn normalized_text_assets(
    values: &[String],
    min: usize,
    max: usize,
    max_chars: usize,
    field: &str,
    allow_newlines: bool,
) -> Result<Vec<RawTextAsset>, PublicError> {
    if values.len() < min || values.len() > max {
        return Err(PublicError::invalid_input(
            format!("{field} must contain between {min} and {max} items"),
            "Use a bounded set of distinct text variants",
        ));
    }
    let mut output = Vec::with_capacity(values.len());
    for value in values {
        let text = bounded_text(value, max_chars, field, allow_newlines)?;
        if output
            .iter()
            .any(|existing: &RawTextAsset| existing.text == text)
        {
            return Err(PublicError::invalid_input(
                format!("{field} contains duplicate text"),
                "Remove duplicate variants before retrying",
            ));
        }
        output.push(RawTextAsset { text });
    }
    Ok(output)
}

fn required_account_id(raw: &str) -> Result<String, PublicError> {
    ad_account(raw).ok_or_else(|| {
        PublicError::invalid_input(
            "ad_account_id must be a numeric Meta account ID",
            "Use an ID such as `act_123456789` or `123456789`",
        )
    })
}

fn required_id(raw: &str, field: &str, action: &str) -> Result<String, PublicError> {
    normalize_numeric_id(raw).ok_or_else(|| {
        PublicError::invalid_input(
            format!("{field} must be a numeric Meta ID"),
            action.to_owned(),
        )
    })
}

fn optional_id(raw: Option<&str>, field: &str) -> Result<Option<String>, PublicError> {
    raw.map(|value| required_id(value, field, "Use a numeric Meta ID"))
        .transpose()
}

fn normalized_story_id(raw: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    let mut segments = value.split('_');
    let page = segments.next().and_then(normalize_numeric_id);
    let post = segments.next().and_then(normalize_numeric_id);
    match (page, post, segments.next()) {
        (Some(page), Some(post), None) => Ok(format!("{page}_{post}")),
        _ => Err(PublicError::invalid_input(
            "object_story_id must use numeric `page_id_post_id` form",
            "Use the existing Page post identifier returned by Meta",
        )),
    }
}

fn normalized_hash(raw: &str) -> Result<String, PublicError> {
    let value = raw.trim();
    if value.is_empty()
        || value.len() > MAX_HASH_CHARS
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(PublicError::invalid_input(
            "image hash is invalid or too long",
            "Use a hash returned by list_ad_images",
        ));
    }
    Ok(value.to_owned())
}

fn required_text(raw: &str, max_chars: usize, field: &str) -> Result<String, PublicError> {
    bounded_text(raw, max_chars, field, false)
}

fn bounded_text(
    raw: &str,
    max_chars: usize,
    field: &str,
    allow_newlines: bool,
) -> Result<String, PublicError> {
    let value = raw.trim();
    if value.is_empty()
        || value.chars().count() > max_chars
        || value
            .chars()
            .any(|character| character.is_control() && !(allow_newlines && character == '\n'))
    {
        return Err(PublicError::invalid_input(
            format!(
                "{field} must contain 1 to {max_chars} characters without unsupported controls"
            ),
            format!("Provide shorter plain-text {field}"),
        ));
    }
    Ok(value.to_owned())
}

fn optional_text(
    raw: Option<&str>,
    max_chars: usize,
    field: &str,
) -> Result<Option<String>, PublicError> {
    raw.map(|value| required_text(value, max_chars, field))
        .transpose()
}

fn optional_copy_text(
    raw: Option<&str>,
    max_chars: usize,
    field: &str,
) -> Result<Option<String>, PublicError> {
    raw.map(|value| bounded_text(value, max_chars, field, true))
        .transpose()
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
            format!("{field} must be a credential-free HTTPS URL"),
            "Remove embedded credentials and use a public HTTPS destination",
        ));
    }
    Ok(url.to_string())
}

fn normalized_domain(raw: &str) -> Result<String, PublicError> {
    let domain = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || domain
            .bytes()
            .any(|byte| matches!(byte, b'/' | b':' | b'?' | b'#' | b'@'))
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(PublicError::invalid_input(
            "conversion_domain must be a hostname without scheme or path",
            "Use a domain such as www.example.com",
        ));
    }
    Ok(domain)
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

fn bounded_affix(raw: &str) -> Result<String, PublicError> {
    if raw.trim().is_empty()
        || raw.chars().count() > MAX_RENAME_CHARS
        || raw.chars().any(char::is_control)
    {
        return Err(PublicError::invalid_input(
            "name_suffix must contain 1 to 100 characters without controls",
            "Use a short plain-text suffix or omit it",
        ));
    }
    Ok(raw.to_owned())
}

fn encode_nested<T: Serialize>(value: &T) -> Result<String, PublicError> {
    let encoded = serde_json::to_string(value).map_err(|_| {
        PublicError::invalid_input(
            "the nested Meta specification could not be encoded",
            "Use the closed typed creative fields",
        )
    })?;
    if encoded.len() > MAX_NESTED_SPEC_BYTES {
        return Err(PublicError::invalid_input(
            "the nested Meta specification exceeds 64 KiB",
            "Use fewer or shorter creative assets",
        ));
    }
    Ok(encoded)
}

fn created_id(payload: &Value, resource: &str) -> Result<String, PublicError> {
    payload
        .get("id")
        .and_then(normalize_numeric_value)
        .ok_or_else(|| ambiguous_result(format!("Meta did not confirm the new {resource} ID")))
}

fn copied_ad_id(payload: &Value) -> Result<String, PublicError> {
    payload
        .get("copied_ad_id")
        .or_else(|| payload.get("id"))
        .and_then(normalize_numeric_value)
        .ok_or_else(|| ambiguous_result("Meta did not confirm the copied ad ID"))
}

fn confirmed_update(payload: &Value, expected_id: &str, resource: &str) -> Result<(), PublicError> {
    if payload.get("success").and_then(Value::as_bool) == Some(true)
        || payload
            .get("id")
            .and_then(normalize_numeric_value)
            .is_some_and(|id| id == expected_id)
    {
        return Ok(());
    }
    Err(ambiguous_result(format!(
        "Meta did not confirm the {resource} update"
    )))
}

fn ambiguous_result(message: impl Into<String>) -> PublicError {
    ambiguous_mutation_result(
        message,
        "Verify the result in Meta Ads Manager before retrying",
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::error::PublicError;

    use super::{
        AdCopyStatus, AdCreateStatus, AdCreativeContent, AdUpdateStatus, CarouselCard,
        CarouselMedia, CloneAdInput, CreateAdCreativeInput, CreateAdInput, CreativeCallToAction,
        CreativeCallToActionType, CreativeImageSource, MutationRequest, PixelTracking,
        UpdateAdCreativeInput, UpdateAdInput, build_clone_ad_request, build_create_ad_request,
        build_create_creative_request, build_update_ad_request, build_update_creative_request,
    };

    fn form_value<'a>(form: &'a [(String, String)], key: &str) -> Option<&'a str> {
        form.iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn schemas_are_closed_and_publish_safe_defaults() {
        assert!(
            serde_json::from_value::<CreateAdInput>(json!({
                "ad_account_id": "1",
                "name": "Ad",
                "ad_set_id": "2",
                "ad_creative_id": "3",
                "unexpected": true
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<CreateAdCreativeInput>(json!({
                "ad_account_id": "1",
                "name": "Creative",
                "content": {
                    "kind": "existing_post",
                    "object_story_id": "2_3",
                    "unexpected": true
                }
            }))
            .is_err()
        );

        let create = serde_json::from_value::<CreateAdInput>(json!({
            "ad_account_id": "1",
            "name": "Ad",
            "ad_set_id": "2",
            "ad_creative_id": "3"
        }))
        .unwrap();
        assert!(matches!(create.status, AdCreateStatus::Paused));
        let clone = serde_json::from_value::<CloneAdInput>(json!({
            "ad_account_id": "1",
            "ad_id": "4"
        }))
        .unwrap();
        assert!(matches!(clone.status, AdCopyStatus::Paused));

        let schema = serde_json::to_value(rmcp::schemars::schema_for!(CreateAdInput)).unwrap();
        assert_eq!(
            schema.pointer("/properties/status/default"),
            Some(&json!("PAUSED"))
        );
    }

    #[test]
    fn builds_exact_paused_ad_create_form() {
        let request = build_create_ad_request(&CreateAdInput {
            ad_account_id: "123".to_owned(),
            name: " Launch ".to_owned(),
            ad_set_id: "456".to_owned(),
            ad_creative_id: "789".to_owned(),
            status: AdCreateStatus::default(),
            bid_amount: Some(250),
            conversion_domain: Some("WWW.Example.com.".to_owned()),
            pixel_tracking: Some(PixelTracking {
                pixel_id: "999".to_owned(),
            }),
        })
        .unwrap();
        assert_eq!(request.endpoint, "act_123/ads");
        assert_eq!(
            request.form,
            vec![
                ("name".to_owned(), "Launch".to_owned()),
                ("adset_id".to_owned(), "456".to_owned()),
                (
                    "creative".to_owned(),
                    "{\"creative_id\":\"789\"}".to_owned(),
                ),
                ("status".to_owned(), "PAUSED".to_owned()),
                ("bid_amount".to_owned(), "250".to_owned()),
                ("conversion_domain".to_owned(), "www.example.com".to_owned(),),
                (
                    "tracking_specs".to_owned(),
                    "[{\"action.type\":[\"offsite_conversion\"],\"fb_pixel\":[\"999\"]}]"
                        .to_owned(),
                ),
            ]
        );
    }

    #[test]
    fn builds_exact_ad_update_and_rejects_empty_updates() {
        let request = build_update_ad_request(&UpdateAdInput {
            ad_account_id: "act_123".to_owned(),
            ad_id: "100".to_owned(),
            name: Some("Revised".to_owned()),
            status: Some(AdUpdateStatus::Paused),
            bid_amount: None,
            conversion_domain: None,
            ad_creative_id: Some("200".to_owned()),
            pixel_tracking: None,
        })
        .unwrap();
        assert_eq!(request.endpoint, "100");
        assert_eq!(
            request.form,
            vec![
                ("name".to_owned(), "Revised".to_owned()),
                ("status".to_owned(), "PAUSED".to_owned()),
                (
                    "creative".to_owned(),
                    "{\"creative_id\":\"200\"}".to_owned(),
                ),
            ]
        );
        assert!(
            build_update_ad_request(&UpdateAdInput {
                ad_account_id: "act_123".to_owned(),
                ad_id: "100".to_owned(),
                name: None,
                status: None,
                bid_amount: None,
                conversion_domain: None,
                ad_creative_id: None,
                pixel_tracking: None,
            })
            .is_err()
        );
    }

    #[test]
    fn ad_copy_uses_only_documented_v26_parameters() {
        let request = build_clone_ad_request(&CloneAdInput {
            ad_account_id: "act_123".to_owned(),
            ad_id: "300".to_owned(),
            target_ad_set_id: Some("400".to_owned()),
            status: AdCopyStatus::default(),
            name_suffix: Some(" - Copy".to_owned()),
        })
        .unwrap();
        assert_eq!(request.endpoint, "300/copies");
        assert_eq!(
            request.form,
            vec![
                ("status_option".to_owned(), "PAUSED".to_owned()),
                ("adset_id".to_owned(), "400".to_owned()),
                (
                    "rename_options".to_owned(),
                    "{\"rename_strategy\":\"ONLY_TOP_LEVEL_RENAME\",\"rename_suffix\":\" - Copy\"}"
                        .to_owned(),
                ),
            ]
        );
        assert!(form_value(&request.form, "deep_copy").is_none());
        assert!(form_value(&request.form, "creative_parameters").is_none());
    }

    #[test]
    fn builds_exact_simple_image_creative_spec() {
        let request = build_create_creative_request(&CreateAdCreativeInput {
            ad_account_id: "act_1".to_owned(),
            name: "Image creative".to_owned(),
            content: AdCreativeContent::Image {
                page_id: "2".to_owned(),
                instagram_user_id: Some("3".to_owned()),
                image: CreativeImageSource::Hash {
                    hash: "abc_123".to_owned(),
                },
                link_url: "https://example.com/offer".to_owned(),
                primary_text: Some("Primary".to_owned()),
                headline: Some("Headline".to_owned()),
                description: Some("Description".to_owned()),
                call_to_action: Some(CreativeCallToAction {
                    button: CreativeCallToActionType::LearnMore,
                    lead_form_id: Some("4".to_owned()),
                    app_destination: None,
                    phone_number: None,
                }),
                display_link: None,
                primary_text_options: Vec::new(),
                headline_options: Vec::new(),
                description_options: Vec::new(),
            },
            url_tags: Some("utm_source=meta".to_owned()),
            opt_out_product_extensions: None,
            creative_features: None,
        })
        .unwrap();
        assert_eq!(
            request,
            super::MutationRequest {
                endpoint: "act_1/adcreatives".to_owned(),
                form: vec![
                    ("name".to_owned(), "Image creative".to_owned()),
                    (
                        "object_story_spec".to_owned(),
                        "{\"page_id\":\"2\",\"instagram_user_id\":\"3\",\"link_data\":{\"link\":\"https://example.com/offer\",\"image_hash\":\"abc_123\",\"message\":\"Primary\",\"name\":\"Headline\",\"description\":\"Description\",\"call_to_action\":{\"type\":\"LEARN_MORE\",\"value\":{\"link\":\"https://example.com/offer\",\"lead_gen_form_id\":\"4\"}}}}"
                            .to_owned(),
                    ),
                    ("url_tags".to_owned(), "utm_source=meta".to_owned()),
                ],
            }
        );
    }

    #[test]
    fn encodes_advantage_creative_features_and_rejects_conflicts() {
        use super::{CreativeFeature, FeatureEnrollment, degrees_of_freedom_spec};
        use std::collections::BTreeMap;

        let features = BTreeMap::from([
            (CreativeFeature::ImageTouchups, FeatureEnrollment::OptIn),
            (
                CreativeFeature::TextOptimizations,
                FeatureEnrollment::OptOut,
            ),
        ]);
        let spec: serde_json::Value = serde_json::from_str(
            &degrees_of_freedom_spec(Some(&features), Some(true))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            spec,
            serde_json::json!({"creative_features_spec": {
                "image_touchups": {"enroll_status": "OPT_IN"},
                "product_extensions": {"enroll_status": "OPT_OUT", "action_metadata": {"type": "MANUAL"}},
                "text_optimizations": {"enroll_status": "OPT_OUT"}
            }})
        );
        assert_eq!(degrees_of_freedom_spec(None, None).unwrap(), None);
        assert_eq!(degrees_of_freedom_spec(None, Some(false)).unwrap(), None);
        let conflict =
            BTreeMap::from([(CreativeFeature::ProductExtensions, FeatureEnrollment::OptIn)]);
        assert!(degrees_of_freedom_spec(Some(&conflict), Some(true)).is_err());
        let parsed: BTreeMap<CreativeFeature, FeatureEnrollment> =
            serde_json::from_value(serde_json::json!({"video_uncrop": "OPT_IN"})).unwrap();
        assert_eq!(
            parsed[&CreativeFeature::VideoUncrop],
            FeatureEnrollment::OptIn
        );
        assert!(
            serde_json::from_value::<BTreeMap<CreativeFeature, FeatureEnrollment>>(
                serde_json::json!({"standard_enhancements": "OPT_IN"})
            )
            .is_err()
        );
    }

    #[test]
    fn opts_out_of_v27_product_extensions_only_when_asked() {
        let input = |opt_out| CreateAdCreativeInput {
            ad_account_id: "1".to_owned(),
            name: "Image creative".to_owned(),
            content: AdCreativeContent::Image {
                page_id: "2".to_owned(),
                instagram_user_id: None,
                image: CreativeImageSource::Hash {
                    hash: "abc_123".to_owned(),
                },
                link_url: "https://example.com/offer".to_owned(),
                primary_text: None,
                headline: None,
                description: None,
                call_to_action: None,
                display_link: None,
                primary_text_options: Vec::new(),
                headline_options: Vec::new(),
                description_options: Vec::new(),
            },
            url_tags: None,
            opt_out_product_extensions: opt_out,
            creative_features: None,
        };
        let request = build_create_creative_request(&input(Some(true))).unwrap();
        let spec: serde_json::Value = serde_json::from_str(
            form_value(&request.form, "degrees_of_freedom_spec").expect("opt-out spec"),
        )
        .unwrap();
        assert_eq!(
            spec["creative_features_spec"]["product_extensions"]["enroll_status"],
            "OPT_OUT"
        );
        for opt_out in [None, Some(false)] {
            let request = build_create_creative_request(&input(opt_out)).unwrap();
            assert!(form_value(&request.form, "degrees_of_freedom_spec").is_none());
        }
    }

    #[test]
    fn builds_exact_video_creative_and_preserves_copy_line_breaks() {
        let request = build_create_creative_request(&CreateAdCreativeInput {
            ad_account_id: "1".to_owned(),
            name: "Video creative".to_owned(),
            content: AdCreativeContent::Video {
                page_id: "2".to_owned(),
                instagram_user_id: None,
                video_id: "3".to_owned(),
                thumbnail_url: Some("https://cdn.example/video.jpg".to_owned()),
                thumbnail_image_hash: None,
                link_url: "https://example.com/watch".to_owned(),
                primary_text: Some("Watch\nnow".to_owned()),
                headline: Some("Watch".to_owned()),
                description: None,
                call_to_action: CreativeCallToAction {
                    button: CreativeCallToActionType::LearnMore,
                    lead_form_id: None,
                    app_destination: None,
                    phone_number: None,
                },
                display_link: None,
                primary_text_options: Vec::new(),
                headline_options: Vec::new(),
                description_options: Vec::new(),
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        })
        .unwrap();
        assert_eq!(
            request,
            super::MutationRequest {
                endpoint: "act_1/adcreatives".to_owned(),
                form: vec![
                    ("name".to_owned(), "Video creative".to_owned()),
                    (
                        "object_story_spec".to_owned(),
                        "{\"page_id\":\"2\",\"video_data\":{\"video_id\":\"3\",\"image_url\":\"https://cdn.example/video.jpg\",\"message\":\"Watch\\nnow\",\"title\":\"Watch\",\"call_to_action\":{\"type\":\"LEARN_MORE\",\"value\":{\"link\":\"https://example.com/watch\"}}}}"
                            .to_owned(),
                    ),
                ],
            }
        );
    }

    fn video_with_options(
        primary_text: Option<&str>,
        primary_text_options: &[&str],
        headline: Option<&str>,
        headline_options: &[&str],
    ) -> CreateAdCreativeInput {
        let owned = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
        CreateAdCreativeInput {
            ad_account_id: "1".to_owned(),
            name: "Video options".to_owned(),
            content: AdCreativeContent::Video {
                page_id: "2".to_owned(),
                instagram_user_id: Some("5".to_owned()),
                video_id: "3".to_owned(),
                thumbnail_url: Some("https://cdn.example/video.jpg".to_owned()),
                thumbnail_image_hash: None,
                link_url: "https://example.com/book".to_owned(),
                primary_text: primary_text.map(str::to_owned),
                headline: headline.map(str::to_owned),
                description: None,
                call_to_action: CreativeCallToAction {
                    button: CreativeCallToActionType::BookTravel,
                    lead_form_id: None,
                    app_destination: None,
                    phone_number: None,
                },
                display_link: None,
                primary_text_options: owned(primary_text_options),
                headline_options: owned(headline_options),
                description_options: Vec::new(),
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        }
    }

    #[test]
    fn builds_video_with_multiple_text_options_in_one_creative() {
        let request = build_create_creative_request(&video_with_options(
            None,
            &["First\nline", "Second", "Third"],
            Some("Book in Temple Bar"),
            &[],
        ))
        .unwrap();
        assert_eq!(
            form_value(&request.form, "object_story_spec").unwrap(),
            "{\"page_id\":\"2\",\"instagram_user_id\":\"5\",\"video_data\":{\"video_id\":\"3\",\"image_url\":\"https://cdn.example/video.jpg\",\"call_to_action\":{\"type\":\"BOOK_TRAVEL\",\"value\":{\"link\":\"https://example.com/book\"}}}}"
        );
        let feed: serde_json::Value =
            serde_json::from_str(form_value(&request.form, "asset_feed_spec").unwrap()).unwrap();
        assert_eq!(
            feed,
            json!({
                "bodies": [{"text": "First\nline"}, {"text": "Second"}, {"text": "Third"}],
                "titles": [{"text": "Book in Temple Bar"}],
                "optimization_type": "DEGREES_OF_FREEDOM"
            })
        );
    }

    #[test]
    fn rejects_invalid_text_option_combinations() {
        let cases = [
            video_with_options(Some("Single"), &["One", "Two"], None, &[]),
            video_with_options(None, &["Only one"], None, &[]),
            video_with_options(None, &["Same", "Same"], None, &[]),
            video_with_options(None, &["1", "2", "3", "4", "5", "6"], None, &[]),
            video_with_options(None, &["One", "Two"], Some("Title"), &["A", "B"]),
        ];
        for input in cases {
            assert!(build_create_creative_request(&input).is_err());
        }
    }

    #[test]
    fn single_texts_keep_the_plain_video_shape() {
        let request =
            build_create_creative_request(&video_with_options(Some("Hi"), &[], None, &[])).unwrap();
        assert!(form_value(&request.form, "asset_feed_spec").is_none());
        assert!(
            form_value(&request.form, "object_story_spec")
                .unwrap()
                .contains("\"message\":\"Hi\"")
        );
    }

    #[test]
    fn builds_image_with_headline_options() {
        let request = build_create_creative_request(&CreateAdCreativeInput {
            ad_account_id: "1".to_owned(),
            name: "Image options".to_owned(),
            content: AdCreativeContent::Image {
                page_id: "2".to_owned(),
                instagram_user_id: None,
                image: CreativeImageSource::Hash {
                    hash: "abc".to_owned(),
                },
                link_url: "https://example.com/offer".to_owned(),
                primary_text: Some("Body".to_owned()),
                headline: None,
                description: None,
                call_to_action: None,
                display_link: None,
                primary_text_options: Vec::new(),
                headline_options: vec!["One".to_owned(), "Two".to_owned()],
                description_options: Vec::new(),
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        })
        .unwrap();
        let story = form_value(&request.form, "object_story_spec").unwrap();
        assert!(!story.contains("\"message\""));
        let feed: serde_json::Value =
            serde_json::from_str(form_value(&request.form, "asset_feed_spec").unwrap()).unwrap();
        assert_eq!(feed["bodies"], json!([{"text": "Body"}]));
        assert_eq!(feed["titles"], json!([{"text": "One"}, {"text": "Two"}]));
    }

    #[test]
    fn builds_exact_instagram_source_and_catalog_creatives() {
        let instagram = build_create_creative_request(&CreateAdCreativeInput {
            ad_account_id: "9".to_owned(),
            name: "Authorized partner media".to_owned(),
            content: AdCreativeContent::InstagramMedia {
                source_instagram_media_id: "42".to_owned(),
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        })
        .unwrap();
        assert_eq!(
            instagram,
            super::MutationRequest {
                endpoint: "act_9/adcreatives".to_owned(),
                form: vec![
                    ("name".to_owned(), "Authorized partner media".to_owned()),
                    ("source_instagram_media_id".to_owned(), "42".to_owned()),
                ],
            }
        );

        let catalog = build_create_creative_request(&CreateAdCreativeInput {
            ad_account_id: "9".to_owned(),
            name: "Catalog".to_owned(),
            content: AdCreativeContent::Catalog {
                page_id: "10".to_owned(),
                instagram_user_id: Some("11".to_owned()),
                product_set_id: "12".to_owned(),
                link_url: "https://shop.example/products".to_owned(),
                primary_text: Some("Explore the collection".to_owned()),
                headline: Some("Shop now".to_owned()),
                description: Some("Available today".to_owned()),
                call_to_action: Some(CreativeCallToActionType::ShopNow),
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        })
        .unwrap();
        assert_eq!(
            catalog,
            super::MutationRequest {
                endpoint: "act_9/adcreatives".to_owned(),
                form: vec![
                    ("name".to_owned(), "Catalog".to_owned()),
                    ("product_set_id".to_owned(), "12".to_owned()),
                    (
                        "object_story_spec".to_owned(),
                        "{\"page_id\":\"10\",\"instagram_user_id\":\"11\",\"template_data\":{\"link\":\"https://shop.example/products\",\"message\":\"Explore the collection\",\"name\":\"Shop now\",\"description\":\"Available today\",\"call_to_action\":{\"type\":\"SHOP_NOW\"}}}"
                            .to_owned(),
                    ),
                ],
            }
        );
    }

    #[test]
    fn rejects_credentials_in_public_urls_and_tracking_tags() {
        for query in [
            "access_token=synthetic-secret",
            "%61ccess_token=synthetic-secret",
            "provider_token=synthetic-secret",
            "utm_source=meta#%61ccess_token=synthetic-secret",
        ] {
            assert!(
                super::https_url(&format!("https://example.test/?{query}"), "link_url").is_err()
            );
            assert!(super::bounded_url_tags(query).is_err());
        }
        assert!(super::bounded_url_tags("utm_source=meta&campaign={{campaign.name}}").is_ok());
    }

    #[test]
    fn flexible_and_carousel_specs_are_bounded_and_typed() {
        let flexible = build_create_creative_request(&CreateAdCreativeInput {
            ad_account_id: "1".to_owned(),
            name: "Flexible".to_owned(),
            content: AdCreativeContent::FlexibleImage {
                page_id: "2".to_owned(),
                instagram_user_id: None,
                link_url: "https://example.com/".to_owned(),
                images: vec![CreativeImageSource::Url {
                    url: "https://cdn.example.com/image.jpg".to_owned(),
                }],
                primary_texts: vec!["One".to_owned(), "Two".to_owned()],
                headlines: vec!["Headline".to_owned()],
                descriptions: vec![],
                call_to_action: Some(CreativeCallToActionType::ShopNow),
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        })
        .unwrap();
        let feed: Value =
            serde_json::from_str(form_value(&flexible.form, "asset_feed_spec").unwrap()).unwrap();
        assert_eq!(
            feed["images"],
            json!([{"url": "https://cdn.example.com/image.jpg"}])
        );
        assert_eq!(feed["bodies"], json!([{"text": "One"}, {"text": "Two"}]));
        assert_eq!(feed["ad_formats"], json!(["SINGLE_IMAGE"]));

        let invalid_carousel = CreateAdCreativeInput {
            ad_account_id: "1".to_owned(),
            name: "Carousel".to_owned(),
            content: AdCreativeContent::Carousel {
                page_id: "2".to_owned(),
                instagram_user_id: None,
                link_url: "https://example.com/".to_owned(),
                primary_text: None,
                call_to_action: None,
                display_link: None,
                cards: vec![CarouselCard {
                    link_url: "https://example.com/one".to_owned(),
                    headline: "One".to_owned(),
                    description: None,
                    media: CarouselMedia::Video {
                        video_id: "3".to_owned(),
                    },
                    call_to_action: None,
                }],
            },
            url_tags: None,
            opt_out_product_extensions: None,
            creative_features: None,
        };
        assert!(build_create_creative_request(&invalid_carousel).is_err());
    }

    #[test]
    fn creative_update_is_name_only() {
        let request = build_update_creative_request(&UpdateAdCreativeInput {
            ad_account_id: "act_123".to_owned(),
            ad_creative_id: "700".to_owned(),
            name: "Renamed".to_owned(),
        })
        .unwrap();
        assert_eq!(request.endpoint, "700");
        assert_eq!(
            request.form,
            vec![("name".to_owned(), "Renamed".to_owned())]
        );
    }

    #[test]
    fn status_values_match_meta_write_contracts() {
        assert_eq!(AdCreateStatus::Paused.as_str(), "PAUSED");
        assert_eq!(
            AdCopyStatus::InheritedFromSource.as_str(),
            "INHERITED_FROM_SOURCE"
        );
        assert_eq!(AdUpdateStatus::Archived.as_str(), "ARCHIVED");
    }

    fn creative_from(content: Value) -> Result<MutationRequest, PublicError> {
        let input = serde_json::from_value::<CreateAdCreativeInput>(json!({
            "ad_account_id": "act_1",
            "name": "Creative",
            "content": content,
        }))
        .unwrap();
        build_create_creative_request(&input)
    }

    fn story_of(request: &MutationRequest) -> Value {
        serde_json::from_str(form_value(&request.form, "object_story_spec").unwrap()).unwrap()
    }

    fn image_with_cta(link: &str, cta: Value) -> Value {
        json!({
            "kind": "image",
            "page_id": "2",
            "image": {"kind": "hash", "hash": "abc"},
            "link_url": link,
            "call_to_action": cta,
        })
    }

    #[test]
    fn builds_click_to_whatsapp_image_creative_with_default_app_destination() {
        let request = creative_from(image_with_cta(
            "https://api.whatsapp.com/send",
            json!({"button": "WHATSAPP_MESSAGE"}),
        ))
        .unwrap();
        assert_eq!(
            form_value(&request.form, "object_story_spec"),
            Some(
                "{\"page_id\":\"2\",\"link_data\":{\"link\":\"https://api.whatsapp.com/send\",\"image_hash\":\"abc\",\"call_to_action\":{\"type\":\"WHATSAPP_MESSAGE\",\"value\":{\"link\":\"https://api.whatsapp.com/send\",\"app_destination\":\"WHATSAPP\"}}}}"
            )
        );
    }

    #[test]
    fn messaging_call_to_actions_resolve_and_refuse_mismatched_destinations() {
        for (cta, link, kind, destination) in [
            (
                json!({"button": "INSTAGRAM_MESSAGE"}),
                "https://www.instagram.com/",
                "INSTAGRAM_MESSAGE",
                "INSTAGRAM_DIRECT",
            ),
            (
                json!({"button": "MESSAGE_PAGE"}),
                "https://fb.com/messenger_doc/",
                "MESSAGE_PAGE",
                "MESSENGER",
            ),
            (
                json!({"button": "MESSAGE_PAGE", "app_destination": "INSTAGRAM_DIRECT"}),
                "https://www.instagram.com/",
                "MESSAGE_PAGE",
                "INSTAGRAM_DIRECT",
            ),
            (
                json!({"button": "LEARN_MORE", "app_destination": "MESSENGER"}),
                "https://fb.com/messenger_doc/",
                "LEARN_MORE",
                "MESSENGER",
            ),
        ] {
            let story = story_of(&creative_from(image_with_cta(link, cta)).unwrap());
            let value = &story["link_data"]["call_to_action"];
            assert_eq!(value["type"], kind);
            assert_eq!(value["value"]["app_destination"], destination);
            assert_eq!(value["value"]["link"], link);
        }
        let no_button = story_of(
            &creative_from(image_with_cta(
                "https://example.com/",
                json!({"button": "NO_BUTTON"}),
            ))
            .unwrap(),
        );
        assert_eq!(
            no_button["link_data"]["call_to_action"]["type"],
            "NO_BUTTON"
        );
        assert!(
            no_button["link_data"]["call_to_action"]["value"]
                .get("app_destination")
                .is_none()
        );

        for cta in [
            json!({"button": "WHATSAPP_MESSAGE", "app_destination": "MESSENGER"}),
            json!({"button": "INSTAGRAM_MESSAGE", "app_destination": "WHATSAPP"}),
            json!({"button": "MESSAGE_PAGE", "app_destination": "WHATSAPP"}),
            json!({"button": "NO_BUTTON", "app_destination": "MESSENGER"}),
            json!({"button": "WHATSAPP_MESSAGE", "lead_form_id": "9"}),
            json!({"button": "NO_BUTTON", "lead_form_id": "9"}),
        ] {
            assert!(
                creative_from(image_with_cta("https://api.whatsapp.com/send", cta.clone()))
                    .is_err(),
                "{cta} must be refused"
            );
        }
        assert!(
            serde_json::from_value::<CreativeCallToAction>(
                json!({"button": "WHATSAPP_MESSAGE", "app_destination": "TELEGRAM"})
            )
            .is_err()
        );
    }

    #[test]
    fn call_now_requires_e164_phone_and_sends_tel_link() {
        let story = story_of(
            &creative_from(image_with_cta(
                "https://example.com/contact",
                json!({"button": "CALL_NOW", "phone_number": "+5511999999999"}),
            ))
            .unwrap(),
        );
        assert_eq!(story["link_data"]["link"], "https://example.com/contact");
        assert_eq!(
            story["link_data"]["call_to_action"],
            json!({"type": "CALL_NOW", "value": {"link": "tel:+5511999999999"}})
        );
        for cta in [
            json!({"button": "CALL_NOW"}),
            json!({"button": "CALL_NOW", "phone_number": "5511999999999"}),
            json!({"button": "CALL_NOW", "phone_number": "+0511999999"}),
            json!({"button": "CALL_NOW", "phone_number": "+55 11 99999"}),
            json!({"button": "CALL_NOW", "phone_number": "+123"}),
            json!({"button": "CALL_NOW", "phone_number": "+1234567890123456"}),
            json!({"button": "CALL_NOW", "phone_number": "tel:+5511999999999"}),
            json!({"button": "CALL_NOW", "phone_number": "+5511999999999", "app_destination": "WHATSAPP"}),
            json!({"button": "CALL_NOW", "phone_number": "+5511999999999", "lead_form_id": "9"}),
            json!({"button": "LEARN_MORE", "phone_number": "+5511999999999"}),
        ] {
            assert!(
                creative_from(image_with_cta("https://example.com/contact", cta.clone())).is_err(),
                "{cta} must be refused"
            );
        }
    }

    fn video_content(extra: Value) -> Value {
        let mut content = json!({
            "kind": "video",
            "page_id": "2",
            "video_id": "3",
            "link_url": "https://example.com/watch",
            "call_to_action": {"button": "LEARN_MORE"},
        });
        content
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        content
    }

    #[test]
    fn video_thumbnail_accepts_exactly_one_of_url_and_hash() {
        let story = story_of(
            &creative_from(video_content(
                json!({"thumbnail_image_hash": "thumb_hash-1"}),
            ))
            .unwrap(),
        );
        assert_eq!(story["video_data"]["image_hash"], "thumb_hash-1");
        assert!(story["video_data"].get("image_url").is_none());
        let story = story_of(
            &creative_from(video_content(
                json!({"thumbnail_url": "https://cdn.example/thumb.jpg"}),
            ))
            .unwrap(),
        );
        assert_eq!(
            story["video_data"]["image_url"],
            "https://cdn.example/thumb.jpg"
        );
        assert!(story["video_data"].get("image_hash").is_none());
        for extra in [
            json!({}),
            json!({"thumbnail_url": "https://cdn.example/thumb.jpg", "thumbnail_image_hash": "abc"}),
            json!({"thumbnail_image_hash": "bad hash"}),
            json!({"thumbnail_url": "http://cdn.example/thumb.jpg"}),
        ] {
            assert!(
                creative_from(video_content(extra.clone())).is_err(),
                "{extra}"
            );
        }
    }

    #[test]
    fn display_link_maps_to_caption_or_link_caption_and_is_validated() {
        let mut image = image_with_cta("https://example.com/offer", json!({"button": "SHOP_NOW"}));
        image["display_link"] = json!("example.com/offer");
        let story = story_of(&creative_from(image).unwrap());
        assert_eq!(story["link_data"]["caption"], "example.com/offer");

        let story = story_of(
            &creative_from(video_content(json!({
                "thumbnail_image_hash": "abc",
                "display_link": "https://www.example.com/watch",
            })))
            .unwrap(),
        );
        assert_eq!(
            story["video_data"]["call_to_action"]["value"]["link_caption"],
            "https://www.example.com/watch"
        );

        let carousel = json!({
            "kind": "carousel",
            "page_id": "2",
            "link_url": "https://example.com/",
            "display_link": "example.com",
            "cards": [
                {"link_url": "https://example.com/1", "headline": "One", "media": {"kind": "image", "hash": "a"}},
                {"link_url": "https://example.com/2", "headline": "Two", "media": {"kind": "image", "hash": "b"}},
            ],
        });
        let story = story_of(&creative_from(carousel).unwrap());
        assert_eq!(story["link_data"]["caption"], "example.com");

        for display in [
            "",
            "example",
            "http://example.com",
            "example .com",
            "https://user:pw@example.com",
            "example.com/?utm_source=meta",
            "example.com/#top",
            "example.com/?access_token=secret",
            &format!("example.com/{}", "a".repeat(250)),
        ] {
            let mut image =
                image_with_cta("https://example.com/offer", json!({"button": "SHOP_NOW"}));
            image["display_link"] = json!(display);
            assert!(creative_from(image).is_err(), "{display} must be refused");
        }
    }

    #[test]
    fn asset_feed_and_catalog_refuse_value_bound_buttons() {
        let flexible = |cta: &str| {
            json!({
                "kind": "flexible_image",
                "page_id": "2",
                "link_url": "https://example.com/",
                "images": [{"kind": "hash", "hash": "a"}],
                "primary_texts": ["Body"],
                "call_to_action": cta,
            })
        };
        let catalog = |cta: &str| {
            json!({
                "kind": "catalog",
                "page_id": "2",
                "product_set_id": "7",
                "link_url": "https://example.com/",
                "call_to_action": cta,
            })
        };
        for cta in [
            "WHATSAPP_MESSAGE",
            "MESSAGE_PAGE",
            "INSTAGRAM_MESSAGE",
            "CALL_NOW",
        ] {
            assert!(creative_from(flexible(cta)).is_err(), "{cta}");
            assert!(creative_from(catalog(cta)).is_err(), "{cta}");
        }
        assert!(creative_from(flexible("NO_BUTTON")).is_ok());
        assert!(creative_from(catalog("SHOP_NOW")).is_ok());
    }
}
