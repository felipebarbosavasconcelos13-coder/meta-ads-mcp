# Referência de tools do armavita-meta-ads-mcp

<!-- Gerado por scripts/gen-skill-tools-reference.mjs a partir de um dump de tools/list. Não edite à mão: rode o script de novo. -->

Total listado: **160** (136 locais + 24 da ponte oficial). Leitura: 91, escrita: 37, destrutiva: 32.

- `[leitura]`: `readOnlyHint=true`. `[escrita]`: muda estado, `destructiveHint=false`. `[destrutiva]`: `destructiveHint=true` (altera ou remove estado existente).
- "Obrigatórios" é o `required` do `inputSchema`; quando um parâmetro tem variantes, o valor do discriminador aparece entre parênteses. Os demais campos e limites estão no schema da tool.
- Grupo = valor de `META_ADS_TOOLSETS`. `core` está sempre ligado.

| Grupo | Tools |
| --- | ---: |
| `core` | 65 |
| `insights` | 8 |
| `audiences` | 11 |
| `catalogs` | 16 |
| `measurement` | 8 |
| `leads` | 6 |
| `business` | 12 |
| `automation` | 6 |
| `planning` | 4 |
| `official` | 24 |

## `core` (65)

Sempre ligado. Contas, campanhas, conjuntos, anúncios, criativos, mídia, Páginas, segmentação, comentários, extensões, rótulos, cronogramas de orçamento, planos de mutação, opportunity score e problemas de entrega.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `apply_mutation_plan` | [destrutiva] | Send one reviewed, frozen Meta request once per apply. | `plan_id`, `confirmation_token`, `apply_acknowledgement` |
| `batch_read` | [leitura] | Read up to 50 Graph objects or edges in one request (Graph Batch API, GET only). | `requests` |
| `boost_instagram_post` | [escrita] | Boost an existing Instagram post in one call: creates campaign, ad set, creative (source_instagram_media_id + instagram_user_id), and ad, all PAUSED by default. | `ad_account_id`, `instagram_user_id`, `source_instagram_media_id`, `objective`, `budget` (kind: daily\|lifetime), `duration_days`, `countries` |
| `build_mutation_plan` | [escrita] | Freeze one bounded Graph v27 create, update, or delete plan for campaigns, ad sets, ads, creatives, custom audiences, or reach/frequency. | `reason`, `action` (type: create\|update\|delete) |
| `change_ad_labels` | [destrutiva] | Add or remove labels on one verified campaign, ad set, ad or creative. | `ad_account_id`, `object_id`, `object_kind`, `label_ids`, `action` (kind: add\|remove) |
| `clone_ad` | [escrita] | Copy one Meta ad through the v27 copies edge; defaults to PAUSED and repeated calls can duplicate it. | `ad_account_id`, `ad_id` |
| `clone_ad_set` | [escrita] | Copy one Meta ad set through the v27 copies edge; defaults to PAUSED and can optionally copy child ads. | `ad_account_id`, `ad_set_id` |
| `clone_campaign` | [escrita] | Copy one Meta campaign through the v27 copies edge; the copy defaults to PAUSED. | `ad_account_id`, `campaign_id` |
| `create_ad` | [escrita] | Create one Meta ad from an existing creative; defaults to PAUSED and repeated calls can duplicate it. | `ad_account_id`, `name`, `ad_set_id`, `ad_creative_id` |
| `create_ad_creative` | [escrita] | Create one typed reusable Meta ad creative; repeated calls can duplicate it. | `ad_account_id`, `name`, `content` (kind: existing_post\|instagram_media\|partnership_ad_code\|placement_customized\|multi_media\|image\|video\|carousel\|flexible_image\|catalog) |
| `create_ad_set` | [escrita] | Create one typed Meta ad set; delivery defaults to PAUSED and repeated calls can duplicate it. | `ad_account_id`, `campaign_id`, `name`, `optimization_goal`, `billing_event`, `budget` (kind: daily\|lifetime\|campaign), `targeting` |
| `create_campaign` | [escrita] | Create one typed Meta campaign; delivery defaults to PAUSED and repeated calls can duplicate it. | `ad_account_id`, `name`, `objective`, `budget` (kind: daily\|lifetime\|ad_set_level) |
| `create_campaign_budget_schedule` | [escrita] | Create one bounded high-demand budget schedule; repeated calls can duplicate the schedule. | `ad_account_id`, `campaign_id`, `budget` (kind: absolute\|multiplier), `time_start`, `time_end` |
| `delete_ad_media` | [destrutiva] | Remove an image or video through its ad-account library edge. | `ad_account_id`, `media` (kind: image_hash\|image_id\|video), `removal_acknowledgement` |
| `discard_mutation_plan` | [escrita] | Discard one pending local Meta mutation plan without contacting Meta. | `plan_id` |
| `duplicate_ad_object` | [escrita] | Copy one campaign, ad set or ad 1-20 times through the v27 copies edge, one write per copy, in sequence; copies default to PAUSED. | `apply_acknowledgement`, `copies`, `source` (object_type: campaign\|ad_set\|ad) |
| `estimate_audience_size` | [leitura] | Estimate a bounded common v27 targeting spec as readiness plus lower and upper user bounds. | `ad_account_id`, `targeting` |
| `generate_creative_previews` | [leitura] | Preview an existing creative or a draft specification before creating an ad. | `ad_account_id`, `creative`, `ad_format` |
| `get_account_controls` | [leitura] | Read account-wide audience, placement, age, and campaign-error controls. | `ad_account_id` |
| `get_mutation_plan` | [leitura] | Read one unexpired local Meta mutation-plan preview and status without exposing its frozen form. | `plan_id` |
| `inspect_access_token` | [leitura] | Inspect the configured Meta token with debug_token: validity, type, app, expiry, granted scopes (with the assets each is limited to) and missing recommended scopes. | — |
| `inspect_ad_object` | [leitura] | Read selected v27 fields from an ad object. | `kind`, `object_id`, `fields` |
| `list_ad_accounts` | [leitura] | List Meta ad accounts visible to the configured user, with bounded cursor pagination. | — |
| `list_ad_creatives` | [leitura] | List compact creative metadata attached to one ad without large story or asset-feed specs. | `ad_id` |
| `list_ad_images` | [leitura] | List bounded ad-image metadata for an account; returns hashes and URLs, never image bytes. | `ad_account_id` |
| `list_ad_previews` | [leitura] | Render one bounded Meta ad-preview format; defaults to desktop feed to avoid probe requests. | `ad_id` |
| `list_ad_sets` | [leitura] | List Meta ad sets for an account or campaign with bounded cursor pagination. | `ad_account_id` |
| `list_ad_videos` | [leitura] | List bounded ad-video metadata for an account; never returns source media bytes. | `ad_account_id` |
| `list_ads` | [leitura] | List compact Meta ad summaries for an account, campaign, or ad set with cursor pagination. | `ad_account_id` |
| `list_campaigns` | [leitura] | List campaigns for one Meta ad account with bounded v27 filters and cursor pagination. | `ad_account_id` |
| `list_delivery_issues` | [leitura] | Scan an ad account's campaigns, ad sets and ads (deleted and archived skipped, bounded pages) and return only those Meta flags: issues_info entries, ad review disapproval reasons, or DISAPPROVED/WITH_ISSUES status. | `ad_account_id` |
| `list_pages` | [leitura] | List or filter user-promotable, business-owned, or business-client Facebook Pages. | — |
| `list_recommendations` | [leitura] | List advisory account recommendations without provider action payloads or signatures. | `ad_account_id` |
| `manage_ad_comment` | [destrutiva] | Reply to or hide/unhide a verified Facebook, Instagram or Threads ad comment. | `target` (platform: facebook\|instagram\|threads), `comment_id`, `action` (kind: reply\|set_hidden\|delete) |
| `manage_ad_extensions` | [destrutiva] | Apply a recommendation, create playable assets or store-location Page sets, set tracking defaults, translate value rules, or explicitly accept audience terms. | `operation` (action: apply_recommendation\|create_playable\|create_place_page_set\|set_tracking_defaults\|accept_custom_audience_terms\|translate_value_rule_set) |
| `manage_ad_label` | [destrutiva] | Create, rename or delete an ad-account label. | `ad_account_id`, `action` (kind: create\|rename\|delete) |
| `manage_budget_schedules` | [destrutiva] | Create an ad-set budget schedule or update/delete a campaign or ad-set schedule. | `operation` (action: create_ad_set\|update\|delete) |
| `manage_instant_experiences` | [destrutiva] | Create drafts/elements, edit unpublished experiences, publish, hide or delete elements. | `page_id`, `operation` (action: create\|update\|publish\|set_hidden\|create_element\|delete_element), `apply_acknowledgement` |
| `query_targeting` | [leitura] | Browse, search, suggest, validate or describe account targeting; estimate delivery and read minimum budgets. | `ad_account_id`, `operation`, `parameters` |
| `read_ad` | [leitura] | Read compact metadata for one Meta ad by numeric ID. | `ad_id` |
| `read_ad_account` | [leitura] | Read metadata for one Meta ad account by numeric ID. | `ad_account_id` |
| `read_ad_assets` | [leitura] | Discover eligible Instagram identities, existing Page posts, Instagram/partner media, and Threads ad media for advertising. | `target` (kind: page_instagram_accounts\|ad_account_instagram_accounts\|page_backed_instagram_accounts\|page_posts\|page_photos\|page_videos\|instagram_media\|partnership_media\|instagram_media_detail\|threads_ad_media) |
| `read_ad_comments` | [leitura] | Read comments for a Facebook/Instagram ad's current creative, or direct replies for Threads ad media. | `target` (platform: facebook\|instagram\|threads) |
| `read_ad_creative` | [leitura] | Read compact metadata for one Meta ad creative by numeric ID. | `ad_creative_id` |
| `read_ad_extensions` | [leitura] | Inspect creative insights, playable assets, store-location Page sets, account tracking defaults or custom-audience terms. | `operation` (action: creative_insights\|playables\|playable\|cloud_playables\|cloud_playable\|place_page_sets\|place_page_set\|tracking_defaults\|custom_audience_terms) |
| `read_ad_image` | [leitura] | Return one ad's primary image as bounded native MCP image content from approved Meta CDNs. | `ad_id` |
| `read_ad_inventory` | [leitura] | Read account creatives, saved audiences, labels, ad volume and recommendation signatures, or audience health, upload sessions and sharing. | `target` (kind: account\|audience\|label) |
| `read_ad_set` | [leitura] | Read details for one Meta ad set by numeric ID. | `ad_set_id` |
| `read_budget_schedules` | [leitura] | List campaign/ad-set budget schedules or read a high-demand period. | `operation` (action: list\|read) |
| `read_campaign` | [leitura] | Read compact metadata for one Meta campaign by numeric ID. | `campaign_id` |
| `read_instant_experiences` | [leitura] | List Page Instant Experiences, inspect elements/templates, or return preview HTML. | `page_id`, `operation` (action: list\|read\|list_elements\|read_element\|preview\|template) |
| `read_opportunity_score` | [leitura] | Read an ad account's opportunity score (0-100) and, optionally, its daily history for up to 45 days with the per-campaign reasons behind each change. | `ad_account_id` |
| `search_behaviors` | [leitura] | List current Meta behavior-targeting categories with bounded cursor pagination. | — |
| `search_demographics` | [leitura] | List one current Meta demographic targeting class with bounded cursor pagination. | — |
| `search_geo_locations` | [leitura] | Autocomplete current Meta geo targets and return stable keys plus compact hierarchy data. | `query` |
| `search_interests` | [leitura] | Autocomplete current Meta interest targets with bounded audience-size ranges. | `query` |
| `suggest_interests` | [leitura] | Suggest related Meta interest targets from a bounded list of seed names. | `interest_list` |
| `update_account_controls` | [escrita] | Set one or both bounded account-wide audience or placement control objects. | `ad_account_id` |
| `update_ad` | [destrutiva] | Update explicitly supplied fields on one Meta ad; ACTIVE may begin delivery and ARCHIVED is effectively permanent. | `ad_account_id`, `ad_id` |
| `update_ad_creative` | [escrita] | Rename one Meta ad creative; content is immutable, so replace the creative to change it. | `ad_account_id`, `ad_creative_id`, `name` |
| `update_ad_set` | [destrutiva] | Update explicitly supplied fields on one Meta ad set; ACTIVE may begin delivery and ARCHIVED is effectively permanent. | `ad_account_id`, `ad_set_id` |
| `update_campaign` | [destrutiva] | Update explicitly supplied fields on one Meta campaign; ACTIVE may begin delivery and ARCHIVED is effectively permanent. | `ad_account_id`, `campaign_id` |
| `upload_ad_image_asset` | [escrita] | Upload a local JPEG/PNG from META_MEDIA_ROOT, fetch one from a public HTTPS URL, or copy an image across accounts. | `ad_account_id`, `source` (kind: local_file\|https_url\|existing_account_image) |
| `upload_ad_video_asset` | [escrita] | Upload one local MP4/MOV from META_MEDIA_ROOT or ask Meta to fetch one public HTTPS video. | `ad_account_id`, `source` (kind: local_file\|https_url) |
| `upload_page_ad_media` | [escrita] | Upload unpublished Page photos or videos for ads and Instant Experiences. | `page_id`, `media_kind`, `source` (kind: local_file\|https_url) |

