# Setup

The [README](../README.md) covers the quick start. This page covers the extra settings.

## Build and run

You need Rust 1.98.0, a C/C++ compiler, and CMake. From an extracted source package:

```bash
cargo install --locked --path .
armavita-meta-ads-mcp --version
```

The installed command must be on your MCP client's PATH. `run.sh` can also start an already-built
or installed binary.

## Authentication

Set `META_ACCESS_TOKEN` in the environment that launches your MCP client, or use browser login:

1. Set `META_APP_ID` and `META_APP_SECRET` in your environment.
2. Run `armavita-meta-ads-mcp --login` and finish the browser prompts.
3. Restart your MCP client.

An environment token takes priority over a saved login. Browser login uses a local callback on
ports 8080–8089. On Windows, use an environment token; private OAuth caching is supported on
macOS/Linux.

Saved login locations:

- macOS: `~/Library/Application Support/armavita-meta-ads-mcp/token_cache.json`
- Linux: `${XDG_CONFIG_HOME:-$HOME/.config}/armavita-meta-ads-mcp/token_cache.json`

To start over, delete the cache file and log in again. Keep these files private.

### Permissions

The default login requests `ads_management`, `ads_read`, `business_management`, `pages_show_list`,
`pages_read_engagement`, `pages_manage_ads`, `leads_retrieval`, `catalog_management`,
`instagram_basic`, and `threads_business_basic`.

Partnership permission writes need `instagram_branded_content_ads_brand` and the appropriate
ADVERTISER asset role. Other workflows may need these additional permissions:

| Workflow | Permissions |
| --- | --- |
| Instant Forms and submissions | Page lead access |
| Lead webhook subscriptions | `pages_manage_metadata` |
| Page media uploads and form cover photos | `pages_manage_posts` |
| Facebook ad comments | `pages_read_user_content`, `pages_manage_engagement` |
| Instagram ad comments | `instagram_manage_comments` |

To add scopes, set `META_AUTH_SCOPE` to the **full** desired list—it replaces the defaults.
Your token must also have access to the accounts and assets you request.
Page tokens are resolved internally and never returned to your assistant.

`inspect_access_token` shows what the configured token can do: validity, type (user or system
user), app, expiry, granted scopes with the assets each is limited to, and which recommended
scopes are missing. It never returns the token.

### App secret proof (optional)

Set `META_APPSECRET_PROOF=1` together with `META_APP_SECRET` to sign every Graph request with
`appsecret_proof`, the HMAC-SHA256 of the access token keyed by the app secret. This protects a
leaked token from being used outside your app, and lets you enable *Require App Secret* in the
app's settings. The secret must belong to the app that issued the token, or Meta rejects every
call. Startup fails if the flag is on without a secret.

## Client configuration

### Codex

Add this to `~/.codex/config.toml` or your trusted project's `.codex/config.toml`:

```toml
[mcp_servers.meta-ads-armavita]
command = "armavita-meta-ads-mcp"
args = ["--transport=stdio"]
env_vars = ["META_ACCESS_TOKEN", "META_MEDIA_ROOT"]
startup_timeout_sec = 10
tool_timeout_sec = 330
default_tools_approval_mode = "writes"
```

Run `codex mcp list` to check the configuration.

### Claude Code

Use the included [`.mcp.json`](../.mcp.json). Launch Claude with `MCP_TOOL_TIMEOUT=330000` to allow
long-running calls. Pass credentials through the environment, not as values saved in JSON.

## Choosing tool groups

Every tool is exposed by default. To give an assistant a smaller catalog, set `META_ADS_TOOLSETS`
to a comma-separated list of groups:

| Group | Tools |
| --- | --- |
| `core` (always on) | Accounts, campaigns, ad sets, ads, creatives, one-step Instagram post boosting, media, Pages, targeting search, comments, extensions, labels, budget schedules, mutation plans, opportunity score, delivery issues |
| `insights` | Insights, async report jobs, reports, custom derived metrics, performance trend |
| `audiences` | Custom, lookalike, engagement and website audiences |
| `catalogs` | Catalogs, products, feeds, item batches, marketplace signals |
| `measurement` | Conversions API, datasets, custom conversions |
| `leads` | Instant Forms, leads, test leads, lead webhooks |
| `business` | Business assets, partnership permissions, Threads and Page-backed Instagram accounts |
| `automation` | Ad rules, studies, value rules |
| `planning` | Reach and frequency predictions, Ad Library search |
| `official` | Tools bridged from Meta's official MCP (see below) |

