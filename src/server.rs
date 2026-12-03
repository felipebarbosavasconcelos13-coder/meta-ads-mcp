use std::sync::Arc;

use rmcp::{
    Json, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig, Tool},
    tool, tool_handler, tool_router,
};

use crate::{
    MetaConfig,
    account_controls::{
        AccountControlsList, AccountControlsUpdate, GetAccountControlsInput,
        UpdateAccountControlsInput, get_account_controls, update_account_controls,
    },
    accounts::{
        AdAccount, AdAccountList, ListAdAccountsInput, ReadAdAccountInput, list_ad_accounts,
        read_ad_account,
    },
    ad_mutations::{
        CloneAdInput, ClonedAd, CreateAdCreativeInput, CreateAdInput, CreatedAd, CreatedAdCreative,
        UpdateAdCreativeInput, UpdateAdInput, UpdatedAd, UpdatedAdCreative, clone_ad, create_ad,
        create_ad_creative, update_ad, update_ad_creative,
    },
    ads::{Ad, AdList, ListAdsInput, ReadAdInput, list_ads, read_ad},
    ads_archive::{ArchivedAdList, SearchAdsArchiveInput, search_ads_archive},
    adset_mutations::{
        CloneAdSetInput, ClonedAdSet, CreateAdSetInput, CreatedAdSet, UpdateAdSetInput,
        UpdatedAdSet, clone_ad_set, create_ad_set, update_ad_set,
    },
    adsets::{AdSet, AdSetList, ListAdSetsInput, ReadAdSetInput, list_ad_sets, read_ad_set},
    audience_estimate::{AudienceSizeEstimate, EstimateAudienceSizeInput, estimate_audience_size},
    audience_mutations::{
        CreateCustomAudienceInput, CreateLookalikeAudienceInput, CreatedCustomAudience,
        CustomAudienceMutationAck, DeleteCustomAudienceInput, ManageCustomAudienceUsersInput,
        ManagedAudienceUsers, UpdateCustomAudienceInput, create_custom_audience,
        create_lookalike_audience, delete_custom_audience, manage_custom_audience_users,
        update_custom_audience,
    },
    audiences::{
        CustomAudience, CustomAudienceList, ListCustomAudiencesInput, ReadCustomAudienceInput,
        list_custom_audiences, read_custom_audience,
    },
    auxiliary_mutations::{
        CreateReachFrequencyPredictionInput, CreateThreadsAccountInput,
        CreatedReachFrequencyPrediction, CreatedThreadsAccount,
        GrantBrandedContentAdPermissionInput, GrantedBrandedContentAdPermission,
        RevokeBrandedContentAdPermissionInput, RevokedBrandedContentAdPermission,
        create_reach_frequency_prediction, create_threads_account,
        grant_branded_content_ad_permission, revoke_branded_content_ad_permission,
    },
    auxiliary_reads::{
        BrandedContentPermissionPage, DerivedMetricPage, GetThreadsAccountInput,
        ListAdCustomDerivedMetricsInput, ListBrandedContentAdPermissionsInput,
        ListReachFrequencyPredictionsInput, ListRecommendationsInput, ReachFrequencyPrediction,
        ReachFrequencyPredictionPage, ReadReachFrequencyPredictionInput, RecommendationPage,
        ThreadsAccount, get_threads_account, list_ad_custom_derived_metrics,
        list_branded_content_ad_permissions, list_reach_frequency_predictions,
        list_recommendations, read_reach_frequency_prediction,
    },
    campaign_mutations::{
        CloneCampaignInput, ClonedCampaign, CreateCampaignBudgetScheduleInput, CreateCampaignInput,
        CreatedCampaign, CreatedCampaignBudgetSchedule, UpdateCampaignInput, UpdatedCampaign,
        clone_campaign, create_campaign, create_campaign_budget_schedule, update_campaign,
    },
    campaigns::{
        Campaign, CampaignList, ListCampaignsInput, ReadCampaignInput, list_campaigns,
        read_campaign,
    },
    capi::{SendCapiEventsInput, SentCapiEvents, send_capi_events},
    commerce_mutations::{
        AcceptedProductBatch, BatchProductsInput, UpsertProductInput, UpsertedProduct,
        batch_products, upsert_product,
    },
    commerce_reads::{
        BusinessDatasetList, CustomConversion, CustomConversionList, ListBusinessDatasetsInput,
        ListCustomConversionsInput, ListProductCatalogsInput, ListProductSetsInput,
        ListProductsInput, ProductCatalogList, ProductList, ProductSetList,
        ReadCustomConversionInput, list_business_datasets, list_custom_conversions,
        list_product_catalogs, list_product_sets, list_products, read_custom_conversion,
    },
    creatives::{
        AdCreative, AdCreativeList, AdImageList, AdVideoList, ListAdCreativesInput,
        ListAdImagesInput, ListAdVideosInput, ReadAdCreativeInput, list_ad_creatives,
        list_ad_images, list_ad_videos, read_ad_creative,
    },
    custom_conversion_mutations::{
        CreateCustomConversionInput, CreatedCustomConversion, DeleteCustomConversionInput,
        DeletedCustomConversion, UpdateCustomConversionInput, UpdatedCustomConversion,
        create_custom_conversion, delete_custom_conversion, update_custom_conversion,
    },
    dataset_quality::{DatasetQuality, ReadDatasetQualityInput, read_dataset_quality},
    error::{StartupError, ToolResponse},
    graph::GraphClient,
    insights::{
        CreateInsightsJobInput, CreatedInsightsJob, InsightPage, InsightsJob, ListInsightsInput,
        ReadInsightsJobInput, ReadInsightsJobResultsInput, create_insights_job, list_insights,
        read_insights_job, read_insights_job_results,
    },
    media_read::{ReadAdImageInput, read_ad_image},
    media_uploads::{
        UploadAdImageAssetInput, UploadAdVideoAssetInput, UploadedAdImageAsset,
        UploadedAdVideoAsset, upload_ad_image_asset, upload_ad_video_asset,
    },
    mutation_plan::{
        AppliedMutationPlan, ApplyMutationPlanInput, BuildMutationPlanInput,
        DiscardMutationPlanInput, DiscardedMutationPlan, GetMutationPlanInput, MutationPlanReceipt,
        MutationPlanStore, MutationPlanView, apply_mutation_plan, build_mutation_plan,
        discard_mutation_plan, get_mutation_plan,
    },
    official_bridge::{OfficialBridge, is_allowlisted as is_official_tool},
    pages::{ListPagesInput, PageList, list_pages},
    previews::{AdPreviewList, ListAdPreviewsInput, list_ad_previews},
    reports::{CreateReportInput, PerformanceReport, create_report},
    targeting_search::{
        GeoLocationPage, InterestPage, SearchBehaviorsInput, SearchDemographicsInput,
        SearchGeoLocationsInput, SearchInterestsInput, SuggestInterestsInput,
        TargetingCategoryPage, search_behaviors, search_demographics, search_geo_locations,
        search_interests, suggest_interests,
    },
    usage_log::UsageLog,
};

const SERVER_INSTRUCTIONS: &str = "Use this server for Meta Ads delivery, audiences, reports, media, catalogs, CAPI, partnerships, reach/frequency, and Threads. Keep credentials outside tools; never place access tokens in prompts. Prefer typed tools. For uncommon v27 writes, build and review one frozen request; plans are not atomic. Apply needs APPLY_LIVE_META_ADS_CHANGES; removals need CONFIRM_META_ADS_REMOVALS. Writes are one-shot: reconcile unknown outcomes before retrying. Read current state first; page with next_cursor only as needed.";
/// The tool catalog is fixed for the life of the process, so clients may cache it.
const TOOLS_LIST_TTL_MS: u64 = 60 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct MetaAdsServer {
    tool_router: ToolRouter<Self>,
    pub(crate) graph: GraphClient,
    pub(crate) media_root: Option<std::path::PathBuf>,
    plans: MutationPlanStore,
    /// Proxy to Meta's official MCP server, when enabled: reads, plus the
    /// phase 2 writes with `META_ADS_OFFICIAL_WRITES=on`.
    official: Option<OfficialBridge>,
    /// Local tool usage counter (`META_ADS_USAGE_LOG`); `None` when disabled.
    usage: Option<Arc<UsageLog>>,
}

impl MetaAdsServer {
    pub fn new(config: MetaConfig) -> Result<Self, StartupError> {
        let graph = GraphClient::new(&config)?;
        let mut tool_router = Self::full_tool_router();
        if let Some(enabled) = &config.toolsets {
            for tool in tool_router.list_all() {
                if crate::toolsets::toolset_of(&tool.name)
                    .is_some_and(|set| !enabled.contains(&set))
                {
                    tool_router.remove_route(&tool.name);
                }
            }
        }
        let official_enabled = config
            .toolsets
            .as_ref()
            .is_none_or(|enabled| enabled.contains(&crate::toolsets::Toolset::Official));
        let official = config
            .official_mcp_url
            .filter(|_| official_enabled)
            .map(|url| {
                OfficialBridge::new(url, config.access_token.clone())
                    .with_writes(config.official_writes)
            });
        Ok(Self {
            tool_router,
            graph,
            media_root: config.media_root,
            plans: MutationPlanStore::new(),
            official,
            usage: config.usage_log.map(|path| Arc::new(UsageLog::new(path))),
        })
    }

    /// Every local tool, before the `META_ADS_TOOLSETS` filter.
    fn full_tool_router() -> ToolRouter<Self> {
        Self::tool_router()
            + Self::automation_router()
            + Self::ad_engagement_router()
            + Self::creative_previews_router()
            + Self::ad_inspection_router()
            + Self::ad_library_mutations_router()
            + Self::experiences_router()
            + Self::extensions_router()
            + Self::budget_schedules_router()
            + Self::asset_admin_router()
            + Self::page_media_router()
            + Self::catalog_admin_router()
            + Self::lead_forms_router()
            + Self::engagement_audiences_router()
            + Self::access_token_router()
            + Self::insights_export_router()
            + Self::batch_read_router()
            + Self::diagnostics_router()
            + Self::bulk_duplicate_router()
            + Self::ig_boost_router()
    }

    /// The local tool catalog (without the official bridge's tools).
    pub fn tool_definitions(&self) -> Vec<Tool> {
        self.tool_router.list_all()
    }

    /// Local tools plus the allowlisted official ones. A listing after a failed
    /// connection or dropped session returns at once and the client is notified
    /// when the tools come back. The second value is false when the bridge
    /// returned nothing, so the list must not be cached.
    async fn listed_tools(
        &self,
        peer: rmcp::Peer<rmcp::RoleServer>,
        protocol: Option<rmcp::model::ProtocolVersion>,
    ) -> (Vec<Tool>, bool) {
        let mut tools = self.tool_router.list_all();
        let Some(official) = &self.official else {
            return (tools, true);
        };
        let remote = official.tools_for_listing(peer, protocol).await;
        let complete = !remote.is_empty();
        tools.extend(
            remote
                .into_iter()
                .filter(|tool| !self.tool_router.has_route(&tool.name)),
        );
        (tools, complete)
    }

    /// Local tools plus the allowlisted official ones, waiting for the bridge.
    /// The second value is false when the bridge is enabled but returned
    /// nothing, so the list must not be cached.
    #[cfg(test)]
    async fn all_tools(&self) -> (Vec<Tool>, bool) {
        let mut tools = self.tool_router.list_all();
        let Some(official) = &self.official else {
            return (tools, true);
        };
        let remote = official.tools().await;
        let complete = !remote.is_empty();
        for tool in remote {
            if !self.tool_router.has_route(&tool.name) {
                tools.push(tool);
            }
        }
        (tools, complete)
    }
}