## `insights` (8)

Insights, jobs assíncronos de relatório, relatórios, métricas derivadas e tendência de desempenho.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `create_insights_job` | [escrita] | Start one async Meta Insights report run; repeated calls can create duplicate jobs. | `object_id` |
| `create_report` | [leitura] | Create a compact read-only performance summary for one Meta object and optional comparison period. | `object_id`, `scope` |
| `export_insights_job` | [escrita] | Write the rows of a completed async Insights job to a CSV file under META_MEDIA_ROOT/reports/ and return only the path, row count and columns. | `report_run_id` |
| `list_ad_custom_derived_metrics` | [leitura] | List bounded custom derived metrics owned by one Meta Business under the v27 contract. | `business_id` |
| `list_insights` | [leitura] | Read bounded Meta Insights rows without aggregating non-additive metrics such as reach. | `object_id` |
| `read_insights_job` | [leitura] | Read status and bounded error metadata for one async Meta Insights report run. | `report_run_id` |
| `read_insights_job_results` | [leitura] | Read one bounded cursor page from a completed async Meta Insights report run. | `report_run_id` |
| `read_performance_trend` | [leitura] | Compare an object's current window with the previous one of equal length: daily or weekly series plus totals and percent change for spend, impressions, clicks, ctr, cpc, cpm and chosen result actions. | `object_id` |