For example, `META_ADS_TOOLSETS=insights,audiences`. Unset, empty or `all` keeps every tool, and
an unknown name stops the server at startup. Tools outside the selection are neither listed nor
callable. A list without `official` turns the official MCP bridge off.

### Tool usage log

To find groups you never use, the server appends one line per tool call to a local JSONL file:
`{"day":"2026-12-03","tool":"list_campaigns","toolset":"core","ok":true}`. Only the UTC day, the
tool name, its group and whether the call succeeded are written: never arguments, ids, accounts,
tokens or error text, and nothing is sent anywhere. Unknown tool names are not recorded.

| `META_ADS_USAGE_LOG` | Effect |
| --- | --- |
| unset | Windows: `%LOCALAPPDATA%\armavita-meta-ads-mcp\usage.jsonl`; Linux: `$XDG_STATE_HOME/armavita-meta-ads-mcp/usage.jsonl` or `$HOME/.local/state/armavita-meta-ads-mcp/usage.jsonl` |
| `off`, `0`, `false`, `no` | Nothing is recorded |
| an absolute file path | That file (a relative path disables the log with a startup warning) |

Several server processes can share the file. Writing stops once it reaches about 20 MiB (delete it
to start over); the limit is approximate, since processes do not lock the file and each one checks
the size just before its own write, so it can be exceeded by a few lines. Only a regular file is
used: a FIFO, device or directory at that path is refused. Lines are written by one background
thread per process; if that thread falls behind by about a thousand calls, new lines are dropped.
A write failure never affects the tool call. To summarize it:

```sh
armavita-meta-ads-mcp --usage-report            # last 30 days
armavita-meta-ads-mcp --usage-report --days 90
```

The report covers the last N UTC days up to today (lines with an invalid or future date are
ignored) and shows total calls, calls and tools used per group, the most used tools, the groups
with no use, and a suggested `META_ADS_TOOLSETS` with only the used groups (plus `core`). Calls to
tools this version no longer has are summed as "unknown or retired tools" without their names.
When the file has reached the size limit, the report says so and makes no `META_ADS_TOOLSETS`
suggestion, since later calls were not recorded. It reads at most the first 25 MiB.

## Native diagnostics

Three read-only tools use the public Graph API v27.0 directly, so they work without the official
MCP bridge:

- `read_opportunity_score` (`core`): the account's real-time opportunity score
  (`act_<id>?fields=opportunity_score`). With `include_history`, `from_date`/`to_date` or
  `include_reasons`, it also reads `/opportunity_score_history`: daily snapshots for up to 45 days,
  optionally with the per-campaign changes behind each move. History lags up to two days, so
  `to_date` must be before today (default: two days ago, UTC). The recommendations themselves come
  from `list_recommendations`.
- `list_delivery_issues` (`core`): scans campaigns, ad sets and ads (deleted and archived skipped,
  at most `max_pages` pages per level) and returns only objects with `issues_info` entries,
  `ad_review_feedback` reasons, or status `DISAPPROVED`/`WITH_ISSUES`.
- `read_performance_trend` (`insights`): one Insights request with `time_increment` 1 or 7 that
  compares the current window with the previous one of equal length (default 7 days ending
  yesterday, UTC). It returns the series, window totals and percent change for spend,
  impressions, clicks, ctr, cpc, cpm and chosen action types (`actions:<type>`,
  `cost_per_action:<type>`). Ratios are recomputed from summed totals; days without delivery are
  absent from the series and count as zero.

## Official Meta MCP bridge

The server also exposes read-only tools from Meta's official Ads MCP
(`https://mcp.facebook.com/ads`) that have no native equivalent here. These 24 are bridged, plus
10 write tools when writes are on (see **Writes** below):