#[tool_router]
impl MetaAdsServer {
    #[tool(
        name = "get_account_controls",
        description = "Read account-wide audience, placement, age, and campaign-error controls.",
        annotations(
            title = "Read Meta account controls",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_account_controls(
        &self,
        Parameters(input): Parameters<GetAccountControlsInput>,
    ) -> Result<Json<ToolResponse<AccountControlsList>>, Json<ToolResponse<AccountControlsList>>>
    {
        get_account_controls(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "update_account_controls",
        description = "Set one or both bounded account-wide audience or placement control objects.",
        annotations(
            title = "Update Meta account controls",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_account_controls(
        &self,
        Parameters(input): Parameters<UpdateAccountControlsInput>,
    ) -> Result<Json<ToolResponse<AccountControlsUpdate>>, Json<ToolResponse<AccountControlsUpdate>>>
    {
        update_account_controls(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_ad_accounts",
        description = "List Meta ad accounts visible to the configured user, with bounded cursor pagination.",
        annotations(
            title = "List Meta ad accounts",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_accounts(
        &self,
        Parameters(input): Parameters<ListAdAccountsInput>,
    ) -> Result<Json<ToolResponse<AdAccountList>>, Json<ToolResponse<AdAccountList>>> {
        list_ad_accounts(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "read_ad_account",
        description = "Read metadata for one Meta ad account by numeric ID.",
        annotations(
            title = "Read Meta ad account",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_ad_account(
        &self,
        Parameters(input): Parameters<ReadAdAccountInput>,
    ) -> Result<Json<ToolResponse<AdAccount>>, Json<ToolResponse<AdAccount>>> {
        read_ad_account(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_campaigns",
        description = "List campaigns for one Meta ad account with bounded v27 filters and cursor pagination.",
        annotations(
            title = "List Meta campaigns",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_campaigns(
        &self,
        Parameters(input): Parameters<ListCampaignsInput>,
    ) -> Result<Json<ToolResponse<CampaignList>>, Json<ToolResponse<CampaignList>>> {
        list_campaigns(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "read_campaign",
        description = "Read compact metadata for one Meta campaign by numeric ID.",
        annotations(
            title = "Read Meta campaign",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_campaign(
        &self,
        Parameters(input): Parameters<ReadCampaignInput>,
    ) -> Result<Json<ToolResponse<Campaign>>, Json<ToolResponse<Campaign>>> {
        read_campaign(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "create_campaign",
        description = "Create one typed Meta campaign; delivery defaults to PAUSED and repeated calls can duplicate it.",
        annotations(
            title = "Create Meta campaign",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_campaign(
        &self,
        Parameters(input): Parameters<CreateCampaignInput>,
    ) -> Result<Json<ToolResponse<CreatedCampaign>>, Json<ToolResponse<CreatedCampaign>>> {
        create_campaign(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "update_campaign",
        description = "Update explicitly supplied fields on one Meta campaign; ACTIVE may begin delivery and ARCHIVED is effectively permanent.",
        annotations(
            title = "Update Meta campaign",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_campaign(
        &self,
        Parameters(input): Parameters<UpdateCampaignInput>,
    ) -> Result<Json<ToolResponse<UpdatedCampaign>>, Json<ToolResponse<UpdatedCampaign>>> {
        update_campaign(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "clone_campaign",
        description = "Copy one Meta campaign through the v27 copies edge; the copy defaults to PAUSED.",
        annotations(
            title = "Clone Meta campaign",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn clone_campaign(
        &self,
        Parameters(input): Parameters<CloneCampaignInput>,
    ) -> Result<Json<ToolResponse<ClonedCampaign>>, Json<ToolResponse<ClonedCampaign>>> {
        clone_campaign(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "create_campaign_budget_schedule",
        description = "Create one bounded high-demand budget schedule; repeated calls can duplicate the schedule.",
        annotations(
            title = "Create Meta campaign budget schedule",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_campaign_budget_schedule(
        &self,
        Parameters(input): Parameters<CreateCampaignBudgetScheduleInput>,
    ) -> Result<
        Json<ToolResponse<CreatedCampaignBudgetSchedule>>,
        Json<ToolResponse<CreatedCampaignBudgetSchedule>>,
    > {
        create_campaign_budget_schedule(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "create_ad_set",
        description = "Create one typed Meta ad set; delivery defaults to PAUSED and repeated calls can duplicate it.",
        annotations(
            title = "Create Meta ad set",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_ad_set(
        &self,
        Parameters(input): Parameters<CreateAdSetInput>,
    ) -> Result<Json<ToolResponse<CreatedAdSet>>, Json<ToolResponse<CreatedAdSet>>> {
        create_ad_set(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "update_ad_set",
        description = "Update explicitly supplied fields on one Meta ad set; ACTIVE may begin delivery and ARCHIVED is effectively permanent.",
        annotations(
            title = "Update Meta ad set",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_ad_set(
        &self,
        Parameters(input): Parameters<UpdateAdSetInput>,
    ) -> Result<Json<ToolResponse<UpdatedAdSet>>, Json<ToolResponse<UpdatedAdSet>>> {
        update_ad_set(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "clone_ad_set",
        description = "Copy one Meta ad set through the v27 copies edge; defaults to PAUSED and can optionally copy child ads.",
        annotations(
            title = "Clone Meta ad set",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn clone_ad_set(
        &self,
        Parameters(input): Parameters<CloneAdSetInput>,
    ) -> Result<Json<ToolResponse<ClonedAdSet>>, Json<ToolResponse<ClonedAdSet>>> {
        clone_ad_set(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_ad_sets",
        description = "List Meta ad sets for an account or campaign with bounded cursor pagination.",
        annotations(
            title = "List Meta ad sets",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_sets(
        &self,
        Parameters(input): Parameters<ListAdSetsInput>,
    ) -> Result<Json<ToolResponse<AdSetList>>, Json<ToolResponse<AdSetList>>> {
        list_ad_sets(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "read_ad_set",
        description = "Read details for one Meta ad set by numeric ID.",
        annotations(
            title = "Read Meta ad set",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_ad_set(
        &self,
        Parameters(input): Parameters<ReadAdSetInput>,
    ) -> Result<Json<ToolResponse<AdSet>>, Json<ToolResponse<AdSet>>> {
        read_ad_set(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_ads",
        description = "List compact Meta ad summaries for an account, campaign, or ad set with cursor pagination.",
        annotations(title = "List Meta ads", read_only_hint = true, open_world_hint = true)
    )]
    async fn list_ads(
        &self,
        Parameters(input): Parameters<ListAdsInput>,
    ) -> Result<Json<ToolResponse<AdList>>, Json<ToolResponse<AdList>>> {
        list_ads(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "read_ad",
        description = "Read compact metadata for one Meta ad by numeric ID.",
        annotations(title = "Read Meta ad", read_only_hint = true, open_world_hint = true)
    )]
    async fn read_ad(
        &self,
        Parameters(input): Parameters<ReadAdInput>,
    ) -> Result<Json<ToolResponse<Ad>>, Json<ToolResponse<Ad>>> {
        read_ad(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "create_ad",
        description = "Create one Meta ad from an existing creative; defaults to PAUSED and repeated calls can duplicate it.",
        annotations(
            title = "Create Meta ad",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_ad(
        &self,
        Parameters(input): Parameters<CreateAdInput>,
    ) -> Result<Json<ToolResponse<CreatedAd>>, Json<ToolResponse<CreatedAd>>> {
        create_ad(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "update_ad",
        description = "Update explicitly supplied fields on one Meta ad; ACTIVE may begin delivery and ARCHIVED is effectively permanent.",
        annotations(
            title = "Update Meta ad",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_ad(
        &self,
        Parameters(input): Parameters<UpdateAdInput>,
    ) -> Result<Json<ToolResponse<UpdatedAd>>, Json<ToolResponse<UpdatedAd>>> {
        update_ad(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "clone_ad",
        description = "Copy one Meta ad through the v27 copies edge; defaults to PAUSED and repeated calls can duplicate it.",
        annotations(
            title = "Clone Meta ad",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn clone_ad(
        &self,
        Parameters(input): Parameters<CloneAdInput>,
    ) -> Result<Json<ToolResponse<ClonedAd>>, Json<ToolResponse<ClonedAd>>> {
        clone_ad(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "create_ad_creative",
        description = "Create one typed reusable Meta ad creative; repeated calls can duplicate it.",
        annotations(
            title = "Create Meta ad creative",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_ad_creative(
        &self,
        Parameters(input): Parameters<CreateAdCreativeInput>,
    ) -> Result<Json<ToolResponse<CreatedAdCreative>>, Json<ToolResponse<CreatedAdCreative>>> {
        create_ad_creative(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "update_ad_creative",
        description = "Rename one Meta ad creative; content is immutable, so replace the creative to change it.",
        annotations(
            title = "Rename Meta ad creative",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_ad_creative(
        &self,
        Parameters(input): Parameters<UpdateAdCreativeInput>,
    ) -> Result<Json<ToolResponse<UpdatedAdCreative>>, Json<ToolResponse<UpdatedAdCreative>>> {
        update_ad_creative(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_ad_image",
        description = "Return one ad's primary image as bounded native MCP image content from approved Meta CDNs.",
        annotations(
            title = "Read Meta ad image",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_ad_image(
        &self,
        Parameters(input): Parameters<ReadAdImageInput>,
    ) -> CallToolResult {
        read_ad_image(&self.graph, input).await
    }

    #[tool(
        name = "upload_ad_image_asset",
        description = "Upload a local JPEG/PNG from META_MEDIA_ROOT, fetch one from a public HTTPS URL, or copy an image across accounts.",
        annotations(
            title = "Upload Meta ad image",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn upload_ad_image_asset(
        &self,
        Parameters(input): Parameters<UploadAdImageAssetInput>,
    ) -> Result<Json<ToolResponse<UploadedAdImageAsset>>, Json<ToolResponse<UploadedAdImageAsset>>>
    {
        upload_ad_image_asset(&self.graph, self.media_root.as_deref(), input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "upload_ad_video_asset",
        description = "Upload one local MP4/MOV from META_MEDIA_ROOT or ask Meta to fetch one public HTTPS video.",
        annotations(
            title = "Upload Meta ad video",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn upload_ad_video_asset(
        &self,
        Parameters(input): Parameters<UploadAdVideoAssetInput>,
    ) -> Result<Json<ToolResponse<UploadedAdVideoAsset>>, Json<ToolResponse<UploadedAdVideoAsset>>>
    {
        upload_ad_video_asset(&self.graph, self.media_root.as_deref(), input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_custom_audiences",
        description = "List compact custom-audience metadata without members, rules, or source payloads.",
        annotations(
            title = "List Meta custom audiences",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_custom_audiences(
        &self,
        Parameters(input): Parameters<ListCustomAudiencesInput>,
    ) -> Result<Json<ToolResponse<CustomAudienceList>>, Json<ToolResponse<CustomAudienceList>>>
    {
        list_custom_audiences(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_custom_audience",
        description = "Read compact aggregate metadata for one custom audience; never returns members.",
        annotations(
            title = "Read Meta custom audience",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_custom_audience(
        &self,
        Parameters(input): Parameters<ReadCustomAudienceInput>,
    ) -> Result<Json<ToolResponse<CustomAudience>>, Json<ToolResponse<CustomAudience>>> {
        read_custom_audience(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "create_custom_audience",
        description = "Create one empty customer-list audience; repeated calls can create duplicates.",
        annotations(
            title = "Create Meta custom audience",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_custom_audience(
        &self,
        Parameters(input): Parameters<CreateCustomAudienceInput>,
    ) -> Result<Json<ToolResponse<CreatedCustomAudience>>, Json<ToolResponse<CreatedCustomAudience>>>
    {
        create_custom_audience(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "update_custom_audience",
        description = "Update the bounded name or description of one customer-list audience.",
        annotations(
            title = "Update Meta custom audience",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_custom_audience(
        &self,
        Parameters(input): Parameters<UpdateCustomAudienceInput>,
    ) -> Result<
        Json<ToolResponse<CustomAudienceMutationAck>>,
        Json<ToolResponse<CustomAudienceMutationAck>>,
    > {
        update_custom_audience(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "delete_custom_audience",
        description = "Permanently delete one custom audience after CONFIRM_META_ADS_REMOVALS; reconcile current state before retrying an ambiguous failure.",
        annotations(
            title = "Delete Meta custom audience",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn delete_custom_audience(
        &self,
        Parameters(input): Parameters<DeleteCustomAudienceInput>,
    ) -> Result<
        Json<ToolResponse<CustomAudienceMutationAck>>,
        Json<ToolResponse<CustomAudienceMutationAck>>,
    > {
        delete_custom_audience(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "manage_custom_audience_users",
        description = "Add, remove, or session-replace bounded customer rows with field-specific hashing; removal or replace requires CONFIRM_META_ADS_REMOVALS.",
        annotations(
            title = "Manage Meta custom-audience users",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn manage_custom_audience_users(
        &self,
        Parameters(input): Parameters<ManageCustomAudienceUsersInput>,
    ) -> Result<Json<ToolResponse<ManagedAudienceUsers>>, Json<ToolResponse<ManagedAudienceUsers>>>
    {
        manage_custom_audience_users(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "create_lookalike_audience",
        description = "Create one typed lookalike; it delivers to the locations of the ad sets using it (v27). Repeated calls can create duplicates.",
        annotations(
            title = "Create Meta lookalike audience",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_lookalike_audience(
        &self,
        Parameters(input): Parameters<CreateLookalikeAudienceInput>,
    ) -> Result<Json<ToolResponse<CreatedCustomAudience>>, Json<ToolResponse<CreatedCustomAudience>>>
    {
        create_lookalike_audience(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "create_custom_conversion",
        description = "Create one bounded custom conversion; repeated calls can create duplicates.",
        annotations(
            title = "Create Meta custom conversion",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_custom_conversion(
        &self,
        Parameters(input): Parameters<CreateCustomConversionInput>,
    ) -> Result<
        Json<ToolResponse<CreatedCustomConversion>>,
        Json<ToolResponse<CreatedCustomConversion>>,
    > {
        create_custom_conversion(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "update_custom_conversion",
        description = "Update only the current writable name, description, or default value fields.",
        annotations(
            title = "Update Meta custom conversion",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn update_custom_conversion(
        &self,
        Parameters(input): Parameters<UpdateCustomConversionInput>,
    ) -> Result<
        Json<ToolResponse<UpdatedCustomConversion>>,
        Json<ToolResponse<UpdatedCustomConversion>>,
    > {
        update_custom_conversion(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "delete_custom_conversion",
        description = "Archive or delete one custom conversion after CONFIRM_META_ADS_REMOVALS; reconcile current state before retrying an ambiguous failure.",
        annotations(
            title = "Delete Meta custom conversion",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn delete_custom_conversion(
        &self,
        Parameters(input): Parameters<DeleteCustomConversionInput>,
    ) -> Result<
        Json<ToolResponse<DeletedCustomConversion>>,
        Json<ToolResponse<DeletedCustomConversion>>,
    > {
        delete_custom_conversion(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "search_ads_archive",
        description = "Search Meta's public Ads Library with typed v27 filters and bounded cursor results.",
        annotations(
            title = "Search Meta Ads Library",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn search_ads_archive(
        &self,
        Parameters(input): Parameters<SearchAdsArchiveInput>,
    ) -> Result<Json<ToolResponse<ArchivedAdList>>, Json<ToolResponse<ArchivedAdList>>> {
        search_ads_archive(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_ad_creatives",
        description = "List compact creative metadata attached to one ad without large story or asset-feed specs.",
        annotations(
            title = "List Meta ad creatives",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_creatives(
        &self,
        Parameters(input): Parameters<ListAdCreativesInput>,
    ) -> Result<Json<ToolResponse<AdCreativeList>>, Json<ToolResponse<AdCreativeList>>> {
        list_ad_creatives(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_ad_creative",
        description = "Read compact metadata for one Meta ad creative by numeric ID.",
        annotations(
            title = "Read Meta ad creative",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_ad_creative(
        &self,
        Parameters(input): Parameters<ReadAdCreativeInput>,
    ) -> Result<Json<ToolResponse<AdCreative>>, Json<ToolResponse<AdCreative>>> {
        read_ad_creative(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_ad_images",
        description = "List bounded ad-image metadata for an account; returns hashes and URLs, never image bytes.",
        annotations(
            title = "List Meta ad images",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_images(
        &self,
        Parameters(input): Parameters<ListAdImagesInput>,
    ) -> Result<Json<ToolResponse<AdImageList>>, Json<ToolResponse<AdImageList>>> {
        list_ad_images(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_ad_videos",
        description = "List bounded ad-video metadata for an account; never returns source media bytes.",
        annotations(
            title = "List Meta ad videos",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_videos(
        &self,
        Parameters(input): Parameters<ListAdVideosInput>,
    ) -> Result<Json<ToolResponse<AdVideoList>>, Json<ToolResponse<AdVideoList>>> {
        list_ad_videos(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_insights",
        description = "Read bounded Meta Insights rows without aggregating non-additive metrics such as reach. Prefer page_size 25-50 at ad level to avoid oversized model output.",
        annotations(
            title = "List Meta Ads insights",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_insights(
        &self,
        Parameters(input): Parameters<ListInsightsInput>,
    ) -> Result<Json<ToolResponse<InsightPage>>, Json<ToolResponse<InsightPage>>> {
        list_insights(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "create_insights_job",
        description = "Start one async Meta Insights report run; repeated calls can create duplicate jobs.",
        annotations(
            title = "Create Meta Insights job",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_insights_job(
        &self,
        Parameters(input): Parameters<CreateInsightsJobInput>,
    ) -> Result<Json<ToolResponse<CreatedInsightsJob>>, Json<ToolResponse<CreatedInsightsJob>>>
    {
        create_insights_job(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_insights_job",
        description = "Read status and bounded error metadata for one async Meta Insights report run.",
        annotations(
            title = "Read Meta Insights job",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_insights_job(
        &self,
        Parameters(input): Parameters<ReadInsightsJobInput>,
    ) -> Result<Json<ToolResponse<InsightsJob>>, Json<ToolResponse<InsightsJob>>> {
        read_insights_job(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_insights_job_results",
        description = "Read one bounded cursor page from a completed async Meta Insights report run.",
        annotations(
            title = "Read Meta Insights job results",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_insights_job_results(
        &self,
        Parameters(input): Parameters<ReadInsightsJobResultsInput>,
    ) -> Result<Json<ToolResponse<InsightPage>>, Json<ToolResponse<InsightPage>>> {
        read_insights_job_results(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_product_catalogs",
        description = "List compact product-catalog metadata owned by one Meta business.",
        annotations(
            title = "List Meta product catalogs",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_product_catalogs(
        &self,
        Parameters(input): Parameters<ListProductCatalogsInput>,
    ) -> Result<Json<ToolResponse<ProductCatalogList>>, Json<ToolResponse<ProductCatalogList>>>
    {
        list_product_catalogs(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_products",
        description = "List compact products from one Meta catalog without descriptions or media arrays.",
        annotations(
            title = "List Meta catalog products",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_products(
        &self,
        Parameters(input): Parameters<ListProductsInput>,
    ) -> Result<Json<ToolResponse<ProductList>>, Json<ToolResponse<ProductList>>> {
        list_products(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_product_sets",
        description = "List bounded product-set metadata and compact filter text from one catalog.",
        annotations(
            title = "List Meta product sets",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_product_sets(
        &self,
        Parameters(input): Parameters<ListProductSetsInput>,
    ) -> Result<Json<ToolResponse<ProductSetList>>, Json<ToolResponse<ProductSetList>>> {
        list_product_sets(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "upsert_product",
        description = "Create or update one catalog product by stable retailer ID through Meta's v27 product edge.",
        annotations(
            title = "Upsert Meta catalog product",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn upsert_product(
        &self,
        Parameters(input): Parameters<UpsertProductInput>,
    ) -> Result<Json<ToolResponse<UpsertedProduct>>, Json<ToolResponse<UpsertedProduct>>> {
        upsert_product(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "batch_products",
        description = "Submit bounded catalog upserts and deletions; delete operations require CONFIRM_META_ADS_REMOVALS, and ambiguous outcomes require reconciliation.",
        annotations(
            title = "Batch Meta catalog products",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn batch_products(
        &self,
        Parameters(input): Parameters<BatchProductsInput>,
    ) -> Result<Json<ToolResponse<AcceptedProductBatch>>, Json<ToolResponse<AcceptedProductBatch>>>
    {
        batch_products(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_custom_conversions",
        description = "List compact custom-conversion metadata for one Meta ad account.",
        annotations(
            title = "List Meta custom conversions",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_custom_conversions(
        &self,
        Parameters(input): Parameters<ListCustomConversionsInput>,
    ) -> Result<Json<ToolResponse<CustomConversionList>>, Json<ToolResponse<CustomConversionList>>>
    {
        list_custom_conversions(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_custom_conversion",
        description = "Read one custom conversion, with bounded rule text and explicit truncation flags.",
        annotations(
            title = "Read Meta custom conversion",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_custom_conversion(
        &self,
        Parameters(input): Parameters<ReadCustomConversionInput>,
    ) -> Result<Json<ToolResponse<CustomConversion>>, Json<ToolResponse<CustomConversion>>> {
        read_custom_conversion(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_business_datasets",
        description = "List compact Ads Dataset metadata from a Meta business's current ads_dataset edge.",
        annotations(
            title = "List Meta business datasets",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_business_datasets(
        &self,
        Parameters(input): Parameters<ListBusinessDatasetsInput>,
    ) -> Result<Json<ToolResponse<BusinessDatasetList>>, Json<ToolResponse<BusinessDatasetList>>>
    {
        list_business_datasets(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "read_dataset_quality",
        description = "Read compact ingestion and matching quality for one Ads Dataset owned by a Meta business.",
        annotations(
            title = "Read Meta dataset quality",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_dataset_quality(
        &self,
        Parameters(input): Parameters<ReadDatasetQualityInput>,
    ) -> Result<Json<ToolResponse<DatasetQuality>>, Json<ToolResponse<DatasetQuality>>> {
        read_dataset_quality(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "send_capi_events",
        description = "Submit a bounded Conversions API event batch; matchable PII is normalized and SHA-256 hashed locally.",
        annotations(
            title = "Send Meta Conversions API events",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn send_capi_events(
        &self,
        Parameters(input): Parameters<SendCapiEventsInput>,
    ) -> Result<Json<ToolResponse<SentCapiEvents>>, Json<ToolResponse<SentCapiEvents>>> {
        send_capi_events(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_ad_previews",
        description = "Render one bounded Meta ad-preview format; defaults to desktop feed to avoid probe requests.",
        annotations(
            title = "Render Meta ad preview",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_previews(
        &self,
        Parameters(input): Parameters<ListAdPreviewsInput>,
    ) -> Result<Json<ToolResponse<AdPreviewList>>, Json<ToolResponse<AdPreviewList>>> {
        list_ad_previews(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "search_interests",
        description = "Autocomplete current Meta interest targets with bounded audience-size ranges.",
        annotations(
            title = "Search Meta interests",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn search_interests(
        &self,
        Parameters(input): Parameters<SearchInterestsInput>,
    ) -> Result<Json<ToolResponse<InterestPage>>, Json<ToolResponse<InterestPage>>> {
        search_interests(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "suggest_interests",
        description = "Suggest related Meta interest targets from a bounded list of seed names.",
        annotations(
            title = "Suggest Meta interests",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn suggest_interests(
        &self,
        Parameters(input): Parameters<SuggestInterestsInput>,
    ) -> Result<Json<ToolResponse<InterestPage>>, Json<ToolResponse<InterestPage>>> {
        suggest_interests(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "estimate_audience_size",
        description = "Estimate a bounded common v27 targeting spec as readiness plus lower and upper user bounds.",
        annotations(
            title = "Estimate Meta audience size",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn estimate_audience_size(
        &self,
        Parameters(input): Parameters<EstimateAudienceSizeInput>,
    ) -> Result<Json<ToolResponse<AudienceSizeEstimate>>, Json<ToolResponse<AudienceSizeEstimate>>>
    {
        estimate_audience_size(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "search_behaviors",
        description = "List current Meta behavior-targeting categories with bounded cursor pagination.",
        annotations(
            title = "Search Meta behaviors",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn search_behaviors(
        &self,
        Parameters(input): Parameters<SearchBehaviorsInput>,
    ) -> Result<Json<ToolResponse<TargetingCategoryPage>>, Json<ToolResponse<TargetingCategoryPage>>>
    {
        search_behaviors(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "search_demographics",
        description = "List one current Meta demographic targeting class with bounded cursor pagination.",
        annotations(
            title = "Search Meta demographics",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn search_demographics(
        &self,
        Parameters(input): Parameters<SearchDemographicsInput>,
    ) -> Result<Json<ToolResponse<TargetingCategoryPage>>, Json<ToolResponse<TargetingCategoryPage>>>
    {
        search_demographics(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "search_geo_locations",
        description = "Autocomplete current Meta geo targets and return stable keys plus compact hierarchy data.",
        annotations(
            title = "Search Meta geo locations",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn search_geo_locations(
        &self,
        Parameters(input): Parameters<SearchGeoLocationsInput>,
    ) -> Result<Json<ToolResponse<GeoLocationPage>>, Json<ToolResponse<GeoLocationPage>>> {
        search_geo_locations(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_pages",
        description = "List or filter user-promotable, business-owned, or business-client Facebook Pages.",
        annotations(
            title = "List Facebook Pages",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_pages(
        &self,
        Parameters(input): Parameters<ListPagesInput>,
    ) -> Result<Json<ToolResponse<PageList>>, Json<ToolResponse<PageList>>> {
        list_pages(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "create_report",
        description = "Create a compact read-only performance summary for one Meta object and optional comparison period.",
        annotations(
            title = "Summarize Meta Ads performance",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn create_report(
        &self,
        Parameters(input): Parameters<CreateReportInput>,
    ) -> Result<Json<ToolResponse<PerformanceReport>>, Json<ToolResponse<PerformanceReport>>> {
        create_report(&self.graph, input).await.into_mcp_result()
    }

    #[tool(
        name = "list_ad_custom_derived_metrics",
        description = "List bounded custom derived metrics owned by one Meta Business under the v27 contract.",
        annotations(
            title = "List Meta custom derived metrics",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_ad_custom_derived_metrics(
        &self,
        Parameters(input): Parameters<ListAdCustomDerivedMetricsInput>,
    ) -> Result<Json<ToolResponse<DerivedMetricPage>>, Json<ToolResponse<DerivedMetricPage>>> {
        list_ad_custom_derived_metrics(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_recommendations",
        description = "List advisory account recommendations without provider action payloads or signatures.",
        annotations(
            title = "List Meta account recommendations",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_recommendations(
        &self,
        Parameters(input): Parameters<ListRecommendationsInput>,
    ) -> Result<Json<ToolResponse<RecommendationPage>>, Json<ToolResponse<RecommendationPage>>>
    {
        list_recommendations(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_branded_content_ad_permissions",
        description = "List account-level partnership-ad permissions for one Instagram professional account.",
        annotations(
            title = "List Meta partnership-ad permissions",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_branded_content_ad_permissions(
        &self,
        Parameters(input): Parameters<ListBrandedContentAdPermissionsInput>,
    ) -> Result<
        Json<ToolResponse<BrandedContentPermissionPage>>,
        Json<ToolResponse<BrandedContentPermissionPage>>,
    > {
        list_branded_content_ad_permissions(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "grant_branded_content_ad_permission",
        description = "Grant one creator partnership-ad permission; verify current permissions before retrying an ambiguous failure.",
        annotations(
            title = "Grant Meta partnership-ad permission",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn grant_branded_content_ad_permission(
        &self,
        Parameters(input): Parameters<GrantBrandedContentAdPermissionInput>,
    ) -> Result<
        Json<ToolResponse<GrantedBrandedContentAdPermission>>,
        Json<ToolResponse<GrantedBrandedContentAdPermission>>,
    > {
        grant_branded_content_ad_permission(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "revoke_branded_content_ad_permission",
        description = "Revoke one creator partnership-ad permission after CONFIRM_META_ADS_REMOVALS; verify current permissions before retrying an ambiguous failure.",
        annotations(
            title = "Revoke Meta partnership-ad permission",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn revoke_branded_content_ad_permission(
        &self,
        Parameters(input): Parameters<RevokeBrandedContentAdPermissionInput>,
    ) -> Result<
        Json<ToolResponse<RevokedBrandedContentAdPermission>>,
        Json<ToolResponse<RevokedBrandedContentAdPermission>>,
    > {
        revoke_branded_content_ad_permission(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "build_mutation_plan",
        description = "Freeze one bounded Graph v27 create, update, or delete plan for campaigns, ad sets, ads, creatives, custom audiences, or reach/frequency. Common delivery writes are validate-only checked; no live change occurs until apply_mutation_plan.",
        annotations(
            title = "Build a Meta Ads mutation plan",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn build_mutation_plan(
        &self,
        Parameters(input): Parameters<BuildMutationPlanInput>,
    ) -> Result<Json<ToolResponse<MutationPlanReceipt>>, Json<ToolResponse<MutationPlanReceipt>>>
    {
        build_mutation_plan(&self.graph, &self.plans, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "apply_mutation_plan",
        description = "Send one reviewed, frozen Meta request once per apply. Requires APPLY_LIVE_META_ADS_CHANGES; deletes, status=DELETED, and reach/frequency cancel or release also require CONFIRM_META_ADS_REMOVALS.",
        annotations(
            title = "Apply a Meta Ads mutation plan",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn apply_mutation_plan(
        &self,
        Parameters(input): Parameters<ApplyMutationPlanInput>,
    ) -> Result<Json<ToolResponse<AppliedMutationPlan>>, Json<ToolResponse<AppliedMutationPlan>>>
    {
        apply_mutation_plan(&self.graph, &self.plans, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "get_mutation_plan",
        description = "Read one unexpired local Meta mutation-plan preview and status without exposing its frozen form.",
        annotations(
            title = "Read a Meta Ads mutation plan",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_mutation_plan(
        &self,
        Parameters(input): Parameters<GetMutationPlanInput>,
    ) -> Result<Json<ToolResponse<MutationPlanView>>, Json<ToolResponse<MutationPlanView>>> {
        get_mutation_plan(&self.plans, input).into_mcp_result()
    }

    #[tool(
        name = "discard_mutation_plan",
        description = "Discard one pending local Meta mutation plan without contacting Meta.",
        annotations(
            title = "Discard a Meta Ads mutation plan",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn discard_mutation_plan(
        &self,
        Parameters(input): Parameters<DiscardMutationPlanInput>,
    ) -> Result<Json<ToolResponse<DiscardedMutationPlan>>, Json<ToolResponse<DiscardedMutationPlan>>>
    {
        discard_mutation_plan(&self.plans, input).into_mcp_result()
    }

    #[tool(
        name = "read_reach_frequency_prediction",
        description = "Read one bounded Meta reach-and-frequency prediction and its capped budget curve.",
        annotations(
            title = "Read Meta reach-and-frequency prediction",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_reach_frequency_prediction(
        &self,
        Parameters(input): Parameters<ReadReachFrequencyPredictionInput>,
    ) -> Result<
        Json<ToolResponse<ReachFrequencyPrediction>>,
        Json<ToolResponse<ReachFrequencyPrediction>>,
    > {
        read_reach_frequency_prediction(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "list_reach_frequency_predictions",
        description = "List compact reach-and-frequency predictions for one reservation-capable ad account.",
        annotations(
            title = "List Meta reach-and-frequency predictions",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn list_reach_frequency_predictions(
        &self,
        Parameters(input): Parameters<ListReachFrequencyPredictionsInput>,
    ) -> Result<
        Json<ToolResponse<ReachFrequencyPredictionPage>>,
        Json<ToolResponse<ReachFrequencyPredictionPage>>,
    > {
        list_reach_frequency_predictions(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "create_reach_frequency_prediction",
        description = "Create one bounded Graph v27 budget-to-reach quote without reserving inventory; verify the prediction list before retrying an ambiguous failure.",
        annotations(
            title = "Create Meta reach/frequency prediction",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_reach_frequency_prediction(
        &self,
        Parameters(input): Parameters<CreateReachFrequencyPredictionInput>,
    ) -> Result<
        Json<ToolResponse<CreatedReachFrequencyPrediction>>,
        Json<ToolResponse<CreatedReachFrequencyPrediction>>,
    > {
        create_reach_frequency_prediction(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "get_threads_account",
        description = "Resolve an associated, Instagram-backed, or Page-backed Threads account relationship.",
        annotations(
            title = "Resolve Meta Threads account",
            read_only_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_threads_account(
        &self,
        Parameters(input): Parameters<GetThreadsAccountInput>,
    ) -> Result<Json<ToolResponse<ThreadsAccount>>, Json<ToolResponse<ThreadsAccount>>> {
        get_threads_account(&self.graph, input)
            .await
            .into_mcp_result()
    }

    #[tool(
        name = "create_threads_account",
        description = "Create one Instagram- or Page-backed Threads account; Meta (v26+) does not accept its ID as a creative input.",
        annotations(
            title = "Create Meta Threads account",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn create_threads_account(
        &self,
        Parameters(input): Parameters<CreateThreadsAccountInput>,
    ) -> Result<Json<ToolResponse<CreatedThreadsAccount>>, Json<ToolResponse<CreatedThreadsAccount>>>
    {
        create_threads_account(&self.graph, input)
            .await
            .into_mcp_result()
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for MetaAdsServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new(
            "armavita-meta-ads-mcp",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(SERVER_INSTRUCTIONS)
    }

    /// Same as the generated handler, but with a real cache hint: the catalog
    /// never changes while the process runs. Hints exist only from protocol
    /// 2026-07-28; older peers get none.
    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, rmcp::ErrorData> {
        let protocol = context.protocol_version();
        let (tools, complete) = self
            .listed_tools(context.peer.clone(), protocol.clone())
            .await;
        Ok(tools_list_result(tools, protocol.filter(|_| complete)))
    }

    /// `subscriptions/listen` (2026-07-28) carries only tool list changes;
    /// rmcp also intersects this with the request and the capabilities.
    fn accepted_subscription_filter(
        &self,
        _requested: &rmcp::model::SubscriptionFilter,
    ) -> Option<rmcp::model::SubscriptionFilter> {
        Some(
            rmcp::model::SubscriptionFilter::builder()
                .tools_list_changed()
                .build(),
        )
    }

    /// Keeps the stream open until the client cancels it. While open, the
    /// bridge sends it a scoped `notifications/tools/list_changed` when the
    /// official tools come back; the registration ends with this future.
    async fn listen(
        &self,
        context: rmcp::service::SubscriptionContext,
    ) -> Result<(), rmcp::ErrorData> {
        let _registration = self
            .official
            .as_ref()
            .filter(|_| context.accepted().tools_list_changed == Some(true))
            .map(|official| official.subscribers().register(context.sink().clone()));
        context.cancelled().await;
        Ok(())
    }

    /// Local tools first; an unknown name on the official read or write
    /// allowlist goes to the bridge, which refuses writes while they are
    /// disabled; everything else gets the router's "tool not found".
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let name = self.usage.is_some().then(|| request.name.to_string());
        let response = self.dispatch_tool(request, context).await;
        // Only tools this process actually serves are counted; unknown or
        // filtered-out names, and official writes the bridge hid or refused
        // as unlisted, are never recorded. Decided after dispatch so the
        // bridge's prepared tool list is known.
        let usage = self.usage.as_ref().zip(name).and_then(|(log, name)| {
            let served = self.tool_router.has_route(&name)
                || self
                    .official
                    .as_ref()
                    .is_some_and(|official| official.serves(&name));
            served
                .then(|| crate::toolsets::toolset_of(&name))
                .flatten()
                .map(|toolset| (log, name, toolset))
        });
        if let Some((log, tool, toolset)) = usage {
            let ok = match &response {
                Ok(rmcp::model::CallToolResponse::Complete(result)) => {
                    result.is_error != Some(true)
                }
                Ok(_) => true,
                Err(_) => false,
            };
            log.record(&tool, toolset, ok);
        }
        response
    }
}

impl MetaAdsServer {
    async fn dispatch_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        if !self.tool_router.has_route(&request.name)
            && is_official_tool(&request.name)
            && let Some(official) = &self.official
        {
            let mut result = official
                .call(&request.name, request.arguments, context.ct)
                .await;
            // The official server speaks 2025-06-18 and omits `resultType`;
            // fill `COMPLETE` like local tool results so 2026-07-28 peers keep
            // it while rmcp strips it automatically for legacy peers.
            result
                .result_type
                .get_or_insert(rmcp::model::ResultType::COMPLETE);
            return Ok(rmcp::model::CallToolResponse::Complete(result));
        }
        let context = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(context).await
    }
}

/// Every tool name per toolset (local tools plus the official allowlist), for
/// the usage report.
pub(crate) fn tool_catalog_by_toolset()
-> std::collections::BTreeMap<crate::toolsets::Toolset, std::collections::BTreeSet<String>> {
    let mut catalog = std::collections::BTreeMap::<_, std::collections::BTreeSet<String>>::new();
    let local = MetaAdsServer::full_tool_router()
        .list_all()
        .into_iter()
        .map(|tool| tool.name.to_string());
    let official = crate::official_bridge::READ_ALLOWLIST
        .into_iter()
        .chain(crate::official_bridge::WRITE_ALLOWLIST)
        .map(str::to_owned);
    for name in local.chain(official) {
        if let Some(set) = crate::toolsets::toolset_of(&name) {
            catalog.entry(set).or_default().insert(name);
        }
    }
    catalog
}

fn tools_list_result(
    tools: Vec<Tool>,
    protocol: Option<rmcp::model::ProtocolVersion>,
) -> rmcp::model::ListToolsResult {
    let hints =
        protocol.is_some_and(|version| version >= rmcp::model::ProtocolVersion::V_2026_07_28);
    rmcp::model::ListToolsResult {
        result_type: Some(rmcp::model::ResultType::COMPLETE),
        tools,
        meta: None,
        next_cursor: None,
        ttl_ms: hints.then_some(TOOLS_LIST_TTL_MS),
        cache_scope: hints.then_some(rmcp::model::CacheScope::Public),
    }
}

#[cfg(test)]
mod tests {
    use rmcp::{
        ServerHandler,
        handler::server::{tool::IntoCallToolResult, wrapper::Parameters},
        model::CallToolResponse,
    };
    use serde_json::Value;

    use super::MetaAdsServer;
    use crate::{MetaConfig, accounts::ListAdAccountsInput};

    fn server() -> MetaAdsServer {
        MetaAdsServer::new(MetaConfig::for_test(
            "https://graph.facebook.com/v27.0",
            None,
        ))
        .unwrap()
    }

    #[test]
    fn tool_surface_is_exact_compact_and_safely_annotated() {
        let tools = server().tool_definitions();
        let names = tools
            .iter()
            .map(|tool| tool.name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "apply_mutation_plan",
                "audit_audiences",
                "batch_catalog_items",
                "batch_products",
                "batch_read",
                "boost_instagram_post",
                "build_mutation_plan",
                "change_ad_labels",
                "clone_ad",
                "clone_ad_set",
                "clone_campaign",
                "configure_catalog_advertising",
                "create_ad",
                "create_ad_creative",
                "create_ad_set",
                "create_business_asset",
                "create_campaign",
                "create_campaign_budget_schedule",
                "create_custom_audience",
                "create_custom_conversion",
                "create_engagement_audience",
                "create_feed_error_report",
                "create_insights_job",
                "create_lead_form",
                "create_lookalike_audience",
                "create_page_backed_instagram_account",
                "create_reach_frequency_prediction",
                "create_report",
                "create_test_lead",
                "create_threads_account",
                "delete_ad_media",
                "delete_business_asset",
                "delete_catalog_object",
                "delete_custom_audience",
                "delete_custom_conversion",
                "delete_test_lead",
                "discard_mutation_plan",
                "duplicate_ad_object",
                "ensure_audience_set",
                "estimate_audience_size",
                "export_insights_job",
                "generate_creative_previews",
                "get_account_controls",
                "get_mutation_plan",
                "get_threads_account",
                "grant_branded_content_ad_permission",
                "inspect_access_token",
                "inspect_ad_object",
                "list_ad_accounts",
                "list_ad_creatives",
                "list_ad_custom_derived_metrics",
                "list_ad_images",
                "list_ad_previews",
                "list_ad_sets",
                "list_ad_videos",
                "list_ads",
                "list_branded_content_ad_permissions",
                "list_business_assets",
                "list_business_datasets",
                "list_campaigns",
                "list_catalog_resources",
                "list_custom_audiences",
                "list_custom_conversions",
                "list_delivery_issues",
                "list_insights",
                "list_pages",
                "list_product_catalogs",
                "list_product_sets",
                "list_products",
                "list_reach_frequency_predictions",
                "list_recommendations",
                "manage_ad_comment",
                "manage_ad_extensions",
                "manage_ad_label",
                "manage_ad_rules",
                "manage_ad_studies",
                "manage_budget_schedules",
                "manage_business_asset_access",
                "manage_catalog_connection",
                "manage_custom_audience_users",
                "manage_instant_experiences",
                "manage_lead_subscription",
                "manage_value_rules",
                "query_targeting",
                "read_ad",
                "read_ad_account",
                "read_ad_assets",
                "read_ad_comments",
                "read_ad_creative",
                "read_ad_extensions",
                "read_ad_image",
                "read_ad_inventory",
                "read_ad_rules",
                "read_ad_set",
                "read_ad_studies",
                "read_budget_schedules",
                "read_business_asset",
                "read_campaign",
                "read_catalog_batch_status",
                "read_catalog_object",
                "read_custom_audience",
                "read_custom_conversion",
                "read_dataset_quality",
                "read_insights_job",
                "read_insights_job_results",
                "read_instant_experiences",
                "read_lead_data",
                "read_opportunity_score",
                "read_performance_trend",
                "read_reach_frequency_prediction",
                "read_value_rules",
                "revoke_branded_content_ad_permission",
                "search_ads_archive",
                "search_behaviors",
                "search_demographics",
                "search_geo_locations",
                "search_interests",
                "send_capi_events",
                "send_marketplace_signal",
                "set_lead_form_status",
                "share_custom_audience",
                "suggest_interests",
                "update_account_controls",
                "update_ad",
                "update_ad_creative",
                "update_ad_set",
                "update_business_asset",
                "update_campaign",
                "update_custom_audience",
                "update_custom_conversion",
                "upload_ad_image_asset",
                "upload_ad_video_asset",
                "upload_catalog_feed",
                "upload_page_ad_media",
                "upsert_product",
                "write_catalog_object",
            ]
        );

        for tool in tools {
            let schema = serde_json::to_string(&tool.input_schema).unwrap();
            assert!(!schema.contains("meta_access_token"));
            // WhatsApp ad CTAs and destinations are typed inputs; no tool is a
            // WhatsApp Business messaging tool.
            assert!(!tool.name.to_ascii_lowercase().contains("whatsapp"));
            assert!(!schema.contains("whats_app_business"));
            if tool.name.as_ref() != "read_ad_image" {
                assert!(
                    tool.output_schema.is_some(),
                    "{} requires an output schema",
                    tool.name
                );
            }
            let annotations = tool.annotations.unwrap();
            match tool.name.as_ref() {
                "boost_instagram_post"
                | "clone_ad"
                | "clone_ad_set"
                | "clone_campaign"
                | "create_ad"
                | "create_ad_creative"
                | "create_ad_set"
                | "create_campaign"
                | "create_campaign_budget_schedule"
                | "create_custom_audience"
                | "create_custom_conversion"
                | "create_engagement_audience"
                | "create_insights_job"
                | "create_lookalike_audience"
                | "create_reach_frequency_prediction"
                | "send_capi_events"
                | "create_threads_account"
                | "duplicate_ad_object"
                | "grant_branded_content_ad_permission"
                | "build_mutation_plan"
                | "upload_ad_image_asset"
                | "upload_ad_video_asset"
                | "create_business_asset"
                | "create_feed_error_report"
                | "create_lead_form"
                | "create_page_backed_instagram_account"
                | "create_test_lead"
                | "send_marketplace_signal"
                | "upload_page_ad_media" => {
                    assert_eq!(annotations.read_only_hint, Some(false));
                    assert_eq!(annotations.destructive_hint, Some(false));
                    assert_eq!(annotations.idempotent_hint, Some(false));
                }
                "apply_mutation_plan"
                | "batch_products"
                | "delete_custom_conversion"
                | "manage_custom_audience_users"
                | "revoke_branded_content_ad_permission"
                | "batch_catalog_items"
                | "change_ad_labels"
                | "configure_catalog_advertising"
                | "delete_ad_media"
                | "delete_business_asset"
                | "delete_catalog_object"
                | "delete_test_lead"
                | "manage_ad_comment"
                | "manage_ad_extensions"
                | "manage_ad_label"
                | "manage_ad_rules"
                | "manage_ad_studies"
                | "manage_budget_schedules"
                | "manage_business_asset_access"
                | "manage_catalog_connection"
                | "manage_instant_experiences"
                | "manage_value_rules"
                | "share_custom_audience"
                | "update_business_asset"
                | "upload_catalog_feed"
                | "write_catalog_object" => {
                    assert_eq!(annotations.read_only_hint, Some(false));
                    assert_eq!(annotations.destructive_hint, Some(true));
                    assert_eq!(annotations.idempotent_hint, Some(false));
                }
                "delete_custom_audience"
                | "manage_lead_subscription"
                | "set_lead_form_status"
                | "update_ad"
                | "update_ad_set"
                | "update_campaign" => {
                    assert_eq!(annotations.read_only_hint, Some(false));
                    assert_eq!(annotations.destructive_hint, Some(true));
                    assert_eq!(annotations.idempotent_hint, Some(true));
                }
                "update_account_controls"
                | "discard_mutation_plan"
                | "update_ad_creative"
                | "update_custom_audience"
                | "update_custom_conversion"
                | "ensure_audience_set"
                | "export_insights_job"
                | "upsert_product" => {
                    assert_eq!(annotations.read_only_hint, Some(false));
                    assert_eq!(annotations.destructive_hint, Some(false));
                    assert_eq!(annotations.idempotent_hint, Some(true));
                }
                _ => assert_eq!(annotations.read_only_hint, Some(true)),
            }
            assert_eq!(
                annotations.open_world_hint,
                Some(!matches!(
                    tool.name.as_ref(),
                    "discard_mutation_plan" | "get_mutation_plan"
                ))
            );
        }
    }

    #[test]
    fn error_schema_keeps_details_optional_and_catalog_compact() {
        let tools = server().tool_definitions();
        for tool in &tools {
            let Some(output) = &tool.output_schema else {
                continue;
            };
            let output = serde_json::to_value(output.as_ref()).unwrap();
            let Some(error) = output.pointer("/$defs/PublicError") else {
                continue;
            };
            assert_eq!(
                error["required"],
                serde_json::json!(["code", "message", "retryable"]),
                "{}: optional error details must not be required",
                tool.name
            );
            assert!(output.pointer("/$defs/MetaErrorDetails").is_none());
        }
        // Some clients cap one message at 1 MiB; keep the local catalog under half.
        let catalog = serde_json::to_string(&tools).unwrap().len();
        assert!(catalog < 512_000, "tools/list grew to {catalog} bytes");
    }

    #[test]
    fn output_schemas_survive_for_peers_before_2026_07_28() {
        use rmcp::model::{ListToolsResult, ServerResult};

        let tools = server().tool_definitions();
        let with_schema = tools
            .iter()
            .filter(|tool| tool.output_schema.is_some())
            .count();
        let mut result = ServerResult::ListToolsResult(ListToolsResult::with_all_items(tools));
        result.strip_non_object_output_for_legacy_peer();
        let ServerResult::ListToolsResult(result) = result else {
            unreachable!()
        };
        let kept = result
            .tools
            .iter()
            .filter(|tool| tool.output_schema.is_some())
            .count();
        assert_eq!(
            kept, with_schema,
            "older peers must keep every outputSchema"
        );
    }

    #[tokio::test]
    async fn official_bridge_adds_allowlisted_remote_tools_to_the_catalog() {
        use crate::official_bridge::tests::{FAKE_ALLOWED, FAKE_BLOCKED, FAKE_TOKEN, FakeOfficial};

        let fake = FakeOfficial::start().await;
        let server = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url),
        )
        .unwrap();
        assert!(server.official.is_some());
        let local = server.tool_definitions();
        assert_eq!(local.len(), 136);

        let (tools, complete) = server.all_tools().await;
        assert!(complete);
        assert_eq!(tools.len(), 136 + FAKE_ALLOWED.len());
        let names = tools
            .iter()
            .map(|tool| tool.name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(
            names[..136],
            local
                .iter()
                .map(|tool| tool.name.as_ref())
                .collect::<Vec<_>>()[..]
        );
        for name in FAKE_ALLOWED {
            assert!(names.contains(&name), "{name}");
        }
        for name in FAKE_BLOCKED {
            assert!(!names.contains(&name), "{name}");
        }
    }

    #[tokio::test]
    async fn unreachable_official_bridge_keeps_local_tools_and_marks_list_incomplete() {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/ads", probe.local_addr().unwrap());
        drop(probe);
        let server = MetaAdsServer::new(
            MetaConfig::for_test(
                "https://graph.facebook.com/v27.0",
                Some("test-token-1234567890"),
            )
            .with_official_mcp(&url),
        )
        .unwrap();

        let (tools, complete) = server.all_tools().await;
        assert!(!complete);
        assert_eq!(tools.len(), 136);
    }

    #[test]
    fn get_info_announces_tool_list_changes() {
        let info = server().get_info();
        let tools = info.capabilities.tools.unwrap();
        assert_eq!(tools.list_changed, Some(true));
    }

    async fn connect_client(
        server: MetaAdsServer,
    ) -> rmcp::service::RunningService<rmcp::RoleClient, ()> {
        use rmcp::ServiceExt;

        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        ().serve(client_io).await.unwrap()
    }

    #[derive(Clone)]
    struct ListChangedClient {
        notified: tokio::sync::mpsc::UnboundedSender<()>,
    }

    impl rmcp::ClientHandler for ListChangedClient {
        fn on_tool_list_changed(
            &self,
            _context: rmcp::service::NotificationContext<rmcp::RoleClient>,
        ) -> impl std::future::Future<Output = ()> + Send + '_ {
            let _ = self.notified.send(());
            std::future::ready(())
        }
    }

    async fn connect_notified_client(
        server: MetaAdsServer,
    ) -> (
        rmcp::service::RunningService<rmcp::RoleClient, ListChangedClient>,
        tokio::sync::mpsc::UnboundedReceiver<()>,
    ) {
        use rmcp::ServiceExt;

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = ListChangedClient { notified: tx }
            .serve(client_io)
            .await
            .unwrap();
        (client, rx)
    }

    async fn wait_for_reconnect_stop(
        bridge: &crate::official_bridge::OfficialBridge,
        timeout: std::time::Duration,
    ) {
        tokio::time::timeout(timeout, async {
            while bridge.is_reconnecting() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("background reconnect loop must stop within timeout");
    }

    #[tokio::test]
    async fn first_listing_failure_recovers_in_background_and_notifies_client() {
        use std::time::Duration;

        use crate::official_bridge::{
            OfficialBridge,
            tests::{FAKE_ALLOWED, FAKE_TOKEN, FakeOfficial},
        };

        let fake = FakeOfficial::start().await;
        fake.set_fail_init(true);
        let config = MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
            .with_official_mcp(&fake.url);
        let bridge = OfficialBridge::with_timings(
            fake.url.clone(),
            config.access_token.clone(),
            Duration::from_secs(5),
            Duration::from_millis(100),
            Duration::from_secs(5),
        );
        let mut server = MetaAdsServer::new(config).unwrap();
        server.official = Some(bridge.clone());

        let (client, mut changed) = connect_notified_client(server).await;

        // First listing fails while the official server is down, returning local tools only.
        assert_eq!(client.peer().list_all_tools().await.unwrap().len(), 136);

        // Bring the official server back up; the background task must recover and notify.
        fake.set_fail_init(false);
        tokio::time::timeout(Duration::from_secs(3), changed.recv())
            .await
            .expect("client must receive tools/list_changed once background reconnect succeeds")
            .expect("notification channel stayed open");

        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );
        wait_for_reconnect_stop(&bridge, Duration::from_secs(1)).await;
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn call_recovery_after_failed_listing_notifies_client_once() {
        use std::time::Duration;

        use crate::official_bridge::{
            OfficialBridge,
            tests::{FAKE_ALLOWED, FAKE_TOKEN, FakeOfficial},
        };

        let fake = FakeOfficial::start().await;
        fake.set_fail_init(true);
        let config = MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
            .with_official_mcp(&fake.url);
        let bridge = OfficialBridge::with_timings(
            fake.url.clone(),
            config.access_token.clone(),
            Duration::from_secs(5),
            Duration::from_secs(60),
            Duration::from_secs(30 * 60),
        );
        let mut server = MetaAdsServer::new(config).unwrap();
        server.official = Some(bridge.clone());

        let (client, mut changed) = connect_notified_client(server).await;

        assert_eq!(client.peer().list_all_tools().await.unwrap().len(), 136);

        // Server recovers during the 60s listing cooldown; an explicit call connects at once.
        fake.set_fail_init(false);
        let result = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new("ads_get_errors"))
            .await
            .unwrap();
        assert_ne!(result.is_error, Some(true), "{result:?}");

        tokio::time::timeout(Duration::from_secs(2), changed.recv())
            .await
            .expect("recovery via tools/call must notify tools/list_changed")
            .expect("notification channel stayed open");

        // The incomplete flag was cleared: a second call does not emit a duplicate notice.
        let second = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new("ads_get_errors"))
            .await
            .unwrap();
        assert_ne!(second.is_error, Some(true), "{second:?}");
        assert!(
            tokio::time::timeout(Duration::from_millis(150), changed.recv())
                .await
                .is_err(),
            "no duplicate tools/list_changed after recovery"
        );
        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );
        // The sleeping background loop must wake up and exit promptly once Ready.
        wait_for_reconnect_stop(&bridge, Duration::from_secs(1)).await;
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn broken_session_listing_returns_at_once_and_notifies_after_reconnect() {
        use std::time::Duration;

        use crate::official_bridge::tests::{CallAnswer, FAKE_ALLOWED, FAKE_TOKEN, FakeOfficial};

        let fake = FakeOfficial::with_plan([CallAnswer::Unauthorized]).await;
        let server = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url),
        )
        .unwrap();
        let (client, mut changed) = connect_notified_client(server).await;

        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );

        // 401 drops the session via reset() -> State::Broken.
        let rejected = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new(
                "ads_get_opportunity_score",
            ))
            .await
            .unwrap();
        assert_eq!(rejected.is_error, Some(true));

        // Slow down the next handshake so blocking would clearly exceed 700 ms.
        fake.set_init_delay(Duration::from_millis(1_000));
        let started = std::time::Instant::now();
        let tools = client.peer().list_all_tools().await.unwrap();
        let elapsed = started.elapsed();
        assert_eq!(tools.len(), 136);
        assert!(
            elapsed < Duration::from_millis(700),
            "listing after reset() must not block on handshake; took {elapsed:?}"
        );

        // Background reconnect finishes and notifies the client.
        tokio::time::timeout(Duration::from_secs(3), changed.recv())
            .await
            .expect("background reconnect from Broken must notify tools/list_changed")
            .expect("notification channel stayed open");
        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn background_reconnect_deduplicates_and_stops_after_window() {
        use std::time::Duration;

        use crate::official_bridge::{
            OfficialBridge,
            tests::{FAKE_TOKEN, FakeOfficial},
        };

        let fake = FakeOfficial::start().await;
        fake.set_fail_init(true);
        let cooldown = Duration::from_millis(120);
        let window = Duration::from_millis(1_000);
        let config = MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
            .with_official_mcp(&fake.url);
        let bridge = OfficialBridge::with_timings(
            fake.url.clone(),
            config.access_token.clone(),
            Duration::from_secs(5),
            cooldown,
            window,
        );
        let mut server = MetaAdsServer::new(config).unwrap();
        server.official = Some(bridge.clone());

        let (client, mut changed) = connect_notified_client(server).await;

        // First listing fails and schedules one background task; repeated listings do not duplicate it.
        assert_eq!(client.peer().list_all_tools().await.unwrap().len(), 136);
        assert_eq!(client.peer().list_all_tools().await.unwrap().len(), 136);
        assert_eq!(client.peer().list_all_tools().await.unwrap().len(), 136);
        assert!(bridge.is_reconnecting());

        // Poll until the background loop exits after its retry window.
        wait_for_reconnect_stop(&bridge, window + Duration::from_secs(2)).await;
        let max_background_retries =
            usize::try_from(window.as_millis() / cooldown.as_millis()).unwrap_or(usize::MAX);
        // 1 initial listing attempt + at most window/cooldown retries (+1 boundary margin).
        let max_attempts = 1 + max_background_retries + 1;
        let attempts = fake.rpc_count("initialize");
        assert!(
            (2..=max_attempts).contains(&attempts),
            "expected 2..={max_attempts} attempts for window={window:?}/cooldown={cooldown:?}, got {attempts}"
        );

        // No further attempts occur after the loop exits, and no false notification was sent.
        tokio::time::sleep(cooldown * 2).await;
        assert_eq!(fake.rpc_count("initialize"), attempts);
        assert!(changed.try_recv().is_err());
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn bridged_call_normalizes_result_type_for_2026_and_omits_for_2025() {
        use rmcp::{
            ClientHandler, ServiceExt,
            model::{CallToolRequestParams, ClientConfig, ProtocolVersion, ResultType},
            service::{ClientLifecycleMode, serve_client_with_lifecycle},
        };

        use crate::official_bridge::tests::{FAKE_TOKEN, FakeOfficial};

        #[derive(Clone)]
        struct Legacy2025Client;

        impl ClientHandler for Legacy2025Client {
            fn get_info(&self) -> ClientConfig {
                let mut info = ClientConfig::default();
                info.protocol_version = ProtocolVersion::V_2025_06_18;
                info
            }
        }

        let fake = FakeOfficial::start().await;

        // Peer negotiated on 2026-07-28 via discover MUST receive resultType="complete".
        let server_2026 = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url),
        )
        .unwrap();
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server_2026.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client_2026 = serve_client_with_lifecycle(
            (),
            client_io,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
        let result_2026 = client_2026
            .peer()
            .call_tool(CallToolRequestParams::new("ads_get_errors"))
            .await
            .unwrap();
        assert_ne!(result_2026.is_error, Some(true), "{result_2026:?}");
        assert_eq!(
            result_2026.result_type,
            Some(ResultType::COMPLETE),
            "2026-07-28 peer must receive resultType=complete on bridged calls"
        );
        client_2026.cancel().await.unwrap();

        // Peer negotiated on 2025-06-18 MUST have resultType stripped on the wire.
        let server_2025 = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url),
        )
        .unwrap();
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server_2025.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client_2025 = Legacy2025Client.serve(client_io).await.unwrap();
        let result_2025 = client_2025
            .peer()
            .call_tool(CallToolRequestParams::new("ads_get_errors"))
            .await
            .unwrap();
        assert_ne!(result_2025.is_error, Some(true), "{result_2025:?}");
        assert_eq!(
            result_2025.result_type, None,
            "2025-06-18 peer must not receive resultType on the wire"
        );
        client_2025.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn mcp_client_cancellation_abandons_bridged_call_without_retry() {
        use std::time::Duration;

        use rmcp::{
            model::{CallToolRequest, CallToolRequestParams, ClientRequest},
            service::PeerRequestOptions,
        };

        use crate::official_bridge::tests::{CallAnswer, FAKE_ALLOWED, FAKE_TOKEN, FakeOfficial};

        let fake = FakeOfficial::with_plan([CallAnswer::Delay(Duration::from_secs(5))]).await;
        let server = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url),
        )
        .unwrap();
        let client = connect_client(server).await;

        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );

        let handle = client
            .peer()
            .send_cancellable_request(
                ClientRequest::CallToolRequest(CallToolRequest::new(CallToolRequestParams::new(
                    "ads_get_opportunity_score",
                ))),
                PeerRequestOptions::no_options(),
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        handle
            .cancel(Some("client cancelled".into()))
            .await
            .unwrap();

        // A follow-up call succeeds right away without waiting for the 5s cancelled call.
        let started = std::time::Instant::now();
        let next = client
            .peer()
            .call_tool(CallToolRequestParams::new("ads_get_errors"))
            .await
            .unwrap();
        assert_ne!(next.is_error, Some(true), "{next:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            fake.rpc_count("tools/call"),
            2,
            "cancelled call must not be retried"
        );
        client.cancel().await.unwrap();
    }

    /// A bridge whose first handshake fails and whose listing cooldown is long,
    /// so the official tools only come back through an explicit tool call.
    async fn server_with_recovering_bridge() -> (
        MetaAdsServer,
        crate::official_bridge::OfficialBridge,
        crate::official_bridge::tests::FakeOfficial,
    ) {
        use std::time::Duration;

        use crate::official_bridge::{
            OfficialBridge,
            tests::{FAKE_TOKEN, FakeOfficial},
        };

        let fake = FakeOfficial::start().await;
        fake.set_fail_init(true);
        let config = MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
            .with_official_mcp(&fake.url);
        let bridge = OfficialBridge::with_timings(
            fake.url.clone(),
            config.access_token.clone(),
            Duration::from_secs(5),
            Duration::from_secs(60),
            Duration::from_secs(30 * 60),
        );
        let mut server = MetaAdsServer::new(config).unwrap();
        server.official = Some(bridge.clone());
        (server, bridge, fake)
    }

    /// A client negotiated on 2026-07-28 whose unscoped list-changed handler
    /// reports through the returned channel.
    async fn connect_2026_notified_client(
        server: MetaAdsServer,
    ) -> (
        rmcp::service::RunningService<rmcp::RoleClient, ListChangedClient>,
        tokio::sync::mpsc::UnboundedReceiver<()>,
    ) {
        use rmcp::{
            ServiceExt,
            model::ProtocolVersion,
            service::{ClientLifecycleMode, serve_client_with_lifecycle},
        };

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = serve_client_with_lifecycle(
            ListChangedClient { notified: tx },
            client_io,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
        (client, rx)
    }

    /// Lists while the official server is down (local tools only), then brings
    /// it back and recovers the bridge through a bridged call.
    async fn recover_bridge_through_call(
        peer: &rmcp::Peer<rmcp::RoleClient>,
        fake: &crate::official_bridge::tests::FakeOfficial,
    ) {
        assert_eq!(peer.list_all_tools().await.unwrap().len(), 136);
        fake.set_fail_init(false);
        let result = peer
            .call_tool(rmcp::model::CallToolRequestParams::new("ads_get_errors"))
            .await
            .unwrap();
        assert_ne!(result.is_error, Some(true), "{result:?}");
    }

    async fn wait_for_subscribers(
        bridge: &crate::official_bridge::OfficialBridge,
        expected: usize,
        timeout: std::time::Duration,
    ) {
        tokio::time::timeout(timeout, async {
            while bridge.subscribers().len() != expected {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected {expected} active tool list subscriptions"));
    }

    #[tokio::test]
    async fn listen_on_2026_07_28_gets_exactly_one_scoped_list_changed_after_recovery() {
        use std::time::Duration;

        use rmcp::model::{GetMeta, ServerNotification, SubscriptionFilter};

        use crate::official_bridge::tests::FAKE_ALLOWED;

        let (server, bridge, fake) = server_with_recovering_bridge().await;
        let (client, mut unscoped) = connect_2026_notified_client(server).await;

        let requested = SubscriptionFilter::builder()
            .tools_list_changed()
            .prompts_list_changed()
            .build();
        let mut subscription = client.peer().listen(requested).await.unwrap();
        assert_eq!(
            subscription.acknowledged(),
            &SubscriptionFilter::builder().tools_list_changed().build(),
            "only tools_list_changed is accepted"
        );
        wait_for_subscribers(&bridge, 1, Duration::from_secs(2)).await;

        recover_bridge_through_call(client.peer(), &fake).await;

        let notification = tokio::time::timeout(Duration::from_secs(3), subscription.next())
            .await
            .expect("subscription must receive tools/list_changed after recovery")
            .unwrap()
            .expect("subscription stayed open");
        assert!(
            matches!(
                notification,
                ServerNotification::ToolListChangedNotification(_)
            ),
            "{notification:?}"
        );
        assert_eq!(
            notification.get_meta().subscription_id().as_ref(),
            Some(subscription.id()),
            "the notification is scoped to the listen request"
        );

        // Exactly one: no second scoped notice and no unscoped one.
        assert!(
            tokio::time::timeout(Duration::from_millis(1_500), subscription.next())
                .await
                .is_err(),
            "no second scoped tools/list_changed"
        );
        assert!(
            unscoped.try_recv().is_err(),
            "a 2026-07-28 peer gets no unscoped tools/list_changed"
        );
        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );

        subscription.cancel().await.unwrap();
        wait_for_subscribers(&bridge, 0, Duration::from_secs(2)).await;
        wait_for_reconnect_stop(&bridge, Duration::from_secs(1)).await;
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn client_2026_07_28_without_listen_gets_no_unscoped_list_changed() {
        use std::time::Duration;

        use crate::official_bridge::tests::FAKE_ALLOWED;

        let (server, bridge, fake) = server_with_recovering_bridge().await;
        let (client, mut unscoped) = connect_2026_notified_client(server).await;

        recover_bridge_through_call(client.peer(), &fake).await;

        assert!(
            tokio::time::timeout(Duration::from_millis(1_500), unscoped.recv())
                .await
                .is_err(),
            "a 2026-07-28 peer without subscriptions/listen gets no unscoped notification"
        );
        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );
        wait_for_reconnect_stop(&bridge, Duration::from_secs(1)).await;
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn client_2025_06_18_still_gets_one_unscoped_list_changed() {
        use std::time::Duration;

        use rmcp::{
            ServiceExt,
            model::{ClientConfig, ErrorCode, ProtocolVersion, SubscriptionFilter},
            service::ServiceError,
        };

        use crate::official_bridge::tests::FAKE_ALLOWED;

        #[derive(Clone)]
        struct Legacy2025Client {
            notified: tokio::sync::mpsc::UnboundedSender<()>,
        }

        impl rmcp::ClientHandler for Legacy2025Client {
            fn get_info(&self) -> ClientConfig {
                let mut info = ClientConfig::default();
                info.protocol_version = ProtocolVersion::V_2025_06_18;
                info
            }

            fn on_tool_list_changed(
                &self,
                _context: rmcp::service::NotificationContext<rmcp::RoleClient>,
            ) -> impl std::future::Future<Output = ()> + Send + '_ {
                let _ = self.notified.send(());
                std::future::ready(())
            }
        }

        let (server, bridge, fake) = server_with_recovering_bridge().await;
        let (tx, mut changed) = tokio::sync::mpsc::unbounded_channel();
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = Legacy2025Client { notified: tx }
            .serve(client_io)
            .await
            .unwrap();

        // subscriptions/listen does not exist before 2026-07-28.
        let listen_error = client
            .peer()
            .listen(SubscriptionFilter::builder().tools_list_changed().build())
            .await
            .unwrap_err();
        assert!(
            matches!(listen_error, ServiceError::McpError(ref err) if err.code == ErrorCode::METHOD_NOT_FOUND),
            "{listen_error:?}"
        );

        recover_bridge_through_call(client.peer(), &fake).await;

        tokio::time::timeout(Duration::from_secs(3), changed.recv())
            .await
            .expect("a 2025-06-18 peer still gets the unscoped tools/list_changed")
            .expect("notification channel stayed open");
        assert!(
            tokio::time::timeout(Duration::from_millis(1_500), changed.recv())
                .await
                .is_err(),
            "no duplicate tools/list_changed after recovery"
        );
        assert_eq!(
            client.peer().list_all_tools().await.unwrap().len(),
            136 + FAKE_ALLOWED.len()
        );
        wait_for_reconnect_stop(&bridge, Duration::from_secs(1)).await;
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_listen_is_unregistered_and_gets_nothing_after_recovery() {
        use std::time::Duration;

        use rmcp::model::SubscriptionFilter;

        let (server, bridge, fake) = server_with_recovering_bridge().await;
        let (client, mut unscoped) = connect_2026_notified_client(server).await;

        let mut subscription = client
            .peer()
            .listen(SubscriptionFilter::builder().tools_list_changed().build())
            .await
            .unwrap();
        wait_for_subscribers(&bridge, 1, Duration::from_secs(2)).await;

        subscription.cancel().await.unwrap();
        wait_for_subscribers(&bridge, 0, Duration::from_secs(2)).await;

        recover_bridge_through_call(client.peer(), &fake).await;

        // Anything still sent for the cancelled ID would fall back to the
        // unscoped handler; nothing may arrive.
        assert!(
            tokio::time::timeout(Duration::from_millis(1_500), unscoped.recv())
                .await
                .is_err(),
            "a cancelled subscription receives nothing"
        );
        assert!(subscription.next().await.unwrap().is_none());
        assert_eq!(bridge.subscribers().len(), 0);
        wait_for_reconnect_stop(&bridge, Duration::from_secs(1)).await;
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn listen_without_bridge_is_acknowledged_and_stays_open() {
        use std::time::Duration;

        use rmcp::model::SubscriptionFilter;

        let server = MetaAdsServer::new(MetaConfig::for_test(
            "https://graph.facebook.com/v27.0",
            None,
        ))
        .unwrap();
        assert!(server.official.is_none());
        let (client, _unscoped) = connect_2026_notified_client(server).await;

        let filter = SubscriptionFilter::builder().tools_list_changed().build();
        let mut subscription = client.peer().listen(filter.clone()).await.unwrap();
        assert_eq!(subscription.acknowledged(), &filter);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), subscription.next())
                .await
                .is_err(),
            "the stream stays open until cancelled"
        );
        assert!(subscription.end().is_none());
        subscription.cancel().await.unwrap();
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn mcp_listing_after_a_bridge_failure_answers_at_once_with_local_tools() {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/ads", probe.local_addr().unwrap());
        drop(probe);
        let server = MetaAdsServer::new(
            MetaConfig::for_test(
                "https://graph.facebook.com/v27.0",
                Some("test-token-1234567890"),
            )
            .with_official_mcp(&url),
        )
        .unwrap();
        let client = connect_client(server).await;

        // The first listing waits for the (failing) handshake.
        assert_eq!(client.peer().list_all_tools().await.unwrap().len(), 136);
        // During the cooldown the listing must not touch the network.
        let started = std::time::Instant::now();
        let tools = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            client.peer().list_all_tools(),
        )
        .await
        .expect("listing during the cooldown must answer at once")
        .unwrap();
        assert_eq!(tools.len(), 136);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn tool_calls_are_counted_without_arguments_and_unknown_names_are_skipped() {
        use crate::official_bridge::tests::{FAKE_BLOCKED, FAKE_TOKEN, FakeOfficial};

        let dir = crate::usage_log::tests::temp_dir("server");
        let path = dir.join("usage.jsonl");
        let fake = FakeOfficial::start().await;
        let server = MetaAdsServer::new(
            MetaConfig::for_test("http://127.0.0.1:9/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url)
                .with_usage_log(path.clone()),
        )
        .unwrap();
        let client = connect_client(server).await;
        let arguments = |value: serde_json::Value| value.as_object().cloned().unwrap();

        let official = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("ads_get_errors").with_arguments(
                    arguments(serde_json::json!({ "ad_account_id": "act_987654" })),
                ),
            )
            .await
            .unwrap();
        assert_ne!(official.is_error, Some(true), "{official:?}");
        // Invalid input fails locally, before any network call.
        let local = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("read_campaign").with_arguments(arguments(
                    serde_json::json!({ "campaign_id": "secret-value" }),
                )),
            )
            .await;
        assert!(
            local.is_err() || local.as_ref().is_ok_and(|r| r.is_error == Some(true)),
            "{local:?}"
        );
        let _ = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new("not_a_tool"))
            .await;
        let _ = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new(FAKE_BLOCKED[0]))
            .await;

        let contents = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let contents = std::fs::read_to_string(&path).unwrap_or_default();
                if contents.lines().count() >= 2 {
                    break contents;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("usage lines must be written");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let contents = std::fs::read_to_string(&path).unwrap_or(contents);
        let lines = contents
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        let today = crate::usage_log::today_utc();
        assert_eq!(
            lines,
            [
                serde_json::json!({"day": today, "tool": "ads_get_errors", "toolset": "official", "ok": true}),
                serde_json::json!({"day": today, "tool": "read_campaign", "toolset": "core", "ok": false}),
            ],
            "{contents}"
        );
        for secret in [
            "act_987654",
            "987654",
            "secret-value",
            FAKE_TOKEN,
            "not_a_tool",
            FAKE_BLOCKED[0],
        ] {
            assert!(!contents.contains(secret), "{secret} leaked: {contents}");
        }
        drop(client);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn official_write_hidden_by_prepare_tool_is_not_counted() {
        use crate::official_bridge::tests::{FAKE_TOKEN, FakeOfficial};

        let dir = crate::usage_log::tests::temp_dir("hidden-write");
        let path = dir.join("usage.jsonl");
        let fake = FakeOfficial::start().await;
        fake.set_clashing_write("ads_pixel_event_create");
        let server = MetaAdsServer::new(
            MetaConfig::for_test("http://127.0.0.1:9/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url)
                .with_official_writes()
                .with_usage_log(path.clone()),
        )
        .unwrap();
        let client = connect_client(server).await;
        let ack = |value: serde_json::Value| {
            let mut arguments = value.as_object().cloned().unwrap();
            arguments.insert(
                "apply_acknowledgement".to_owned(),
                serde_json::json!("APPLY_LIVE_META_ADS_CHANGES"),
            );
            arguments
        };

        // Hidden write first: it must not be counted even before any listing.
        let hidden = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("ads_pixel_event_create")
                    .with_arguments(ack(serde_json::json!({ "pixel_id": "1" }))),
            )
            .await
            .unwrap();
        assert_eq!(hidden.is_error, Some(true), "{hidden:?}");
        let listed = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("ads_pixel_event_update")
                    .with_arguments(ack(serde_json::json!({ "pixel_id": "1" }))),
            )
            .await
            .unwrap();
        assert_ne!(listed.is_error, Some(true), "{listed:?}");
        assert_eq!(fake.rpc_count("tools/call"), 1);

        let contents = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let contents = std::fs::read_to_string(&path).unwrap_or_default();
                if contents.lines().count() >= 1 {
                    break contents;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("usage lines must be written");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let contents = std::fs::read_to_string(&path).unwrap_or(contents);
        let tools = contents
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["tool"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            tools,
            [serde_json::json!("ads_pixel_event_update")],
            "{contents}"
        );
        drop(client);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn mcp_call_tool_forwards_only_allowlisted_official_tools() {
        use crate::official_bridge::tests::{FAKE_ALLOWED, FAKE_BLOCKED, FAKE_TOKEN, FakeOfficial};

        let fake = FakeOfficial::start().await;
        let server = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                .with_official_mcp(&fake.url),
        )
        .unwrap();
        let client = connect_client(server).await;

        let tools = client.peer().list_all_tools().await.unwrap();
        assert_eq!(tools.len(), 136 + FAKE_ALLOWED.len());

        let result = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("ads_get_errors").with_arguments(
                    serde_json::json!({ "ad_account_id": "act_1" })
                        .as_object()
                        .cloned()
                        .unwrap(),
                ),
            )
            .await
            .unwrap();
        assert_ne!(result.is_error, Some(true), "{result:?}");
        assert_eq!(
            result.structured_content,
            Some(serde_json::json!({
                "echo_name": "ads_get_errors",
                "echo_arguments": { "ad_account_id": "act_1" },
            }))
        );
        assert_eq!(fake.rpc_count("tools/call"), 1);

        // A tool the official server lists but the allowlist blocks is unknown here.
        let blocked = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new(FAKE_BLOCKED[0]))
            .await;
        assert!(
            blocked.is_err() || blocked.as_ref().is_ok_and(|r| r.is_error == Some(true)),
            "{blocked:?}"
        );
        assert_eq!(
            fake.rpc_count("tools/call"),
            1,
            "blocked tools never reach Meta"
        );
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn mcp_official_writes_follow_the_switch_and_never_forward_stays_hidden() {
        use crate::official_bridge::{
            NEVER_FORWARD, WRITE_ALLOWLIST,
            tests::{FAKE_ALLOWED, FAKE_TOKEN, FakeOfficial},
        };

        let arguments = serde_json::json!({
            "pixel_id": "123",
            "apply_acknowledgement": "APPLY_LIVE_META_ADS_CHANGES",
            "removal_acknowledgement": "CONFIRM_META_ADS_REMOVALS",
        })
        .as_object()
        .cloned()
        .unwrap();

        for writes in [false, true] {
            let fake = FakeOfficial::start().await;
            let mut config =
                MetaConfig::for_test("https://graph.facebook.com/v27.0", Some(FAKE_TOKEN))
                    .with_official_mcp(&fake.url);
            if writes {
                config = config.with_official_writes();
            }
            let client = connect_client(MetaAdsServer::new(config).unwrap()).await;

            let tools = client.peer().list_all_tools().await.unwrap();
            let expected_remote =
                FAKE_ALLOWED.len() + if writes { WRITE_ALLOWLIST.len() } else { 0 };
            assert_eq!(tools.len(), 136 + expected_remote, "writes={writes}");
            for name in WRITE_ALLOWLIST {
                let listed = tools.iter().find(|tool| tool.name == name);
                assert_eq!(listed.is_some(), writes, "{name}");
                if let Some(tool) = listed {
                    let annotations = tool.annotations.as_ref().unwrap();
                    assert_eq!(annotations.read_only_hint, Some(false), "{name}");
                    assert_eq!(annotations.idempotent_hint, Some(false), "{name}");
                }
            }
            for name in NEVER_FORWARD {
                assert!(!tools.iter().any(|tool| tool.name == name), "{name}");
                let refused = client
                    .peer()
                    .call_tool(
                        rmcp::model::CallToolRequestParams::new(name)
                            .with_arguments(arguments.clone()),
                    )
                    .await;
                assert!(
                    refused.is_err() || refused.as_ref().is_ok_and(|r| r.is_error == Some(true)),
                    "{name}: {refused:?}"
                );
            }

            let result = client
                .peer()
                .call_tool(
                    rmcp::model::CallToolRequestParams::new("ads_pixel_event_delete")
                        .with_arguments(arguments.clone()),
                )
                .await
                .unwrap();
            if writes {
                assert_ne!(result.is_error, Some(true), "{result:?}");
                assert_eq!(
                    result
                        .structured_content
                        .as_ref()
                        .and_then(|body| body.get("echo_arguments")),
                    Some(&serde_json::json!({ "pixel_id": "123" }))
                );
                assert_eq!(fake.rpc_count("tools/call"), 1);
            } else {
                assert_eq!(result.is_error, Some(true));
                assert_eq!(
                    result
                        .structured_content
                        .as_ref()
                        .and_then(|body| body.pointer("/error/code")),
                    Some(&serde_json::json!("OFFICIAL_WRITES_DISABLED"))
                );
                assert_eq!(fake.rpc_count("tools/call"), 0);
            }
            client.cancel().await.unwrap();
        }
    }

    #[test]
    fn toolsets_without_official_disable_the_bridge() {
        let config = || {
            MetaConfig::for_test(
                "https://graph.facebook.com/v27.0",
                Some("test-token-1234567890"),
            )
            .with_official_mcp("http://127.0.0.1:9/ads")
        };
        let insights = MetaAdsServer::new(config().with_toolsets("insights")).unwrap();
        assert!(insights.official.is_none());
        let with_official =
            MetaAdsServer::new(config().with_toolsets("insights,official")).unwrap();
        assert!(with_official.official.is_some());
        assert!(MetaAdsServer::new(config()).unwrap().official.is_some());
        assert!(server().official.is_none(), "for_test keeps the bridge off");
    }

    #[test]
    fn public_input_schemas_are_closed_and_required_arrays_are_bounded() {
        let tools = MetaAdsServer::new(MetaConfig::for_test(
            "https://graph.facebook.com/v27.0",
            None,
        ))
        .unwrap()
        .tool_definitions();
        assert_eq!(tools.len(), 136);

        for tool in &tools {
            let schema = serde_json::to_value(&tool.input_schema).unwrap();
            assert_eq!(
                schema.get("type").and_then(Value::as_str),
                Some("object"),
                "{} input must have an object root",
                tool.name
            );
            assert_eq!(
                schema.get("additionalProperties").and_then(Value::as_bool),
                Some(false),
                "{} input root must reject unknown fields",
                tool.name
            );
        }

        for (tool_name, pointer, expected) in [
            (
                "boost_instagram_post",
                "/properties/countries/maxItems",
                250,
            ),
            (
                "create_ad_set",
                "/$defs/EstimateGeoLocations/properties/countries/maxItems",
                250,
            ),
            (
                "estimate_audience_size",
                "/$defs/EstimateGeoLocations/properties/countries/maxItems",
                250,
            ),
            (
                "update_ad_set",
                "/$defs/EstimateGeoLocations/properties/countries/maxItems",
                250,
            ),
            (
                "manage_custom_audience_users",
                "/properties/data/maxItems",
                1_000,
            ),
            (
                "manage_custom_audience_users",
                "/properties/data/items/maxItems",
                15,
            ),
            (
                "manage_custom_audience_users",
                "/properties/schema/maxItems",
                15,
            ),
            (
                "search_ads_archive",
                "/properties/ad_reached_countries/maxItems",
                25,
            ),
            (
                "suggest_interests",
                "/properties/interest_list/maxItems",
                25,
            ),
        ] {
            let tool = tools
                .iter()
                .find(|tool| tool.name.as_ref() == tool_name)
                .unwrap();
            let schema = serde_json::to_value(&tool.input_schema).unwrap();
            assert_eq!(
                schema.pointer(pointer).and_then(Value::as_u64),
                Some(expected),
                "{tool_name}{pointer} must expose its runtime maximum"
            );
        }
    }

    #[test]
    fn reach_frequency_quote_is_visible_and_safely_annotated() {
        let tool = server()
            .tool_definitions()
            .into_iter()
            .find(|tool| tool.name == "create_reach_frequency_prediction")
            .unwrap();
        let annotations = tool.annotations.unwrap();
        assert_eq!(annotations.read_only_hint, Some(false));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(annotations.idempotent_hint, Some(false));
    }

    #[test]
    fn every_tool_belongs_to_a_toolset() {
        for tool in server().tool_definitions() {
            assert!(
                crate::toolsets::toolset_of(&tool.name).is_some(),
                "{} has no toolset in src/toolsets.rs",
                tool.name
            );
        }
    }

    #[test]
    fn toolsets_hide_and_unroute_other_groups() {
        let all = server().tool_definitions().len();
        let filtered = MetaAdsServer::new(
            MetaConfig::for_test("https://graph.facebook.com/v27.0", None)
                .with_toolsets("insights"),
        )
        .unwrap();
        let names = filtered
            .tool_definitions()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect::<Vec<_>>();
        assert!(names.len() < all);
        assert!(names.iter().any(|name| name == "list_campaigns"));
        assert!(names.iter().any(|name| name == "list_insights"));
        assert!(!names.iter().any(|name| name == "send_capi_events"));
        assert!(!filtered.tool_router.has_route("send_capi_events"));
        for name in &names {
            let set = crate::toolsets::toolset_of(name).unwrap();
            assert!(matches!(
                set,
                crate::toolsets::Toolset::Core | crate::toolsets::Toolset::Insights
            ));
        }
    }

    #[test]
    fn tools_list_carries_cache_hints_only_for_current_protocol() {
        use rmcp::model::{CacheScope, ProtocolVersion};

        let current = super::tools_list_result(Vec::new(), Some(ProtocolVersion::V_2026_07_28));
        assert_eq!(current.ttl_ms, Some(super::TOOLS_LIST_TTL_MS));
        assert_eq!(current.cache_scope, Some(CacheScope::Public));
        for legacy in [None, Some(ProtocolVersion::V_2025_11_25)] {
            let result = super::tools_list_result(Vec::new(), legacy);
            assert_eq!(result.ttl_ms, None);
            assert_eq!(result.cache_scope, None);
        }
    }

    #[test]
    fn instructions_are_self_contained_within_codex_prefix() {
        let instructions = server().get_info().instructions.unwrap();
        assert!(instructions.chars().count() <= 512);
        assert!(instructions.contains("never place access tokens"));
        assert!(instructions.contains("reconcile unknown outcomes"));
        assert!(instructions.contains("next_cursor"));
    }

    #[tokio::test]
    async fn caller_errors_are_structured_and_marked_as_tool_errors() {
        let response = server()
            .list_ad_accounts(Parameters(ListAdAccountsInput {
                meta_user_id: None,
                page_size: None,
                page_cursor: None,
            }))
            .await
            .into_call_tool_result()
            .unwrap();

        let CallToolResponse::Complete(result) = response else {
            panic!("tool unexpectedly requested follow-up work");
        };
        assert_eq!(result.is_error, Some(true));
        let structured = result.structured_content.unwrap();
        assert_eq!(structured["status"], "error");
        assert_eq!(structured["error"]["code"], "AUTH_REQUIRED");
    }
}