## `audiences` (11)

Públicos personalizados, semelhantes, de engajamento e de site.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `audit_audiences` | [leitura] | Read the size and health of an ad account's custom audiences using Meta's status codes: flags audiences too small to deliver or to seed lookalikes, still populating, needing attention, or sharing the same rule. | `ad_account_id` |
| `create_custom_audience` | [escrita] | Create one empty customer-list audience; repeated calls can create duplicates. | `ad_account_id`, `name`, `customer_file_source` |
| `create_engagement_audience` | [escrita] | Create one engagement or website custom audience from typed rules: Instagram or Facebook Page engagement (up to 730 days) or pixel activity (up to 180 days; Purchase up to 730). | `ad_account_id`, `name`, `inclusions` |
| `create_lookalike_audience` | [escrita] | Create one typed lookalike; it delivers to the locations of the ad sets using it (v27). | `ad_account_id`, `name`, `origin_audience_id`, `lookalike_spec` |
| `delete_custom_audience` | [destrutiva] | Permanently delete one custom audience after CONFIRM_META_ADS_REMOVALS; reconcile current state before retrying an ambiguous failure. | `ad_account_id`, `custom_audience_id`, `removal_acknowledgement` |
| `ensure_audience_set` | [escrita] | Preview, then create, a set of engagement and website audiences (preset funnel_core or engagement_matrix, or your own). | `ad_account_id` |
| `list_custom_audiences` | [leitura] | List compact custom-audience metadata without members, rules, or source payloads. | `ad_account_id` |
| `manage_custom_audience_users` | [destrutiva] | Add, remove, or session-replace bounded customer rows with field-specific hashing; removal or replace requires CONFIRM_META_ADS_REMOVALS. | `ad_account_id`, `custom_audience_id`, `operation`, `schema`, `data` |
| `read_custom_audience` | [leitura] | Read compact aggregate metadata for one custom audience; never returns members. | `custom_audience_id` |
| `share_custom_audience` | [destrutiva] | Grant or revoke ad-account access to an owned Custom Audience. | `ad_account_id`, `custom_audience_id`, `recipient_ad_account_ids`, `action` (kind: add\|remove) |
| `update_custom_audience` | [escrita] | Update the bounded name or description of one customer-list audience. | `ad_account_id`, `custom_audience_id` |