| Area | Tools |
| --- | --- |
| Diagnostics | `ads_get_opportunity_score`, `ads_get_errors`, `ads_get_async_result` |
| Insights | `ads_insights_anomaly_signal`, `ads_insights_performance_trend`, `ads_insights_industry_benchmark`, `ads_insights_performance_vs_peers`, `ads_insights_auction_ranking_benchmarks`, `ads_insights_advertiser_context` |
| Reference | `ads_get_field_context`, `ads_get_help_article` |
| Catalogs | `ads_catalog_list_guidance`, `ads_catalog_list_dpa_eligible_catalogs`, `ads_catalog_get_dynamic_ads_health`, `ads_catalog_event_source_get_health`, `ads_catalog_event_source_get_recommendations`, `ads_catalog_event_source_get_catalogs`, `ads_catalog_list_partner_integrations`, `ads_catalog_list_video_templates`, `ads_catalog_list_video_template_assets` |
| Experiments | `ads_experiment_check_eligibility`, `ads_experiment_lift_get_test` |
| Pixel | `ads_pixel_event_read`, `ads_pixel_parameter_read` |

- **Connection:** lazy. The server connects on the first tool listing, keeps one session, and
  forwards calls with the same `META_ACCESS_TOKEN`, which needs the `ads_mcp_management` scope.
  Headers and the token are never logged.
- **Settings:** `META_ADS_OFFICIAL_MCP=off` turns the bridge off. `META_ADS_OFFICIAL_MCP_URL`
  replaces the endpoint; it must be `https` without credentials (`http` only for `localhost`,
  `127.0.0.1` or `[::1]`), or the server stops at startup. The `official` group in
  `META_ADS_TOOLSETS` also controls it; the URL is only checked when the bridge is on.
- **When Meta is unreachable:** the official tools disappear from the list and every local tool
  keeps working. The server retries in the background and sends `notifications/tools/list_changed`
  when the official tools come back: scoped to a `subscriptions/listen` stream for
  2026-07-28 clients, and as a plain notification for older protocols.
- **Errors:** calls return a structured error instead of Meta's text:
  - `OFFICIAL_TOOL_ERROR`: the official tool reported an error; only numeric codes and the error
    type are kept;
  - `OFFICIAL_MCP_ERROR`: the official server rejected the call (JSON-RPC code included);
  - `OFFICIAL_MCP_UNAVAILABLE`, `OFFICIAL_MCP_TIMEOUT`, `OFFICIAL_MCP_CANCELLED`;
  - `AUTH_REQUIRED`: no token, or the token was rejected.
  - `OFFICIAL_WRITES_DISABLED`: an official write was called while writes are off;
  - `OFFICIAL_MCP_OUTCOME_UNKNOWN`: the connection failed (or the call was cancelled) after a
    write was sent. Meta may or may not have applied it; read the current state and reconcile
    before trying again.
- **Writes:** off by default. `META_ADS_OFFICIAL_WRITES=on` (also `1`, `true` or `yes`; any
  other value except `off`, `0`, `false` or `no` stops the server at startup) adds 10 tools:

  | Kind | Tools |
  | --- | --- |
  | Additive (`destructiveHint=false`) | `ads_experiment_lift_create_test`, `ads_boost_ig_post`, `ads_pixel_event_create`, `ads_pixel_parameter_create`, `ads_catalog_create_video_template` |
  | Destructive (`destructiveHint=true`) | `ads_pixel_event_update`, `ads_pixel_event_delete`, `ads_pixel_parameter_update`, `ads_pixel_parameter_delete`, `ads_catalog_delete_video_template` |

  - **Confirmation:** like local writes, every call needs `apply_acknowledgement` set to
    `APPLY_LIVE_META_ADS_CHANGES`, and the three deletions also need `removal_acknowledgement`
    set to `CONFIRM_META_ADS_REMOVALS`, passed only after the operator approved that exact call.
    The bridge adds both to the listed input schema, checks them before any network access and
    strips them before forwarding, so Meta never receives them.
  - **Annotations:** the bridge replaces Meta's hints: writes are `readOnlyHint=false` and
    `idempotentHint=false`, with `destructiveHint` as in the table; reads are `readOnlyHint=true`.
  - **One-shot:** writes are never retried, not even on a fresh session. Reads still retry once
    after a dropped connection.
- **Never bridged:** `ads_log_ui_interaction`, `ads_get_ad_preview_screenshot`,
  `ads_creative_upload_local_image`, `ads_finalize_local_ad_image_upload`,
  `ads_delete_local_ad_image` and `offer_report` only work inside Meta's app; they are never
  listed or forwarded, whatever the settings.

## Media uploads

Set `META_MEDIA_ROOT` to an existing absolute directory you control. Pass tool paths relative to
that folder. Local file uploads stay disabled if this setting is absent; public `https_url`
uploads and cross-account image copies work without `META_MEDIA_ROOT`.

- JPEG/PNG images: local files up to 15 MiB (`kind: "local_file"`), cross-account copies
  (`kind: "existing_account_image"`), or public HTTPS URLs (`kind: "https_url"`). Because Meta's
  `POST /act_<id>/adimages` does not natively fetch external URLs, the server downloads the image
  in memory (never written to disk) with strict limits: HTTPS only (no downgrade redirects to HTTP),
  no embedded credentials, DNS/SSRF blocking for private, loopback, and link-local hosts, bounded
  timeouts, 15 MiB cap, and matching `image/jpeg` or `image/png` `Content-Type` plus magic bytes.
  Meta access tokens are never sent to the origin URL.
- MP4/MOV videos: local files up to 512 MiB (`kind: "local_file"`), or public HTTPS URLs
  (`kind: "https_url"`), which pass `file_url` natively to `POST /act_<id>/advideos` so Meta
  downloads the video directly without the server fetching it.
- Lead form documents: PDF/JPEG/PNG up to 20 MiB.
- Catalog feeds: UTF-8 CSV/TSV/XML/JSON up to 64 MiB.
- Playable archives: ZIP up to 5 MiB.

Use Page media uploads when an Instant Experience needs a photo or video ID. Account image hashes
are different assets. Page uploads remain unpublished.

## Messaging, call, and display-link creatives

`create_ad_creative` (image, video, and carousel kinds) supports conversation and call buttons:

- **Click to WhatsApp:** `call_to_action.button=WHATSAPP_MESSAGE` with
  `link_url=https://api.whatsapp.com/send`. The server sends `value.app_destination=WHATSAPP`.
- **Click to Instagram Direct:** `INSTAGRAM_MESSAGE` (`app_destination=INSTAGRAM_DIRECT`), link
  `https://www.instagram.com`.
- **Click to Messenger:** `MESSAGE_PAGE` (`app_destination=MESSENGER`, or `INSTAGRAM_DIRECT`), link
  `https://fb.com/messenger_doc/`. Other buttons may set `app_destination` explicitly.
- **Call:** `CALL_NOW` with `phone_number` in E.164 form (`+5511999999999`); it is sent as a
  `tel:` link while `link_url` stays the business page.
- **No button:** `NO_BUTTON`.

Pair the creative with an ad set whose `destination_type` matches: `WHATSAPP`, `MESSENGER`,
`INSTAGRAM_DIRECT`, one of the `MESSAGING_*` multi-destination values, or `PHONE_CALL`; use a
`page` promoted object. For click-to-WhatsApp, add `whatsapp_phone_number` (international digits,
optional leading `+`) when the Page has more than one WhatsApp number. Messaging and call buttons are not available on flexible-image or catalog
creatives. WhatsApp Business account administration fields stay out of scope.

`display_link` sets the link shown in the ad (`link_data.caption` for image and carousel,
`call_to_action.value.link_caption` for video). Use a host with an optional path, such as
`example.com/offer`, that reflects the real destination.

Video creatives need exactly one thumbnail: `thumbnail_url` (HTTPS) or `thumbnail_image_hash` (a
hash from `list_ad_images`).

## Existing posts, partnership, placement, and multi-media creatives

More `create_ad_creative` kinds (Graph v27):

- **`existing_post`:** a Page post (`object_story_id=<page>_<post>`). Optional `instagram_user_id`
  also runs it on Instagram, and an optional `call_to_action` (messaging buttons and `NO_BUTTON` need
  no link; `CALL_NOW` uses `phone_number`; other buttons need `link_url`). If the ad set mixes
  Facebook and Instagram messaging placements, Meta may ask for a multi-destination spec.