## `catalogs` (16)

Catálogos, produtos, feeds, lotes de itens e sinais de marketplace.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `batch_catalog_items` | [destrutiva] | Upsert/delete bounded catalog items, including vertical, localized, geolocated, or versioned attributes. | `catalog_id`, `kind`, `item_type`, `operations` |
| `batch_products` | [destrutiva] | Submit bounded catalog upserts and deletions; delete operations require CONFIRM_META_ADS_REMOVALS, and ambiguous outcomes require reconciliation. | `product_catalog_id`, `operations` |
| `configure_catalog_advertising` | [destrutiva] | Configure catalog categories, generated images, collaborative-ad image banks, or marketplace partner seller/deal batches. | `catalog_id`, `action`, `fields` |
| `create_feed_error_report` | [escrita] | Request an error report for one feed upload; read its error_report field afterward. | `feed_upload_id` |
| `delete_catalog_object` | [destrutiva] | Delete one catalog, set, feed, rule, product/group, hotel, or home listing after CONFIRM_META_ADS_REMOVALS. | `kind`, `object_id`, `removal_acknowledgement` |
| `list_catalog_resources` | [leitura] | Browse catalog items, feeds, diagnostics, event matching, assignments, upload errors, and schedules. | `collection`, `parent_id` |
| `list_product_catalogs` | [leitura] | List compact product-catalog metadata owned by one Meta business. | `business_id` |
| `list_product_sets` | [leitura] | List bounded product-set metadata and compact filter text from one catalog. | `product_catalog_id` |
| `list_products` | [leitura] | List compact products from one Meta catalog without descriptions or media arrays. | `product_catalog_id` |
| `manage_catalog_connection` | [destrutiva] | Connect catalog event sources, assign users/agencies, connect a Page store, or associate supplementary feeds. | `action`, `parent_id`, `fields` |
| `read_catalog_batch_status` | [leitura] | Read completion, warnings, and errors for a catalog item, product-set, hotel-room, or pricing-variable batch handle. | `catalog_id`, `kind`, `handle` |
| `read_catalog_object` | [leitura] | Read catalog, product, set, feed, upload, rule, or vertical-item details with bounded selectable fields. | `kind`, `object_id` |
| `send_marketplace_signal` | [escrita] | Send one marketplace partner conversion signal. | `catalog_id`, `event_name`, `conversion_type`, `event_id`, `event_time`, `user_data` |
| `upload_catalog_feed` | [destrutiva] | Upload a product, hotel-room, or pricing-variable feed from public HTTPS or a CSV/TSV/XML/JSON file under META_MEDIA_ROOT (64 MiB maximum). | `kind`, `parent_id` |
| `upsert_product` | [escrita] | Create or update one catalog product by stable retailer ID through Meta's v27 product edge. | `product_catalog_id`, `product` |
| `write_catalog_object` | [destrutiva] | Create or update a catalog, product set, feed, feed rule, schedule, group, or supported item. | `kind`, `operation`, `target_id`, `fields` |

## `measurement` (8)

Conversions API, datasets e conversões personalizadas.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `create_custom_conversion` | [escrita] | Create one bounded custom conversion; repeated calls can create duplicates. | `ad_account_id`, `name`, `event_source_id`, `rule`, `custom_event_type` |
| `delete_custom_conversion` | [destrutiva] | Archive or delete one custom conversion after CONFIRM_META_ADS_REMOVALS; reconcile current state before retrying an ambiguous failure. | `ad_account_id`, `custom_conversion_id`, `removal_acknowledgement` |
| `list_business_datasets` | [leitura] | List compact Ads Dataset metadata from a Meta business's current ads_dataset edge. | `business_id` |
| `list_custom_conversions` | [leitura] | List compact custom-conversion metadata for one Meta ad account. | `ad_account_id` |
| `read_custom_conversion` | [leitura] | Read one custom conversion, with bounded rule text and explicit truncation flags. | `custom_conversion_id` |
| `read_dataset_quality` | [leitura] | Read compact ingestion and matching quality for one Ads Dataset owned by a Meta business. | `business_id`, `dataset_id` |
| `send_capi_events` | [escrita] | Submit a bounded Conversions API event batch; matchable PII is normalized and SHA-256 hashed locally. | `dataset_id`, `events` |
| `update_custom_conversion` | [escrita] | Update only the current writable name, description, or default value fields. | `ad_account_id`, `custom_conversion_id` |