- **`instagram_media`:** an Instagram post, reel, or active story (`source_instagram_media_id`), with
  optional `page_id` (sent as `object_id`), `instagram_user_id`, the same `call_to_action` rules,
  and `partnership` for creator content: `sponsor_page_id`, `sponsor_instagram_user_id` and
  `identity_display` (`BOTH`, `FIRST_ONLY`, `AUTOMATIC`). Partnership needs `page_id`.
- **`partnership_ad_code`:** a partnership ad from the code a creator shares in Instagram:
  `page_id`, `ad_code` and `partnership`. The code is sent only as Meta's
  `branded_content.instagram_boost_post_access_token`; that exact key is the only credential-shaped
  key accepted, and only at its full path (also in `build_mutation_plan`: top-level
  `branded_content` for `ad_creative`, `creative.branded_content` for an inline `ad` creative;
  anywhere else, such as `object_story_spec.branded_content`, it is refused). Previews redact it.
  A Meta (`EAA...`) or Instagram (`IGAA`, `IGQV`, `IGQW`) access token is refused.
- **`placement_customized`:** Placement Asset Customization. `media` holds 2 to 10 images or 2 to 10
  videos; each asset lists its `placements` (`publisher_platforms` plus the positions of every
  selected platform), for example a 1:1 video for `feed`/`stream` and a 9:16 video for
  `story`/`reels`. At most one asset omits `placements` and covers every other placement. A placement
  can belong to only one asset. Buttons are type-only (no messaging or call buttons). Meta no longer
  supports this with existing posts through the API.
- **`multi_media`:** Meta's multi-media ads (`media_sourcing_spec`): 2 to 10 distinct images and
  videos, the first being the primary media. Each item can exclude placements per platform
  (`placement_customizations`) and set its own `destination_url`; global `primary_texts` and
  `headlines` (at least one of each; the first of each is also the primary media's text and
  headline) and `descriptions` are tested across them. Video thumbnails are sent with
  `thumbnail_source=custom`. A video first needs `call_to_action`.

Messaging buttons (`WHATSAPP_MESSAGE`, `MESSAGE_PAGE`, `INSTAGRAM_MESSAGE`, or any button with
`app_destination`) inside `link_data`/`video_data` send only `{"app_destination": ...}` as the
button value; the link stays in `link_data.link`. A video's `display_link` (sent as
`value.link_caption`) cannot go with a messaging button: the call is refused, so remove
`display_link` or use a non-messaging button.

Validate each of these kinds with `build_mutation_plan` (validate_only) before its first live use.

## Engagement and website audience sets

`ensure_audience_set` brings an ad account to a declared set of rule-based audiences and is safe to
repeat:

1. Call it without `apply_acknowledgement`. It lists the account's audiences, reads 30 days of
   pixel activity, and returns what it would create, what already exists, what it skips (missing
   asset, or a pixel event that never fired) and a `plan_token`.
2. After the operator approves, call it again with the same input plus `plan_token` and
   `apply_acknowledgement=APPLY_LIVE_META_ADS_CHANGES`. If the account changed meanwhile, it
   answers `PLAN_CHANGED`; preview again.

Each audience it creates carries `armavita:set=<set>;key=<key>` in its description, so later runs
skip it even after a rename. It never deletes. Presets: `funnel_core` (about 12 funnel audiences,
combining Instagram, Page and website sources) and `engagement_matrix` (every event for each
retention window). Retention limits: Instagram and Page engagement 730 days, website 180 days,
the Purchase event 730 days.

`audit_audiences` reports each audience's size and Meta status: too small to deliver (delivery
status 300), still populating (operation status 441, usable meanwhile), too small to seed a
lookalike (under 100 people), and groups that share the same rule.

## Local targeting and ad scheduling

`create_ad_set`, `update_ad_set` and `estimate_audience_size` accept these `geo_locations`, and
need at least one of them. Look up the keys with `search_geo_locations`.

- `countries`: up to 250 two-letter codes.
- `regions`: up to 200 `{key}`.
- `cities`: up to 250 `{key, radius, distance_unit}`. The radius is optional and goes with the
  unit: 10-50 `mile` or 17-80 `kilometer`.
- `zips`: up to 1,000 `{key}` such as `US:94304`.
- `custom_locations`: up to 200 `{latitude, longitude, radius, distance_unit}`, with a radius of
  0.63-50 miles or 1-80 km.