## `leads` (6)

Formulários instantâneos, leads, leads de teste e webhooks de lead.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `create_lead_form` | [escrita] | Create an Instant Form on a Page using bounded v27 questions, privacy policy, thank-you page and quality settings. | `page_id`, `fields` |
| `create_test_lead` | [escrita] | Create one synthetic lead for an Instant Form to test lead retrieval and webhooks. | `form_id` |
| `delete_test_lead` | [destrutiva] | Delete a lead only after verifying it belongs to the form's test_leads edge. | `form_id`, `lead_id`, `removal_acknowledgement` |
| `manage_lead_subscription` | [destrutiva] | Subscribe the configured app to a Page's leadgen webhook, or disconnect the app and ALL its Page subscriptions with removal acknowledgement. | `page_id`, `action` (kind: subscribe\|unsubscribe_app) |
| `read_lead_data` | [leitura] | Read Instant Forms, submitted leads, test leads, or Page webhook subscriptions. | `target` (kind: forms\|form\|leads\|lead\|test_leads\|subscriptions) |
| `set_lead_form_status` | [destrutiva] | Archive or reactivate a Page's Instant Form. | `page_id`, `form_id`, `status` |

## `business` (12)

Ativos do Business, permissões de parceria, Threads e contas do IG ligadas à Página.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `create_business_asset` | [escrita] | Create a pixel, dataset, user, ad account or publisher blocklist. | `kind`, `parent_id`, `fields` |
| `create_page_backed_instagram_account` | [escrita] | Create the Page-backed Instagram advertising identity for a Page without an Instagram account. | `page_id` |
| `create_threads_account` | [escrita] | Create one Instagram- or Page-backed Threads account; Meta (v26+) does not accept its ID as a creative input. | `mode` |
| `delete_business_asset` | [destrutiva] | Remove a business user or delete a publisher blocklist after verifying its kind. | `kind`, `object_id`, `removal_acknowledgement` |
| `get_threads_account` | [leitura] | Resolve an associated, Instagram-backed, or Page-backed Threads account relationship. | — |
| `grant_branded_content_ad_permission` | [escrita] | Grant one creator partnership-ad permission; verify current permissions before retrying an ambiguous failure. | `instagram_business_account_id`, `creator_instagram_account`, `creator_instagram_username` |
| `list_branded_content_ad_permissions` | [leitura] | List account-level partnership-ad permissions for one Instagram professional account. | `instagram_business_account_id` |
| `list_business_assets` | [leitura] | Discover businesses, account/user access, pixels/datasets, activity logs, pixel event statistics and diagnostics, and publisher blocklists. | `collection`, `parent_id` |
| `manage_business_asset_access` | [destrutiva] | Assign users/agencies, share pixels with ad accounts, claim/remove business accounts, or append blocked publishers. | `action`, `parent_id`, `fields` |
| `read_business_asset` | [leitura] | Read business, account, pixel settings, user, or publisher blocklist details. | `kind`, `object_id` |
| `revoke_branded_content_ad_permission` | [destrutiva] | Revoke one creator partnership-ad permission after CONFIRM_META_ADS_REMOVALS; verify current permissions before retrying an ambiguous failure. | `instagram_business_account_id`, `creator_instagram_account`, `creator_instagram_username`, `removal_acknowledgement` |
| `update_business_asset` | [destrutiva] | Update verified business/account settings, pixel matching/cookie settings, user access or blocklist spec. | `kind`, `object_id`, `fields` |

## `automation` (6)

Regras, estudos A/B e regras de valor.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `manage_ad_rules` | [destrutiva] | Create disabled rules, update, preview, execute or delete. | `operation` (action: create\|update\|delete\|preview\|execute) |
| `manage_ad_studies` | [destrutiva] | Create or edit Business studies, cells and objectives, or delete a study. | `operation` (action: create\|update\|update_cell\|update_objective\|delete) |
| `manage_value_rules` | [destrutiva] | Create, update or delete value-rule sets. | `operation` (action: create\|update\|delete) |
| `read_ad_rules` | [leitura] | List or inspect Meta automated rules and execution history. | `operation` (action: list\|read\|governing_object\|history\|account_history) |
| `read_ad_studies` | [leitura] | List Business A/B studies, inspect cells and objectives, or retrieve objective results. | `operation` (action: list\|list_account\|impacting_account\|list_delivery_object\|read\|cells\|read_cell\|cell_entities\|objectives\|results) |
| `read_value_rules` | [leitura] | List Meta value-rule sets or inspect a set and its rules. | `operation` (action: list\|read\|rules) |

## `planning` (4)

Previsões de alcance e frequência e busca na Biblioteca de Anúncios.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `create_reach_frequency_prediction` | [escrita] | Create one bounded Graph v27 budget-to-reach quote without reserving inventory; verify the prediction list before retrying an ambiguous failure. | `ad_account_id`, `facebook_page_id`, `budget`, `start_time`, `stop_time`, `country` |
| `list_reach_frequency_predictions` | [leitura] | List compact reach-and-frequency predictions for one reservation-capable ad account. | `ad_account_id` |
| `read_reach_frequency_prediction` | [leitura] | Read one bounded Meta reach-and-frequency prediction and its capped budget curve. | `rf_prediction_id` |
| `search_ads_archive` | [leitura] | Search Meta's public Ads Library with typed v27 filters and bounded cursor results. | `ad_reached_countries` |

## `official` (24)

Ponte para o MCP oficial da Meta (`https://mcp.facebook.com/ads`). Leituras ligadas por padrão; escritas só com `META_ADS_OFFICIAL_WRITES=on`.