Meta rejects overlapping locations, such as a country together with one of its regions. A radius
on several locations can also fail (error subcode 1815946); one ad set per location avoids it.

`adset_schedule` sets ad scheduling (dayparting). Each window is
`{start_minute, end_minute, days, timezone_type}`:

- minutes fall on hour boundaries from 0 to 1440, with the end after the start;
- `days` runs from 0 (Sunday) to 6 (Saturday);
- `timezone_type` is `USER` (Meta's default) or `ADVERTISER`;
- windows must not overlap on the same day.

It needs a lifetime budget with `end_time`: the server refuses a daily budget and sends
`pacing_type=["day_parting"]`. On `update_ad_set`, an empty list turns scheduling off, which sends
`pacing_type=["standard"]` and `adset_schedule=[]`.

## Duplicating campaigns, ad sets and ads

`duplicate_ad_object` (`core`) copies one object 1 to 20 times. Meta's `/copies` edge makes one
copy per request, so the tool runs `clone_campaign`, `clone_ad_set` or `clone_ad` once per copy, in
order, with the same options:

```json
{
  "apply_acknowledgement": "APPLY_LIVE_META_ADS_CHANGES",
  "copies": 3,
  "source": {"object_type": "ad_set", "ad_account_id": "act_1", "ad_set_id": "123", "deep_copy": true}
}
```

`object_type` is `campaign`, `ad_set` or `ad`; the other `source` fields are those of the matching
clone tool (`deep_copy`, `status`, `rename`, `target_campaign_id`, `start_time`/`end_time`,
`target_ad_set_id`, `name_suffix`). Copies default to `PAUSED`. The first failure stops the run and
is never retried: the result lists the IDs already created, `failed_index` (zero-based) and the
error, and is flagged as an error. Check Ads Manager before repeating, since a repeat creates more
copies. Each copy is two Graph requests (identity check and copy) against the account's rate
limits, and a synchronous deep copy is limited by Meta to 3 child ads.

## Boosting an Instagram post

`boost_instagram_post` promotes an existing organic Instagram post in one call by creating a
campaign, an ad set, an ad creative (`source_instagram_media_id` + `instagram_user_id`, with
optional `object_id` from `page_id` and optional `call_to_action`), and an ad.

- **Objectives:** `OUTCOME_ENGAGEMENT` (`POST_ENGAGEMENT` / `ON_POST`), `OUTCOME_TRAFFIC`
  (`LINK_CLICKS` / `WEBSITE` when `call_to_action` is provided, or `VISIT_INSTAGRAM_PROFILE` /
  `INSTAGRAM_PROFILE` when omitted with `instagram_only=true`), and `OUTCOME_AWARENESS` (`REACH`).
- **Safe default:** every created delivery object defaults to `PAUSED`. Passing `status=ACTIVE`
  requires `apply_acknowledgement=APPLY_LIVE_META_ADS_CHANGES`.
- **Partial failures:** the four-step write is not atomic and never rolls back automatically. If a
  step fails mid-flow, the response includes the IDs already created, the failed step, the
  remaining `not_attempted` steps, and a sanitized error. Reconcile in Meta Ads Manager before
  retrying.

## Live smoke test

After a build or a Graph version change, run the read-only smoke test against your own account:

```sh
META_ACCESS_TOKEN=... cargo test --locked --test live_smoke -- --ignored --nocapture
```

It lists accounts, reads one account (or `META_SMOKE_AD_ACCOUNT_ID`), its campaigns and 7-day
account insights. It never writes and prints only the tool names that passed.

## A few Meta limits

- Instant Form content cannot be edited after creation. Create a replacement form, or archive the old one.
- Lead webhooks need an existing app callback; this local server does not host a public webhook.
- Threads placements require Instagram Feed alongside them. Keep captions within 1,000 characters
  and source images at least 500 pixels wide.
- Threads reply tools support direct text replies and hide/unhide on eligible ads. They require the
  Threads media ID; nested replies and reply deletion are not available through this ad API.
- Edit Instant Experiences before publishing. To retire a published experience, hide it.
- Saved audiences are available for lookup; creation and editing are not exposed by the current API.

Keep write approvals enabled and read the [security guidance](../SECURITY.md) before changing live ads.