| Tool | Tipo | O que faz | Obrigatórios |
| --- | --- | --- | --- |
| `ads_catalog_event_source_get_catalogs` | [leitura] | List catalogs connected to an event source, or compare their observed product match rates. | `event_source_id` |
| `ads_catalog_event_source_get_health` | [leitura] | Report catalog-pair matching and setup issues for connected event sources. | `catalog_id` |
| `ads_catalog_event_source_get_recommendations` | [leitura] | Recommend the event sources (pixels) to connect to a product catalog. | `catalog_id` |
| `ads_catalog_get_dynamic_ads_health` | [leitura] | Checks Advantage+ catalog ads health (formerly Dynamic Ads) for a catalog or product set. | — |
| `ads_catalog_list_dpa_eligible_catalogs` | [leitura] | Lists and ranks DPA / Advantage+ eligible catalogs for an ad account, with optional context tuning (ad_url, pixel/page) and health signals. | `ad_account_id` |
| `ads_catalog_list_guidance` | [leitura] | Returns Meta's guidance for catalog creative work as markdown, to follow while you plan, create, and review. | `guidance` |
| `ads_catalog_list_partner_integrations` | [leitura] | List partner platform integrations connected to a catalog — Shopify, WooCommerce, Magento, etc. | `entity_id` |
| `ads_catalog_list_video_template_assets` | [leitura] | Lists the media an advertiser can use in a product video template, exactly as the Commerce Manager video editor's media library shows it: one library tab at a time, either from the catalog's own media library or from... | `catalog_id`, `library_type`, `source` |
| `ads_catalog_list_video_templates` | [leitura] | Lists a product set's product video templates and their generation progress, as the Commerce Manager Video template hub shows them. | `product_set_id` |
| `ads_experiment_check_eligibility` | [leitura] | **CRITICAL TRIGGER:** Call this tool whenever a user asks about measuring incrementality, incremental conversions, causal impact, or if their ads can run an A/B test or Lift study. | `ad_account_id` |
| `ads_experiment_lift_get_test` | [leitura] | Fetches a single lift study by its study ID and returns full details — cells, objectives, and incremental results. | `study_id` |
| `ads_get_async_result` | [leitura] | Collects the result of asynchronous Ads work you started earlier. | `job_id` |
| `ads_get_errors` | [leitura] | Fetches delivery-blocking errors for a campaign, ad set or ad. | `entity_ids` |
| `ads_get_field_context` | [leitura] | Returns rich metadata for ads fields (canonical name, display name, type, description, filterability, sortability, enum values, aliases, metric flag, supported levels). | — |
| `ads_get_help_article` | [leitura] | Retrieves help center articles relevant to the user's question about advertising concepts, policies, or how-to guides. | `search_query` |
| `ads_get_opportunity_score` | [leitura] | Fetches the current account-level opportunity score (0-100) and the MAPI-supported subset of recommendations for an ad account. | `ad_account_id` |
| `ads_insights_advertiser_context` | [leitura] | Provides an overview of the advertiser's business context and marketing funnel to determine the most relevant optimization goal and approach | `ad_account_id` |
| `ads_insights_anomaly_signal` | [leitura] | Surfaces alerts and warnings about deviations in ad performance, including unusual patterns, spikes or drops. | `ad_account_id` |
| `ads_insights_auction_ranking_benchmarks` | [leitura] | Highlights which ads have generated stronger results in the auction and identifies factors (bid, ad quality) that can be optimized for improved performance. | `ad_account_id` |
| `ads_insights_industry_benchmark` | [leitura] | Compares ad set performance against aggregated benchmarks from similar advertisers, optionally filtered by spend tier, optimization goal, and an explicitly requested industry sub-vertical. | `ad_account_id` |
| `ads_insights_performance_trend` | [leitura] | Analyzes the direction and changes in key ad performance metrics over time, including Cost Per Click (CPC), Cost Per Mille (CPM), Cost Per Result (CPR), Return on Ad Spend (ROAS), Click-Through Rate (CTR), and Convers... | `ad_account_id` |
| `ads_insights_performance_vs_peers` | [leitura] | Compares an ad set's delivery and efficiency metrics (cost per result, CPM, CTR, plus its funnel stage's metrics such as landing page view rate, conversion rate and ROAS, and CPC when requested as analysis_metric) aga... | `ad_account_id` |
| `ads_pixel_event_read` | [leitura] | Reads Meta Pixel conversion event rules. | `items` |
| `ads_pixel_parameter_read` | [leitura] | Reads Meta Pixel parameter extractors. | `items` |

Escritas oficiais fora desta listagem (aparecem só com `META_ADS_OFFICIAL_WRITES=on`; exigem `apply_acknowledgement=APPLY_LIVE_META_ADS_CHANGES`, e as exclusões também `removal_acknowledgement=CONFIRM_META_ADS_REMOVALS`):

- `ads_experiment_lift_create_test` [escrita]
- `ads_boost_ig_post` [escrita]
- `ads_pixel_event_create` [escrita]
- `ads_pixel_parameter_create` [escrita]
- `ads_catalog_create_video_template` [escrita]
- `ads_pixel_event_update` [destrutiva]
- `ads_pixel_event_delete` [destrutiva]
- `ads_pixel_parameter_update` [destrutiva]
- `ads_pixel_parameter_delete` [destrutiva]
- `ads_catalog_delete_video_template` [destrutiva]
