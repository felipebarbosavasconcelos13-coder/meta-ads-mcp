// Copyright (C) 2025 ArmaVita LLC
// SPDX-License-Identifier: AGPL-3.0-only

#[cfg(test)]
use std::collections::HashMap;
use std::{
    io::SeekFrom,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use reqwest::{
    StatusCode, Url,
    header::{ACCEPT, CONTENT_TYPE, LOCATION},
    redirect::Policy,
};
use rmcp::{
    Json,
    handler::server::wrapper::Parameters,
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::{
    error::{GraphError, PublicError, ToolResponse},
    graph::GraphClient,
    graph_tools::{self, GraphData},
    meta_ids::{
        ad_account as normalize_account_id, ad_account_digits, numeric_value as value_numeric_id,
    },
    mutation_result::{ambiguous_mutation_result, mutation_error_without_blind_retry},
    server::MetaAdsServer,
};

const MAX_HASH_CHARS: usize = 128;
const MAX_RELATIVE_PATH_CHARS: usize = 1_024;
const MAX_RELATIVE_PATH_BYTES: usize = 4 * 1_024;
const MAX_SOURCE_URL_CHARS: usize = 8_192;
const MAX_NAME_CHARS: usize = 255;
const MAX_DESCRIPTION_CHARS: usize = 5_000;
const MAX_LOCAL_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const MAX_REMOTE_IMAGE_BYTES: usize = MAX_LOCAL_IMAGE_BYTES as usize;
const MAX_LOCAL_VIDEO_BYTES: u64 = 512 * 1024 * 1024;
const MEDIA_HEADER_BYTES: usize = 16;
const REMOTE_DNS_TIMEOUT: Duration = Duration::from_secs(5);
const REMOTE_IMAGE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REMOTE_IMAGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const TOTAL_REMOTE_IMAGE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REMOTE_IMAGE_REDIRECTS: usize = 3;
const INITIAL_REMOTE_IMAGE_CAPACITY_CAP: usize = 256 * 1024;
const REMOTE_IMAGE_ACCEPT: &str = "image/jpeg,image/png";
const REMOTE_IMAGE_USER_AGENT: &str = concat!("armavita-meta-ads-mcp/", env!("CARGO_PKG_VERSION"));

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UploadPageAdMediaInput {
    pub page_id: String,
    pub media_kind: PageAdMediaKind,
    pub source: PageAdMediaSource,
    /// Photo caption or video description; does not publish a Page feed post.
    #[schemars(length(min = 1, max = 2048))]
    pub text: Option<String>,
    /// Videos only.
    #[schemars(length(min = 1, max = 255))]
    pub title: Option<String>,
    /// Photos only.
    #[schemars(length(min = 1, max = 2048))]
    pub alt_text: Option<String>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PageAdMediaKind {
    Photo,
    Video,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PageAdMediaSource {
    /// JPEG/PNG up to 15 MiB, or MP4/MOV up to 512 MiB, under META_MEDIA_ROOT.
    LocalFile {
        #[schemars(length(min = 1, max = 1024))]
        relative_path: String,
    },
    /// Meta downloads this credential-free public HTTPS URL.
    HttpsUrl {
        #[schemars(length(min = 1, max = 8192))]
        url: String,
    },
}

fn page_media_request(
    input: &UploadPageAdMediaInput,
) -> Result<(String, Vec<(String, String)>), PublicError> {
    let page = graph_tools::id(&input.page_id, "page_id")?;
    let mut params = vec![("published".into(), "false".into())];
    let (edge, url_key, text_key) = match input.media_kind {
        PageAdMediaKind::Photo => {
            if input.title.is_some() {
                return Err(PublicError::invalid_input(
                    "title applies only to videos",
                    "Use text for a photo caption",
                ));
            }
            ("photos", "url", "caption")
        }
        PageAdMediaKind::Video => {
            if input.alt_text.is_some() {
                return Err(PublicError::invalid_input(
                    "alt_text applies only to photos",
                    "Use text for a video description",
                ));
            }
            ("videos", "file_url", "description")
        }
    };
    for (key, value, limit) in [
        (text_key, &input.text, 2048),
        ("title", &input.title, 255),
        ("alt_text_custom", &input.alt_text, 2048),
    ] {
        if let Some(value) = value {
            params.push((key.into(), graph_tools::text(value, key, limit)?));
        }
    }
    if let PageAdMediaSource::HttpsUrl { url } = &input.source {
        params.push((url_key.into(), normalize_remote_video_url(url)?));
    }
    Ok((format!("{page}/{edge}"), params))
}

#[tool_router(router = page_media_router, vis = "pub(crate)")]
impl MetaAdsServer {
    #[tool(
        name = "upload_page_ad_media",
        description = "Upload unpublished Page photos or videos for ads and Instant Experiences. Returns Page media IDs, unlike account image hashes. Requires Page post permissions; local files stay within META_MEDIA_ROOT.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn upload_page_ad_media(
        &self,
        Parameters(input): Parameters<UploadPageAdMediaInput>,
    ) -> Result<Json<ToolResponse<GraphData>>, Json<ToolResponse<GraphData>>> {
        let (endpoint, params) = match page_media_request(&input) {
            Ok(request) => request,
            Err(error) => return ToolResponse::<GraphData>::error(error).into_mcp_result(),
        };
        let local = if let PageAdMediaSource::LocalFile { relative_path } = &input.source {
            let (kind, limit) = match input.media_kind {
                PageAdMediaKind::Photo => (LocalMediaKind::Image, MAX_LOCAL_IMAGE_BYTES),
                PageAdMediaKind::Video => (LocalMediaKind::Video, MAX_LOCAL_VIDEO_BYTES),
            };
            match open_local_media(self.media_root.as_deref(), relative_path, kind, limit).await {
                Ok(file) => Some(file),
                Err(error) => return ToolResponse::<GraphData>::error(error).into_mcp_result(),
            }
        } else {
            None
        };
        let graph = match self.graph.for_page(&input.page_id).await {
            Ok(graph) => graph,
            Err(error) => return ToolResponse::<GraphData>::error(error).into_mcp_result(),
        };
        let response = if let Some(file) = local {
            graph_tools::response(
                graph
                    .post_multipart_file_json(
                        &endpoint,
                        "source",
                        file.file,
                        file.size,
                        file.file_name.into(),
                        file.mime_type,
                        params,
                    )
                    .await
                    .map_err(|error| {
                        mutation_error_without_blind_retry(
                            error,
                            "Read Page photos or videos before uploading again",
                        )
                    })
                    .and_then(graph_tools::normalize_write),
            )
        } else {
            graph_tools::write(&graph, &endpoint, params).await
        };
        response.into_mcp_result()
    }
}

/// Add one image to an ad account. Local files are relative to the configured
/// `META_MEDIA_ROOT`; public HTTPS URLs are fetched in memory without writing to
/// disk; cross-account copies require access to both accounts.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UploadAdImageAssetInput {
    /// Destination Meta ad-account ID, with or without `act_`.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    /// Exactly one source: a local file, a public HTTPS URL, or an existing account image.
    pub source: AdImageAssetSource,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdImageAssetSource {
    /// Stream a JPEG or PNG below 15 MiB from `META_MEDIA_ROOT`.
    LocalFile {
        /// Relative path below `META_MEDIA_ROOT`; absolute paths and traversal are rejected.
        #[schemars(length(min = 1, max = 1_024))]
        relative_path: String,
    },
    /// Download a JPEG or PNG up to 15 MiB from a public HTTPS URL in memory without writing to disk.
    HttpsUrl {
        /// Credential-free public HTTPS URL. Query parameters are allowed for signed CDN URLs.
        #[schemars(length(min = 1, max = 8_192), url)]
        url: String,
    },
    /// Copy an existing ad image without downloading or re-encoding it.
    ExistingAccountImage {
        /// Source ad-account ID, with or without `act_`.
        #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
        source_ad_account_id: String,
        /// Image hash returned by `list_ad_images` on the source account.
        #[schemars(length(min = 1, max = 128), regex(pattern = "^[A-Za-z0-9_-]{1,128}$"))]
        image_hash: String,
    },
}

/// Add one video to an ad account. Use a local MP4/MOV below 512 MiB or let
/// Meta fetch a larger video from a credential-free HTTPS URL.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UploadAdVideoAssetInput {
    /// Destination Meta ad-account ID, with or without `act_`.
    #[schemars(length(min = 1, max = 68), regex(pattern = "^(act_)?[0-9]{1,64}$"))]
    pub ad_account_id: String,
    pub source: AdVideoAssetSource,
    /// Optional internal video name, up to 255 characters.
    #[schemars(length(min = 1, max = 255))]
    pub name: Option<String>,
    /// Optional video title, up to 255 characters.
    #[schemars(length(min = 1, max = 255))]
    pub title: Option<String>,
    /// Optional video description, up to 5,000 characters.
    #[schemars(length(min = 1, max = 5_000))]
    pub description: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdVideoAssetSource {
    /// Stream an MP4 or MOV below 512 MiB from `META_MEDIA_ROOT`.
    LocalFile {
        /// Relative path below `META_MEDIA_ROOT`; absolute paths and traversal are rejected.
        #[schemars(length(min = 1, max = 1_024))]
        relative_path: String,
    },
    /// Ask Meta to fetch a video from a public HTTPS URL.
    HttpsUrl {
        /// Credential-free HTTPS URL. Query parameters are allowed for signed CDN URLs.
        #[schemars(length(min = 1, max = 8_192), url)]
        url: String,
    },
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UploadedAdImageAsset {
    pub ad_image_hash: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UploadedAdVideoAsset {
    pub ad_video_id: String,
}

#[derive(Debug, PartialEq, Eq)]
struct MutationRequest {
    endpoint: String,
    form: Vec<(String, String)>,
}

pub(crate) struct OpenedMedia {
    pub file: tokio::fs::File,
    pub size: u64,
    pub file_name: &'static str,
    pub mime_type: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) enum LocalMediaKind {
    Image,
    Video,
    LeadDocument,
    CatalogFeed(CatalogFeedFormat),
    PlayableArchive,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CatalogFeedFormat {
    Csv,
    Tsv,
    Xml,
    Json,
}

#[derive(Clone, Copy)]
struct DetectedMedia {
    file_name: &'static str,
    mime_type: &'static str,
}

#[derive(Serialize)]
struct CopyImageFrom<'a> {
    source_account_id: &'a str,
    hash: &'a str,
}

pub(crate) async fn upload_ad_image_asset(
    graph: &GraphClient,
    media_root: Option<&Path>,
    input: UploadAdImageAssetInput,
) -> ToolResponse<UploadedAdImageAsset> {
    upload_ad_image_asset_with_remote_config(
        graph,
        media_root,
        input,
        &RemoteImageConfig::production(),
    )
    .await
}

async fn upload_ad_image_asset_with_remote_config(
    graph: &GraphClient,
    media_root: Option<&Path>,
    input: UploadAdImageAssetInput,
    remote_config: &RemoteImageConfig,
) -> ToolResponse<UploadedAdImageAsset> {
    let destination = match normalize_account_id(&input.ad_account_id) {
        Some(account_id) => account_id,
        None => {
            return ToolResponse::error(PublicError::invalid_input(
                "ad_account_id must be a numeric Meta ad-account ID",
                "Use an ID such as `act_123456789` or `123456789`",
            ));
        }
    };
    let endpoint = format!("{destination}/adimages");

    let payload = match input.source {
        AdImageAssetSource::LocalFile { relative_path } => {
            let media = match open_local_media(
                media_root,
                &relative_path,
                LocalMediaKind::Image,
                MAX_LOCAL_IMAGE_BYTES,
            )
            .await
            {
                Ok(media) => media,
                Err(error) => return ToolResponse::error(error),
            };
            match graph
                .post_multipart_file_json(
                    &endpoint,
                    "filename",
                    media.file,
                    media.size,
                    media.file_name.to_owned(),
                    media.mime_type,
                    Vec::new(),
                )
                .await
            {
                Ok(payload) => payload,
                Err(error) => {
                    return ToolResponse::error(mutation_error_without_blind_retry(
                        error,
                        "List ad images before uploading the file again",
                    ));
                }
            }
        }
        AdImageAssetSource::HttpsUrl { url } => {
            let image = match download_remote_image(&url, remote_config).await {
                Ok(image) => image,
                Err(error) => return ToolResponse::error(error),
            };
            match graph
                .post_multipart_bytes_json(
                    &endpoint,
                    "filename",
                    image.bytes,
                    image.file_name.to_owned(),
                    image.mime_type,
                    Vec::new(),
                )
                .await
            {
                Ok(payload) => payload,
                Err(error) => {
                    return ToolResponse::error(mutation_error_without_blind_retry(
                        error,
                        "List ad images before uploading the image again",
                    ));
                }
            }
        }
        AdImageAssetSource::ExistingAccountImage {
            source_ad_account_id,
            image_hash,
        } => {
            let request =
                match build_image_copy_request(&destination, &source_ad_account_id, &image_hash) {
                    Ok(request) => request,
                    Err(error) => return ToolResponse::error(error),
                };
            match graph.post_form_json(&request.endpoint, &request.form).await {
                Ok(payload) => payload,
                Err(error) => {
                    return ToolResponse::error(mutation_error_without_blind_retry(
                        error,
                        "List destination-account ad images before copying again",
                    ));
                }
            }
        }
    };

    match uploaded_image_hash(&payload) {
        Some(ad_image_hash) => ToolResponse::success(UploadedAdImageAsset { ad_image_hash }),
        None => ToolResponse::error(ambiguous_upload_result(
            "Meta did not return exactly one uploaded image hash",
            "List ad images before attempting another upload",
        )),
    }
}

pub(crate) async fn upload_ad_video_asset(
    graph: &GraphClient,
    media_root: Option<&Path>,
    input: UploadAdVideoAssetInput,
) -> ToolResponse<UploadedAdVideoAsset> {
    let destination = match normalize_account_id(&input.ad_account_id) {
        Some(account_id) => account_id,
        None => {
            return ToolResponse::error(PublicError::invalid_input(
                "ad_account_id must be a numeric Meta ad-account ID",
                "Use an ID such as `act_123456789` or `123456789`",
            ));
        }
    };
    let metadata = match video_metadata_form(input.name, input.title, input.description) {
        Ok(metadata) => metadata,
        Err(error) => return ToolResponse::error(error),
    };
    let endpoint = format!("{destination}/advideos");

    let payload = match input.source {
        AdVideoAssetSource::LocalFile { relative_path } => {
            let media = match open_local_media(
                media_root,
                &relative_path,
                LocalMediaKind::Video,
                MAX_LOCAL_VIDEO_BYTES,
            )
            .await
            {
                Ok(media) => media,
                Err(error) => return ToolResponse::error(error),
            };
            match graph
                .post_multipart_file_json(
                    &endpoint,
                    "source",
                    media.file,
                    media.size,
                    media.file_name.to_owned(),
                    media.mime_type,
                    metadata,
                )
                .await
            {
                Ok(payload) => payload,
                Err(error) => {
                    return ToolResponse::error(mutation_error_without_blind_retry(
                        error,
                        "List ad videos before uploading the file again",
                    ));
                }
            }
        }
        AdVideoAssetSource::HttpsUrl { url } => {
            let request = match build_video_url_request(&endpoint, &url, metadata) {
                Ok(request) => request,
                Err(error) => return ToolResponse::error(error),
            };
            match graph.post_form_json(&request.endpoint, &request.form).await {
                Ok(payload) => payload,
                Err(error) => return ToolResponse::error(remote_video_error(error)),
            }
        }
    };

    match uploaded_video_id(&payload) {
        Some(ad_video_id) => ToolResponse::success(UploadedAdVideoAsset { ad_video_id }),
        None => ToolResponse::error(ambiguous_upload_result(
            "Meta did not return the uploaded video ID",
            "List ad videos before attempting another upload",
        )),
    }
}

fn build_image_copy_request(
    destination: &str,
    source_raw: &str,
    hash_raw: &str,
) -> Result<MutationRequest, PublicError> {
    let source = normalize_account_digits(source_raw).ok_or_else(|| {
        PublicError::invalid_input(
            "source_ad_account_id must be a numeric Meta ad-account ID",
            "Use the account ID returned by list_ad_accounts",
        )
    })?;
    let hash = normalize_image_hash(hash_raw).ok_or_else(|| {
        PublicError::invalid_input(
            "image_hash is invalid",
            "Use a hash returned by list_ad_images on the source account",
        )
    })?;
    let copy_from = serde_json::to_string(&CopyImageFrom {
        source_account_id: &source,
        hash: &hash,
    })
    .map_err(|_| PublicError::invalid_upstream("Could not encode the image-copy request"))?;

    Ok(MutationRequest {
        endpoint: format!("{destination}/adimages"),
        form: vec![("copy_from".to_owned(), copy_from)],
    })
}

fn build_video_url_request(
    endpoint: &str,
    raw_url: &str,
    mut metadata: Vec<(String, String)>,
) -> Result<MutationRequest, PublicError> {
    let url = normalize_remote_video_url(raw_url)?;
    metadata.insert(0, ("file_url".to_owned(), url));
    Ok(MutationRequest {
        endpoint: endpoint.to_owned(),
        form: metadata,
    })
}

fn video_metadata_form(
    name: Option<String>,
    title: Option<String>,
    description: Option<String>,
) -> Result<Vec<(String, String)>, PublicError> {
    let mut form = Vec::with_capacity(3);
    push_optional_text(&mut form, "name", name, MAX_NAME_CHARS)?;
    push_optional_text(&mut form, "title", title, MAX_NAME_CHARS)?;
    push_optional_text(&mut form, "description", description, MAX_DESCRIPTION_CHARS)?;
    Ok(form)
}

fn push_optional_text(
    form: &mut Vec<(String, String)>,
    field: &'static str,
    value: Option<String>,
    max_chars: usize,
) -> Result<(), PublicError> {
    let Some(value) = value else {
        return Ok(());
    };
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max_chars {
        return Err(PublicError::invalid_input(
            format!("{field} must contain 1 through {max_chars} characters"),
            format!("Shorten {field} or omit it"),
        ));
    }
    form.push((field.to_owned(), value.to_owned()));
    Ok(())
}

pub(crate) async fn open_local_media(
    media_root: Option<&Path>,
    relative_path: &str,
    kind: LocalMediaKind,
    max_bytes: u64,
) -> Result<OpenedMedia, PublicError> {
    let root = media_root.ok_or_else(|| PublicError {
        code: "MEDIA_ROOT_REQUIRED".to_owned(),
        message: "Local media uploads are not configured".to_owned(),
        retryable: false,
        action: Some("Set META_MEDIA_ROOT to the one directory allowed for uploads".to_owned()),
        details: Default::default(),
    })?;
    if !root.is_absolute() {
        return Err(PublicError::invalid_input(
            "The configured media root is invalid",
            "Set META_MEDIA_ROOT to an existing absolute directory",
        ));
    }
    let relative = validate_relative_path(relative_path)?;
    let canonical = tokio::fs::canonicalize(root.join(relative))
        .await
        .map_err(|_| unreadable_local_file())?;
    if !canonical.starts_with(root) {
        return Err(PublicError::invalid_input(
            "relative_path resolves outside META_MEDIA_ROOT",
            "Choose a file contained by the configured media root",
        ));
    }

    // Reject FIFOs and devices before opening: a FIFO read can block forever.
    // The post-open check below still validates the object actually opened.
    let metadata = tokio::fs::metadata(&canonical)
        .await
        .map_err(|_| unreadable_local_file())?;
    if !metadata.is_file() {
        return Err(PublicError::invalid_input(
            "relative_path is not a regular file",
            "Choose one regular image or video file",
        ));
    }
    let mut file = tokio::fs::File::open(&canonical)
        .await
        .map_err(|_| unreadable_local_file())?;
    let metadata = file.metadata().await.map_err(|_| unreadable_local_file())?;
    if !metadata.is_file() {
        return Err(PublicError::invalid_input(
            "relative_path is not a regular file",
            "Choose one regular image or video file",
        ));
    }
    let size = metadata.len();
    if size == 0 || size > max_bytes {
        return Err(PublicError::invalid_input(
            format!(
                "Local {} must contain 1 byte through {} MiB",
                media_label(kind),
                max_bytes / (1024 * 1024)
            ),
            larger_media_action(kind),
        ));
    }

    let mut header = [0_u8; MEDIA_HEADER_BYTES];
    let mut read = 0_usize;
    while read < header.len() {
        let count = file
            .read(&mut header[read..])
            .await
            .map_err(|_| unreadable_local_file())?;
        if count == 0 {
            break;
        }
        read += count;
    }
    let detected = detect_media(kind, &header[..read]).ok_or_else(|| {
        PublicError::invalid_input(
            format!(
                "Local {} has an unsupported file signature",
                media_label(kind)
            ),
            supported_media_action(kind),
        )
    })?;
    file.seek(SeekFrom::Start(0))
        .await
        .map_err(|_| unreadable_local_file())?;

    Ok(OpenedMedia {
        file,
        size,
        file_name: detected.file_name,
        mime_type: detected.mime_type,
    })
}

fn validate_relative_path(raw: &str) -> Result<PathBuf, PublicError> {
    if raw.is_empty()
        || raw.chars().count() > MAX_RELATIVE_PATH_CHARS
        || raw.len() > MAX_RELATIVE_PATH_BYTES
    {
        return Err(PublicError::invalid_input(
            "relative_path must contain 1 through 1,024 characters",
            "Use a short path relative to META_MEDIA_ROOT",
        ));
    }
    let path = Path::new(raw);
    if path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(PublicError::invalid_input(
            "relative_path must not be absolute or contain traversal",
            "Use a path such as `campaign/image.jpg` below META_MEDIA_ROOT",
        ));
    }
    Ok(path.to_owned())
}

fn detect_media(kind: LocalMediaKind, header: &[u8]) -> Option<DetectedMedia> {
    match kind {
        LocalMediaKind::Image => detect_image(header),
        LocalMediaKind::Video => detect_video(header),
        LocalMediaKind::LeadDocument => {
            if header.starts_with(b"%PDF-") {
                Some(DetectedMedia {
                    file_name: "document.pdf",
                    mime_type: "application/pdf",
                })
            } else {
                detect_image(header)
            }
        }
        LocalMediaKind::CatalogFeed(format) => {
            let valid_text = !header
                .iter()
                .any(|byte| byte.is_ascii_control() && !matches!(byte, b'\t' | b'\r' | b'\n'))
                && std::str::from_utf8(header)
                    .err()
                    .is_none_or(|error| error.error_len().is_none());
            let prefix = String::from_utf8_lossy(header);
            let prefix = prefix.trim_start_matches('\u{feff}').trim_start();
            let valid_start = match format {
                CatalogFeedFormat::Xml => prefix.starts_with('<'),
                CatalogFeedFormat::Json => prefix.starts_with(['{', '[']),
                _ => true,
            };
            if !valid_text || !valid_start {
                return None;
            }
            let (file_name, mime_type) = match format {
                CatalogFeedFormat::Csv => ("feed.csv", "text/csv"),
                CatalogFeedFormat::Tsv => ("feed.tsv", "text/tab-separated-values"),
                CatalogFeedFormat::Xml => ("feed.xml", "application/xml"),
                CatalogFeedFormat::Json => ("feed.json", "application/json"),
            };
            Some(DetectedMedia {
                file_name,
                mime_type,
            })
        }
        LocalMediaKind::PlayableArchive => {
            header.starts_with(b"PK\x03\x04").then_some(DetectedMedia {
                file_name: "playable.zip",
                mime_type: "application/zip",
            })
        }
    }
}

fn detect_image(header: &[u8]) -> Option<DetectedMedia> {
    if header.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(DetectedMedia {
            file_name: "upload.jpg",
            mime_type: "image/jpeg",
        });
    }
    if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(DetectedMedia {
            file_name: "upload.png",
            mime_type: "image/png",
        });
    }
    None
}

fn detect_video(header: &[u8]) -> Option<DetectedMedia> {
    (header.len() >= 12 && &header[4..8] == b"ftyp").then(|| {
        let quicktime = &header[8..12] == b"qt  ";
        DetectedMedia {
            file_name: if quicktime {
                "upload.mov"
            } else {
                "upload.mp4"
            },
            mime_type: if quicktime {
                "video/quicktime"
            } else {
                "video/mp4"
            },
        }
    })
}

struct DownloadedImage {
    bytes: Vec<u8>,
    file_name: &'static str,
    mime_type: &'static str,
}

struct RemoteImageConfig {
    max_bytes: usize,
    dns_timeout: Duration,
    connect_timeout: Duration,
    request_timeout: Duration,
    total_timeout: Duration,
    #[cfg(test)]
    test_dns: Option<HashMap<String, Vec<SocketAddr>>>,
    #[cfg(test)]
    test_local_origins: HashMap<String, SocketAddr>,
}

impl RemoteImageConfig {
    fn production() -> Self {
        Self {
            max_bytes: MAX_REMOTE_IMAGE_BYTES,
            dns_timeout: REMOTE_DNS_TIMEOUT,
            connect_timeout: REMOTE_IMAGE_CONNECT_TIMEOUT,
            request_timeout: REMOTE_IMAGE_REQUEST_TIMEOUT,
            total_timeout: TOTAL_REMOTE_IMAGE_TIMEOUT,
            #[cfg(test)]
            test_dns: None,
            #[cfg(test)]
            test_local_origins: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RemoteImageError {
    UnsafeSource,
    Timeout,
    Network,
    HttpStatus,
    TooManyRedirects,
    InvalidRedirect,
    TooLarge,
    UnsupportedMedia,
}

async fn download_remote_image(
    raw_url: &str,
    config: &RemoteImageConfig,
) -> Result<DownloadedImage, PublicError> {
    let initial_url = parse_remote_media_url(raw_url)?;
    match tokio::time::timeout(
        config.total_timeout,
        fetch_remote_image(initial_url, config),
    )
    .await
    {
        Ok(Ok(image)) => Ok(image),
        Ok(Err(error)) => Err(remote_image_public_error(error)),
        Err(_) => Err(remote_image_public_error(RemoteImageError::Timeout)),
    }
}

async fn fetch_remote_image(
    mut current_url: Url,
    config: &RemoteImageConfig,
) -> Result<DownloadedImage, RemoteImageError> {
    for redirect_count in 0..=MAX_REMOTE_IMAGE_REDIRECTS {
        let host = current_url
            .host_str()
            .ok_or(RemoteImageError::UnsafeSource)?
            .to_owned();
        let addrs = resolve_public_addrs(&host, config).await?;
        let mut response = send_remote_image_request(&current_url, &host, &addrs, config).await?;
        let status = response.status();

        if is_redirect_status(status) {
            if redirect_count == MAX_REMOTE_IMAGE_REDIRECTS {
                return Err(RemoteImageError::TooManyRedirects);
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.chars().count() <= MAX_SOURCE_URL_CHARS)
                .ok_or(RemoteImageError::InvalidRedirect)?;
            let next_url = current_url
                .join(location)
                .map_err(|_| RemoteImageError::InvalidRedirect)?;
            if !is_safe_parsed_remote_url(&next_url) {
                return Err(RemoteImageError::UnsafeSource);
            }
            current_url = next_url;
            continue;
        }

        if !status.is_success() {
            return Err(RemoteImageError::HttpStatus);
        }

        let declared_mime = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_remote_image_mime)
            .ok_or(RemoteImageError::UnsupportedMedia)?;

        if let Some(length) = response.content_length() {
            if length == 0 {
                return Err(RemoteImageError::UnsupportedMedia);
            }
            if length > config.max_bytes as u64 {
                return Err(RemoteImageError::TooLarge);
            }
        }

        let initial_capacity = response
            .content_length()
            .and_then(|length| usize::try_from(length).ok())
            .map_or(0, |length| {
                length
                    .min(config.max_bytes)
                    .min(INITIAL_REMOTE_IMAGE_CAPACITY_CAP)
            });
        let mut bytes = Vec::with_capacity(initial_capacity);
        let required_magic = required_image_magic_len(declared_mime);
        let mut magic_checked = false;

        while let Some(chunk) = response.chunk().await.map_err(|error| {
            if error.is_timeout() {
                RemoteImageError::Timeout
            } else {
                RemoteImageError::Network
            }
        })? {
            if bytes
                .len()
                .checked_add(chunk.len())
                .is_none_or(|next| next > config.max_bytes)
            {
                return Err(RemoteImageError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
            if !magic_checked && bytes.len() >= required_magic {
                if !detect_image(&bytes).is_some_and(|detected| detected.mime_type == declared_mime)
                {
                    return Err(RemoteImageError::UnsupportedMedia);
                }
                magic_checked = true;
            }
        }

        if bytes.is_empty() {
            return Err(RemoteImageError::UnsupportedMedia);
        }
        let detected = detect_image(&bytes)
            .filter(|detected| detected.mime_type == declared_mime)
            .ok_or(RemoteImageError::UnsupportedMedia)?;

        return Ok(DownloadedImage {
            bytes,
            file_name: detected.file_name,
            mime_type: detected.mime_type,
        });
    }

    Err(RemoteImageError::TooManyRedirects)
}

async fn resolve_public_addrs(
    host: &str,
    config: &RemoteImageConfig,
) -> Result<Vec<SocketAddr>, RemoteImageError> {
    #[cfg(test)]
    let resolved: Vec<SocketAddr> = if let Some(dns) = &config.test_dns {
        dns.get(&host.to_ascii_lowercase())
            .cloned()
            .ok_or(RemoteImageError::Network)?
    } else {
        tokio::time::timeout(config.dns_timeout, tokio::net::lookup_host((host, 443)))
            .await
            .map_err(|_| RemoteImageError::Timeout)?
            .map_err(|_| RemoteImageError::Network)?
            .collect()
    };

    #[cfg(not(test))]
    let resolved: Vec<SocketAddr> =
        tokio::time::timeout(config.dns_timeout, tokio::net::lookup_host((host, 443)))
            .await
            .map_err(|_| RemoteImageError::Timeout)?
            .map_err(|_| RemoteImageError::Network)?
            .collect();

    if resolved.is_empty() {
        return Err(RemoteImageError::Network);
    }
    if resolved.iter().any(|addr| !is_public_ip(addr.ip())) {
        return Err(RemoteImageError::UnsafeSource);
    }
    Ok(resolved)
}

async fn send_remote_image_request(
    url: &Url,
    host: &str,
    validated_addrs: &[SocketAddr],
    config: &RemoteImageConfig,
) -> Result<reqwest::Response, RemoteImageError> {
    #[cfg(test)]
    if let Some(local_addr) = config.test_local_origins.get(&host.to_ascii_lowercase()) {
        let mut local_url = url.clone();
        local_url
            .set_scheme("http")
            .map_err(|_| RemoteImageError::Network)?;
        local_url
            .set_ip_host(local_addr.ip())
            .map_err(|_| RemoteImageError::Network)?;
        local_url
            .set_port(Some(local_addr.port()))
            .map_err(|_| RemoteImageError::Network)?;
        let client = reqwest::Client::builder()
            .user_agent(REMOTE_IMAGE_USER_AGENT)
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| RemoteImageError::Network)?;
        return client
            .get(local_url)
            .header(ACCEPT, REMOTE_IMAGE_ACCEPT)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    RemoteImageError::Timeout
                } else {
                    RemoteImageError::Network
                }
            });
    }

    // Build an uncredentialed, single-use client pinned to the validated public IPs
    // so neither DNS rebinding nor redirects can reach private addresses or leak Meta tokens.
    let client = reqwest::Client::builder()
        .user_agent(REMOTE_IMAGE_USER_AGENT)
        .connect_timeout(config.connect_timeout)
        .timeout(config.request_timeout)
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .https_only(true)
        // A proxy would resolve the host itself and bypass the pinned public IPs.
        .no_proxy()
        .resolve_to_addrs(host, validated_addrs)
        .build()
        .map_err(|_| RemoteImageError::Network)?;

    client
        .get(url.clone())
        .header(ACCEPT, REMOTE_IMAGE_ACCEPT)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                RemoteImageError::Timeout
            } else {
                RemoteImageError::Network
            }
        })
}

fn is_redirect_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

fn parse_remote_image_mime(raw: &str) -> Option<&'static str> {
    let mime = raw.split(';').next()?.trim();
    if mime.eq_ignore_ascii_case("image/jpeg") || mime.eq_ignore_ascii_case("image/jpg") {
        Some("image/jpeg")
    } else if mime.eq_ignore_ascii_case("image/png") {
        Some("image/png")
    } else {
        None
    }
}

fn required_image_magic_len(mime_type: &str) -> usize {
    match mime_type {
        "image/png" => 8,
        _ => 3,
    }
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_ipv4(ip),
        IpAddr::V6(ip) => is_public_ipv6(ip),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 192 && b == 88 && c == 99)
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 224)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(ipv4) = ip.to_ipv4() {
        return is_public_ipv4(ipv4);
    }
    let segments = ip.segments();
    // 6to4 (2002::/16) embeds an IPv4 address in segments 1 and 2.
    if segments[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (segments[1] >> 8) as u8,
            (segments[1] & 0xff) as u8,
            (segments[2] >> 8) as u8,
            (segments[2] & 0xff) as u8,
        );
        if !is_public_ipv4(embedded) {
            return false;
        }
    }
    // NAT64 well-known prefix (64:ff9b::/96) and local-use (64:ff9b:1::/48).
    if segments[0] == 0x0064 && segments[1] == 0xff9b {
        if segments[2] == 0x0001 {
            return false;
        }
        if segments[2] == 0 && segments[3] == 0 && segments[4] == 0 && segments[5] == 0 {
            let embedded = Ipv4Addr::new(
                (segments[6] >> 8) as u8,
                (segments[6] & 0xff) as u8,
                (segments[7] >> 8) as u8,
                (segments[7] & 0xff) as u8,
            );
            return is_public_ipv4(embedded);
        }
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (segments[0] == 0x0100 && segments[1] == 0 && segments[2] == 0 && segments[3] == 0)
        || (segments[0] == 0x2001 && segments[1] == 0x0000)
        || (segments[0] == 0x2001 && segments[1] == 0x0002 && segments[2] == 0)
        || (segments[0] == 0x2001 && (segments[1] & 0xfff0) == 0x0010)
        || (segments[0] == 0x2001 && (segments[1] & 0xfff0) == 0x0020)
        || (segments[0] == 0x2001 && segments[1] == 0x0db8)
        || (segments[0] == 0x3fff && (segments[1] & 0xf000) == 0x0000)
        || (segments[0] & 0xfe00) == 0xfc00
        || (segments[0] & 0xffc0) == 0xfe80
        || (segments[0] & 0xffc0) == 0xfec0)
}

fn is_safe_parsed_remote_url(url: &Url) -> bool {
    let Some(domain) = url.domain() else {
        return false;
    };
    let normalized_domain = domain.trim_end_matches('.');
    url.as_str().chars().count() <= MAX_SOURCE_URL_CHARS
        && url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && !crate::bounded_json::credential_value(url.as_str())
        && url.fragment().is_none()
        && url.port().is_none_or(|port| port == 443)
        && !normalized_domain.is_empty()
        && normalized_domain.contains('.')
        && !is_private_hostname(normalized_domain)
}

fn is_private_hostname(domain: &str) -> bool {
    let lower = domain.to_ascii_lowercase();
    lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".localdomain")
        || lower.ends_with(".home.arpa")
}

fn parse_remote_media_url(raw: &str) -> Result<Url, PublicError> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().count() > MAX_SOURCE_URL_CHARS {
        return Err(unsafe_video_url());
    }
    if crate::bounded_json::credential_value(raw) {
        return Err(unsafe_video_url());
    }
    let url = Url::parse(raw).map_err(|_| unsafe_video_url())?;
    if !is_safe_parsed_remote_url(&url) {
        return Err(unsafe_video_url());
    }
    Ok(url)
}

pub(crate) fn normalize_remote_video_url(raw: &str) -> Result<String, PublicError> {
    parse_remote_media_url(raw).map(String::from)
}

fn uploaded_image_hash(payload: &Value) -> Option<String> {
    if let Some(hash) = payload.get("hash").and_then(Value::as_str) {
        return normalize_image_hash(hash);
    }
    let images = payload.get("images")?.as_object()?;
    if images.len() != 1 {
        return None;
    }
    let (key, image) = images.iter().next()?;
    image
        .get("hash")
        .and_then(Value::as_str)
        .and_then(normalize_image_hash)
        .or_else(|| normalize_image_hash(key))
}

fn uploaded_video_id(payload: &Value) -> Option<String> {
    ["id", "video_id"]
        .iter()
        .find_map(|key| payload.get(*key))
        .and_then(value_numeric_id)
}

fn normalize_account_digits(raw: &str) -> Option<String> {
    ad_account_digits(raw).map(str::to_owned)
}

fn normalize_image_hash(raw: &str) -> Option<String> {
    let hash = raw.trim();
    (!hash.is_empty()
        && hash.len() <= MAX_HASH_CHARS
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')))
    .then(|| hash.to_owned())
}

fn media_label(kind: LocalMediaKind) -> &'static str {
    match kind {
        LocalMediaKind::Image => "image",
        LocalMediaKind::Video => "video",
        LocalMediaKind::LeadDocument => "document",
        LocalMediaKind::CatalogFeed(_) => "catalog feed",
        LocalMediaKind::PlayableArchive => "playable archive",
    }
}

fn larger_media_action(kind: LocalMediaKind) -> String {
    match kind {
        LocalMediaKind::Image => "Choose a nonempty image no larger than 15 MiB".to_owned(),
        LocalMediaKind::Video => {
            "Choose a nonempty video no larger than 512 MiB or use an HTTPS URL".to_owned()
        }
        LocalMediaKind::LeadDocument => {
            "Choose a nonempty document no larger than 20 MiB".to_owned()
        }
        LocalMediaKind::CatalogFeed(_) => {
            "Choose a nonempty feed under the tool's local upload size limit".to_owned()
        }
        LocalMediaKind::PlayableArchive => {
            "Choose a nonempty ZIP archive under the tool's local upload size limit".to_owned()
        }
    }
}

fn supported_media_action(kind: LocalMediaKind) -> String {
    match kind {
        LocalMediaKind::Image => "Use a JPEG or PNG image".to_owned(),
        LocalMediaKind::Video => "Use an MP4 or MOV video, or provide an HTTPS URL".to_owned(),
        LocalMediaKind::LeadDocument => "Use a PDF, JPEG or PNG document".to_owned(),
        LocalMediaKind::CatalogFeed(_) => {
            "Use a UTF-8 CSV, TSV, XML or JSON feed matching the selected format".to_owned()
        }
        LocalMediaKind::PlayableArchive => {
            "Use a ZIP archive containing the playable asset".to_owned()
        }
    }
}

fn unreadable_local_file() -> PublicError {
    PublicError::invalid_input(
        "The local media file could not be opened",
        "Check that the relative path names a readable file below META_MEDIA_ROOT",
    )
}

fn unsafe_video_url() -> PublicError {
    PublicError::invalid_input(
        "url must be a credential-free public HTTPS URL",
        "Use a public HTTPS CDN URL without embedded credentials or a fragment",
    )
}

fn remote_image_public_error(error: RemoteImageError) -> PublicError {
    match error {
        RemoteImageError::UnsafeSource => PublicError {
            code: "UNSAFE_MEDIA_SOURCE".to_owned(),
            message: "Remote image URL failed HTTPS or public-network safety validation".to_owned(),
            retryable: false,
            action: Some(
                "Use a credential-free public HTTPS URL that resolves only to public IP addresses and never redirects to HTTP or private hosts"
                    .to_owned(),
            ),
            details: Default::default(),
        },
        RemoteImageError::TooLarge => PublicError {
            code: "MEDIA_TOO_LARGE".to_owned(),
            message: format!(
                "Remote image exceeds the {} MiB safety limit",
                MAX_LOCAL_IMAGE_BYTES / (1024 * 1024)
            ),
            retryable: false,
            action: Some("Use a JPEG or PNG image no larger than 15 MiB".to_owned()),
            details: Default::default(),
        },
        RemoteImageError::UnsupportedMedia => PublicError {
            code: "UNSUPPORTED_MEDIA".to_owned(),
            message: "Remote image must be a nonempty JPEG or PNG matching its Content-Type"
                .to_owned(),
            retryable: false,
            action: Some("Serve a valid JPEG or PNG with an image/jpeg or image/png Content-Type".to_owned()),
            details: Default::default(),
        },
        RemoteImageError::TooManyRedirects | RemoteImageError::InvalidRedirect => PublicError {
            code: "MEDIA_UNAVAILABLE".to_owned(),
            message: "Remote image URL failed redirect validation".to_owned(),
            retryable: false,
            action: Some("Provide a direct public HTTPS URL to the JPEG or PNG image".to_owned()),
            details: Default::default(),
        },
        RemoteImageError::Timeout => PublicError {
            code: "MEDIA_UNAVAILABLE".to_owned(),
            message: "Timed out while downloading the remote image".to_owned(),
            retryable: true,
            action: Some("Verify the image host is reachable and retry".to_owned()),
            details: Default::default(),
        },
        RemoteImageError::Network | RemoteImageError::HttpStatus => PublicError {
            code: "MEDIA_UNAVAILABLE".to_owned(),
            message: "The remote image could not be downloaded".to_owned(),
            retryable: true,
            action: Some("Verify the public HTTPS image URL returns HTTP 200 and retry".to_owned()),
            details: Default::default(),
        },
    }
}

fn remote_video_error(error: GraphError) -> PublicError {
    match error {
        GraphError::NotAuthenticated
        | GraphError::AuthExpired
        | GraphError::PageAccessRequired
        | GraphError::InvalidEndpoint
        | GraphError::InvalidQuery
        | GraphError::ResponseTooLarge { .. }
        | GraphError::InvalidJson => mutation_error_without_blind_retry(
            error,
            "List ad videos before asking Meta to fetch the URL again",
        ),
        GraphError::Api {
            code: Some(102 | 190),
            ..
        } => PublicError::from(error),
        GraphError::Transport { .. } | GraphError::Api { .. } => {
            let mut error = mutation_error_without_blind_retry(
                error,
                "List ad videos, then verify the URL is public and supported before retrying",
            );
            error.code = "VIDEO_UPLOAD_UNCONFIRMED".to_owned();
            error.message = "Meta did not confirm the remote-video upload".to_owned();
            error.retryable = false;
            error.action = Some(
                "List ad videos, then verify the URL is public and supported before retrying"
                    .to_owned(),
            );
            error
        }
    }
}

fn ambiguous_upload_result(message: &str, action: &str) -> PublicError {
    ambiguous_mutation_result(message, action)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::{
        net::{IpAddr, SocketAddr},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use rmcp::schemars::schema_for;
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    use crate::{MetaConfig, error::ToolResponse, graph::GraphClient};

    use super::{
        AdImageAssetSource, AdVideoAssetSource, MAX_REMOTE_IMAGE_BYTES, RemoteImageConfig,
        UploadAdImageAssetInput, UploadAdVideoAssetInput, build_image_copy_request,
        build_video_url_request, detect_image, detect_video, is_public_ip, upload_ad_image_asset,
        upload_ad_image_asset_with_remote_config, upload_ad_video_asset, uploaded_image_hash,
        uploaded_video_id, validate_relative_path, video_metadata_form,
    };

    async fn read_http_request(socket: &mut TcpStream) -> Vec<u8> {
        let mut request = Vec::with_capacity(4 * 1024);
        let mut buffer = [0_u8; 2048];
        loop {
            let bytes_read = socket.read(&mut buffer).await.unwrap();
            if bytes_read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..bytes_read]);

            let Some(headers_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
            else {
                continue;
            };
            let body_start = headers_end + 4;
            let headers = String::from_utf8_lossy(&request[..headers_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or_default();
            if request.len() >= body_start + content_length {
                break;
            }
        }
        request
    }

    fn test_remote_config(
        dns: impl IntoIterator<Item = (&'static str, Vec<&'static str>)>,
        origins: impl IntoIterator<Item = (&'static str, SocketAddr)>,
    ) -> RemoteImageConfig {
        let mut config = RemoteImageConfig::production();
        config.test_dns = Some(
            dns.into_iter()
                .map(|(host, addrs)| {
                    (
                        host.to_owned(),
                        addrs
                            .into_iter()
                            .map(|addr| addr.parse::<SocketAddr>().unwrap())
                            .collect(),
                    )
                })
                .collect(),
        );
        config.test_local_origins = origins
            .into_iter()
            .map(|(host, addr)| (host.to_owned(), addr))
            .collect();
        config
    }

    #[test]
    fn new_page_uploads_are_unpublished_and_feed_files_match_the_selected_format() {
        let input: super::UploadPageAdMediaInput = serde_json::from_value(serde_json::json!({
            "page_id":"42", "media_kind":"photo", "source":{"kind":"https_url","url":"https://cdn.example.test/photo.jpg"}, "text":"A photo"
        })).unwrap();
        let (path, params) = super::page_media_request(&input).unwrap();
        assert_eq!(path, "42/photos");
        assert!(params.contains(&("published".into(), "false".into())));
        assert!(params.contains(&("caption".into(), "A photo".into())));
        assert!(
            super::detect_media(
                super::LocalMediaKind::CatalogFeed(super::CatalogFeedFormat::Csv),
                b"id,title\n1,item"
            )
            .is_some()
        );
        assert!(
            super::detect_media(
                super::LocalMediaKind::CatalogFeed(super::CatalogFeedFormat::Xml),
                b"<rss><channel>"
            )
            .is_some()
        );
        assert!(
            super::detect_media(
                super::LocalMediaKind::CatalogFeed(super::CatalogFeedFormat::Json),
                b"not json"
            )
            .is_none()
        );
        assert!(
            super::detect_media(
                super::LocalMediaKind::CatalogFeed(super::CatalogFeedFormat::Csv),
                b"binary\0data"
            )
            .is_none()
        );
        assert!(
            super::detect_media(super::LocalMediaKind::PlayableArchive, b"PK\x03\x04").is_some()
        );
    }

    #[test]
    fn builds_exact_cross_account_image_copy() {
        let request = build_image_copy_request("act_456", "act_123", "abc_123-def").unwrap();
        assert_eq!(request.endpoint, "act_456/adimages");
        assert_eq!(
            request.form,
            [(
                "copy_from".to_owned(),
                r#"{"source_account_id":"123","hash":"abc_123-def"}"#.to_owned()
            )]
        );
    }

    #[test]
    fn builds_bounded_https_video_request() {
        for key in ["access_token", "api_key", "token", "provider_secret"] {
            assert!(
                super::normalize_remote_video_url(&format!(
                    "https://cdn.example/video.mp4?{key}=private"
                ))
                .is_err()
            );
        }
        let metadata =
            video_metadata_form(Some(" Promo ".to_owned()), Some("Launch".to_owned()), None)
                .unwrap();
        let request = build_video_url_request(
            "act_42/advideos",
            "https://cdn.example/video.mp4?signature=abc",
            metadata,
        )
        .unwrap();
        assert_eq!(request.endpoint, "act_42/advideos");
        assert_eq!(request.form[0].0, "file_url");
        assert_eq!(request.form[1], ("name".to_owned(), "Promo".to_owned()));
        assert!(
            build_video_url_request(
                "act_42/advideos",
                "https://user:secret@example.com/video.mp4",
                Vec::new(),
            )
            .is_err()
        );
        assert!(
            build_video_url_request("act_42/advideos", "https://127.0.0.1/video.mp4", Vec::new(),)
                .is_err()
        );
    }

    #[test]
    fn remote_video_permission_errors_do_not_echo_signed_urls() {
        let error = super::remote_video_error(crate::error::GraphError::Api {
            status: 403,
            code: Some(10),
            message: "Rejected https://cdn.example/video.mp4?signature=private".to_owned(),
            retryable: false,
            details: None,
        });
        assert_eq!(error.code, "VIDEO_UPLOAD_UNCONFIRMED");
        assert!(!error.message.contains("signature"));
        assert!(!error.retryable);
    }

    #[test]
    fn accepts_only_contained_relative_path_syntax() {
        assert_eq!(
            validate_relative_path("campaign/image.png").unwrap(),
            std::path::PathBuf::from("campaign/image.png")
        );
        assert!(validate_relative_path("../secret.png").is_err());
        assert!(validate_relative_path("/tmp/image.png").is_err());
        assert!(validate_relative_path("./image.png").is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn opens_contained_file_and_rejects_escaping_symlink() {
        use std::{
            fs,
            os::unix::fs::symlink,
            time::{SystemTime, UNIX_EPOCH},
        };

        use super::{LocalMediaKind, MAX_LOCAL_IMAGE_BYTES, open_local_media};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "armavita-meta-media-test-{}-{nonce}",
            std::process::id()
        ));
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("image.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(base.join("outside.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        symlink(base.join("outside.png"), root.join("escape.png")).unwrap();
        let canonical_root = fs::canonicalize(&root).unwrap();

        let opened = open_local_media(
            Some(&canonical_root),
            "image.png",
            LocalMediaKind::Image,
            MAX_LOCAL_IMAGE_BYTES,
        )
        .await
        .unwrap();
        assert_eq!(opened.size, 8);
        assert_eq!(opened.mime_type, "image/png");
        assert!(
            open_local_media(
                Some(&canonical_root),
                "escape.png",
                LocalMediaKind::Image,
                MAX_LOCAL_IMAGE_BYTES,
            )
            .await
            .is_err()
        );

        let fifo = root.join("image.fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            open_local_media(
                Some(&canonical_root),
                "image.fifo",
                LocalMediaKind::Image,
                MAX_LOCAL_IMAGE_BYTES,
            ),
        )
        .await;
        if result.is_err() {
            // Release a regressed blocking open before the runtime shuts down.
            std::thread::spawn(move || fs::OpenOptions::new().write(true).open(fifo))
                .join()
                .unwrap()
                .unwrap();
        }
        assert!(
            matches!(result, Ok(Err(error)) if error.message == "relative_path is not a regular file")
        );

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn recognizes_supported_magic_and_compact_results() {
        assert_eq!(
            detect_image(b"\x89PNG\r\n\x1a\nrest").unwrap().mime_type,
            "image/png"
        );
        assert!(detect_image(b"RIFFxxxxWEBPrest").is_none());
        assert_eq!(
            detect_video(b"\x00\x00\x00\x18ftypqt  rest")
                .unwrap()
                .mime_type,
            "video/quicktime"
        );
        assert_eq!(
            uploaded_image_hash(&json!({"images":{"upload.png":{"hash":"abc123"}}})),
            Some("abc123".to_owned())
        );
        assert_eq!(
            uploaded_video_id(&json!({"id":"987"})),
            Some("987".to_owned())
        );
        assert!(uploaded_image_hash(&json!({"images":{"a":{},"b":{}}})).is_none());
    }

    #[test]
    fn image_input_schema_is_strict_and_bounded() {
        let schema = serde_json::to_value(schema_for!(UploadAdImageAssetInput)).unwrap();
        let serialized = schema.to_string();
        assert!(serialized.contains("additionalProperties"));
        assert!(serialized.contains("maxLength"));
        assert!(serialized.contains("https_url"));

        for invalid in [
            json!({
                "ad_account_id": "1",
                "source": {"kind": "local_file", "relative_path": "image.png", "extra": true}
            }),
            json!({
                "ad_account_id": "1",
                "source": {
                    "kind": "local_file",
                    "relative_path": "image.png",
                    "url": "https://cdn.example.test/image.png"
                }
            }),
            json!({
                "ad_account_id": "1",
                "source": {
                    "kind": "https_url",
                    "url": "https://cdn.example.test/image.png",
                    "relative_path": "image.png"
                }
            }),
        ] {
            assert!(serde_json::from_value::<UploadAdImageAssetInput>(invalid).is_err());
        }

        let https_input = serde_json::from_value::<UploadAdImageAssetInput>(json!({
            "ad_account_id": "1",
            "source": {"kind": "https_url", "url": "https://cdn.example.test/image.png"}
        }))
        .unwrap();
        assert!(matches!(
            https_input.source,
            AdImageAssetSource::HttpsUrl { .. }
        ));

        let source = AdImageAssetSource::ExistingAccountImage {
            source_ad_account_id: "2".to_owned(),
            image_hash: "abc".to_owned(),
        };
        assert!(matches!(
            source,
            AdImageAssetSource::ExistingAccountImage { .. }
        ));
    }

    #[tokio::test]
    async fn uploads_remote_jpeg_and_png_without_media_root_or_origin_token() {
        let jpeg_bytes = b"\xff\xd8\xff\xe0\x00\x10JFIF-remote-jpeg-payload".to_vec();
        let png_bytes = b"\x89PNG\r\n\x1a\nremote-png-payload".to_vec();

        let origin_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();
        let origin_jpeg = jpeg_bytes.clone();
        let origin_png = png_bytes.clone();
        let origin_server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (content_type, body) in [
                ("image/jpeg; charset=binary", origin_jpeg),
                ("IMAGE/PNG", origin_png),
            ] {
                let (mut socket, _) = origin_listener.accept().await.unwrap();
                let req = read_http_request(&mut socket).await;
                requests.push(String::from_utf8_lossy(&req).into_owned());
                let headers = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(headers.as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            }
            requests
        });

        let graph_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let graph_addr = graph_listener.local_addr().unwrap();
        let graph_server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                r#"{"images":{"upload.jpg":{"hash":"hash_jpeg_123"}}}"#,
                r#"{"images":{"upload.png":{"hash":"hash_png_456"}}}"#,
            ] {
                let (mut socket, _) = graph_listener.accept().await.unwrap();
                let req = read_http_request(&mut socket).await;
                requests.push(req);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            requests
        });

        let secret_token = "test-access-token-1234567890";
        let graph = GraphClient::new(
            &MetaConfig::for_test(format!("http://{graph_addr}"), Some(secret_token))
                .with_appsecret_proof("0123456789abcdef0123456789abcdef"),
        )
        .unwrap();
        let config = test_remote_config(
            [("cdn.example.test", vec!["93.184.216.34:443"])],
            [("cdn.example.test", origin_addr)],
        );

        let jpeg_result = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "123".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn.example.test/banner.jpg?signature=signed_value".to_owned(),
                },
            },
            &config,
        )
        .await;
        match jpeg_result {
            ToolResponse::Success { data } => assert_eq!(data.ad_image_hash, "hash_jpeg_123"),
            ToolResponse::Error { error } => panic!("expected JPEG upload success, got {error:?}"),
        }

        let png_result = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_123".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn.example.test/creative.png".to_owned(),
                },
            },
            &config,
        )
        .await;
        match png_result {
            ToolResponse::Success { data } => assert_eq!(data.ad_image_hash, "hash_png_456"),
            ToolResponse::Error { error } => panic!("expected PNG upload success, got {error:?}"),
        }

        let origin_requests = origin_server.await.unwrap();
        assert_eq!(origin_requests.len(), 2);
        assert!(
            origin_requests[0].starts_with("GET /banner.jpg?signature=signed_value HTTP/1.1\r\n")
        );
        assert!(origin_requests[1].starts_with("GET /creative.png HTTP/1.1\r\n"));
        for req in &origin_requests {
            let lower = req.to_ascii_lowercase();
            assert!(
                !lower.contains("authorization:"),
                "origin must never receive Authorization: {req}"
            );
            assert!(
                !lower.contains(secret_token),
                "origin must never receive Meta access token: {req}"
            );
            assert!(
                !lower.contains("appsecret_proof"),
                "origin must never receive appsecret_proof: {req}"
            );
            assert!(lower.contains("accept: image/jpeg,image/png\r\n"));
        }

        let graph_requests = graph_server.await.unwrap();
        assert_eq!(graph_requests.len(), 2);
        for ((req, expected_file), (expected_mime, expected_bytes)) in graph_requests
            .iter()
            .zip(["upload.jpg", "upload.png"])
            .zip([
                ("image/jpeg", jpeg_bytes.as_slice()),
                ("image/png", png_bytes.as_slice()),
            ])
        {
            let rendered = String::from_utf8_lossy(req);
            assert!(rendered.starts_with("POST /act_123/adimages?appsecret_proof="));
            assert!(
                rendered
                    .to_ascii_lowercase()
                    .contains(&format!("authorization: bearer {secret_token}\r\n"))
            );
            assert!(rendered.contains("name=\"filename\""));
            assert!(rendered.contains(&format!("filename=\"{expected_file}\"")));
            assert!(rendered.contains(&format!("Content-Type: {expected_mime}")));
            assert!(
                req.windows(expected_bytes.len())
                    .any(|window| window == expected_bytes)
            );
        }
    }

    #[tokio::test]
    async fn follows_bounded_public_https_redirects_and_rejects_downgrade_or_ssrf_redirects() {
        let png_bytes = b"\x89PNG\r\n\x1a\nredirected-png-body".to_vec();
        let jpeg_bytes = b"\xff\xd8\xff\xe0redirected-jpeg-body".to_vec();

        let origin1_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin1_addr = origin1_listener.local_addr().unwrap();
        let origin2_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin2_addr = origin2_listener.local_addr().unwrap();
        let blocked_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let blocked_addr = blocked_listener.local_addr().unwrap();
        let blocked_hits = Arc::new(AtomicUsize::new(0));
        let blocked_hits_server = blocked_hits.clone();
        let _blocked_server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = blocked_listener.accept().await {
                blocked_hits_server.fetch_add(1, Ordering::SeqCst);
                let _ = socket.shutdown().await;
            }
        });

        let origin1_jpeg = jpeg_bytes.clone();
        let origin1_server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = origin1_listener.accept().await else {
                    break;
                };
                let req =
                    String::from_utf8_lossy(&read_http_request(&mut socket).await).into_owned();
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                match path {
                    "/to-cdn2" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: https://cdn2.example.test/final.png\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/to-relative" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 301 Moved Permanently\r\nLocation: /final.jpg\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/final.jpg" => {
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            origin1_jpeg.len()
                        );
                        socket.write_all(headers.as_bytes()).await.unwrap();
                        socket.write_all(&origin1_jpeg).await.unwrap();
                    }
                    "/to-http" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: http://blocked.example.test/downgrade.jpg\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/to-loopback" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1/secret.jpg\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/to-metadata" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: https://169.254.169.254/latest/meta-data\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/to-private-dns" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: https://private-dns.example.test/secret.jpg\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/to-cred-query" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: https://cdn2.example.test/final.png?access_token=leaked\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    "/loop" => {
                        socket
                            .write_all(
                                b"HTTP/1.1 302 Found\r\nLocation: https://cdn1.example.test/loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    _ => {
                        socket
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                }
            }
        });

        let origin2_png = png_bytes.clone();
        let origin2_server = tokio::spawn(async move {
            let (mut socket, _) = origin2_listener.accept().await.unwrap();
            let req = String::from_utf8_lossy(&read_http_request(&mut socket).await).into_owned();
            assert!(req.starts_with("GET /final.png HTTP/1.1\r\n"));
            assert!(!req.to_ascii_lowercase().contains("authorization:"));
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                origin2_png.len()
            );
            socket.write_all(headers.as_bytes()).await.unwrap();
            socket.write_all(&origin2_png).await.unwrap();
        });

        let graph_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let graph_addr = graph_listener.local_addr().unwrap();
        let graph_server = tokio::spawn(async move {
            for hash in ["hash_redirect_png", "hash_redirect_jpg"] {
                let (mut socket, _) = graph_listener.accept().await.unwrap();
                let _req = read_http_request(&mut socket).await;
                let body = format!(r#"{{"images":{{"upload":{{"hash":"{hash}"}}}}}}"#);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let graph = GraphClient::new(&MetaConfig::for_test(
            format!("http://{graph_addr}"),
            Some("test-access-token-1234567890"),
        ))
        .unwrap();
        let config = test_remote_config(
            [
                ("cdn1.example.test", vec!["93.184.216.34:443"]),
                ("cdn2.example.test", vec!["93.184.216.35:443"]),
                ("blocked.example.test", vec!["93.184.216.36:443"]),
                ("private-dns.example.test", vec!["10.0.0.5:443"]),
            ],
            [
                ("cdn1.example.test", origin1_addr),
                ("cdn2.example.test", origin2_addr),
                ("blocked.example.test", blocked_addr),
                ("private-dns.example.test", blocked_addr),
            ],
        );

        let redirected_png = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn1.example.test/to-cdn2".to_owned(),
                },
            },
            &config,
        )
        .await;
        assert!(matches!(
            redirected_png,
            ToolResponse::Success { data } if data.ad_image_hash == "hash_redirect_png"
        ));

        let redirected_relative = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn1.example.test/to-relative".to_owned(),
                },
            },
            &config,
        )
        .await;
        assert!(matches!(
            redirected_relative,
            ToolResponse::Success { data } if data.ad_image_hash == "hash_redirect_jpg"
        ));

        for blocked_path in [
            "/to-http",
            "/to-loopback",
            "/to-metadata",
            "/to-private-dns",
            "/to-cred-query",
        ] {
            let response = upload_ad_image_asset_with_remote_config(
                &graph,
                None,
                UploadAdImageAssetInput {
                    ad_account_id: "act_1".to_owned(),
                    source: AdImageAssetSource::HttpsUrl {
                        url: format!("https://cdn1.example.test{blocked_path}"),
                    },
                },
                &config,
            )
            .await;
            match response {
                ToolResponse::Error { error } => {
                    assert_eq!(error.code, "UNSAFE_MEDIA_SOURCE", "{blocked_path}");
                    assert!(!error.retryable, "{blocked_path}");
                }
                ToolResponse::Success { .. } => {
                    panic!("redirect {blocked_path} should have been rejected")
                }
            }
        }

        let loop_response = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn1.example.test/loop".to_owned(),
                },
            },
            &config,
        )
        .await;
        match loop_response {
            ToolResponse::Error { error } => {
                assert_eq!(error.code, "MEDIA_UNAVAILABLE");
                assert!(!error.retryable);
            }
            ToolResponse::Success { .. } => panic!("redirect loop should have been rejected"),
        }

        assert_eq!(
            blocked_hits.load(Ordering::SeqCst),
            0,
            "blocked redirect targets must never be contacted"
        );
        origin2_server.await.unwrap();
        graph_server.await.unwrap();
        origin1_server.abort();
    }

    #[tokio::test]
    async fn rejects_unsafe_remote_image_urls_and_private_dns_resolutions() {
        let graph = GraphClient::new(&MetaConfig::for_test(
            "http://127.0.0.1:1",
            Some("test-access-token-1234567890"),
        ))
        .unwrap();

        for rejected in [
            "http://cdn.example.test/photo.jpg",
            "ftp://cdn.example.test/photo.jpg",
            "file:///etc/passwd",
            "https://127.0.0.1/photo.jpg",
            "https://[::1]/photo.jpg",
            "https://10.0.0.1/photo.jpg",
            "https://169.254.169.254/latest/meta-data",
            "https://172.16.0.1/photo.jpg",
            "https://192.168.1.1/photo.jpg",
            "https://100.64.0.1/photo.jpg",
            "https://2130706433/photo.jpg",
            "https://localhost/photo.jpg",
            "https://localhost./photo.jpg",
            "https://api.localhost/photo.jpg",
            "https://printer.local/photo.jpg",
            "https://printer.local./photo.jpg",
            "https://metadata.google.internal/photo.jpg",
            "https://router.home.arpa/photo.jpg",
            "https://intranet/photo.jpg",
            "https://cdn.example.test:8443/photo.jpg",
            "https://user:secret@cdn.example.test/photo.jpg",
            "https://cdn.example.test/photo.jpg?access_token=secret_value",
            "https://cdn.example.test/photo.jpg#fragment",
        ] {
            let response = upload_ad_image_asset(
                &graph,
                None,
                UploadAdImageAssetInput {
                    ad_account_id: "act_1".to_owned(),
                    source: AdImageAssetSource::HttpsUrl {
                        url: rejected.to_owned(),
                    },
                },
            )
            .await;
            match response {
                ToolResponse::Error { error } => {
                    assert_eq!(error.code, "INVALID_INPUT", "{rejected}");
                    assert!(!error.retryable, "{rejected}");
                    assert!(!error.message.contains("secret_value"), "{rejected}");
                }
                ToolResponse::Success { .. } => panic!("URL should have been rejected: {rejected}"),
            }
        }

        let origin_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_server = hits.clone();
        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = origin_listener.accept().await {
                hits_server.fetch_add(1, Ordering::SeqCst);
                let _ = socket.shutdown().await;
            }
        });

        for resolved in [
            vec!["127.0.0.1:443"],
            vec!["10.0.0.1:443"],
            vec!["169.254.169.254:443"],
            vec!["172.16.0.1:443"],
            vec!["192.168.1.1:443"],
            vec!["100.64.0.1:443"],
            vec!["[::1]:443"],
            vec!["[fc00::1]:443"],
            vec!["[fe80::1]:443"],
            vec!["[::ffff:127.0.0.1]:443"],
            vec!["93.184.216.34:443", "10.0.0.1:443"],
        ] {
            let config = test_remote_config(
                [("dns-test.example.test", resolved.clone())],
                [("dns-test.example.test", origin_addr)],
            );
            let response = upload_ad_image_asset_with_remote_config(
                &graph,
                None,
                UploadAdImageAssetInput {
                    ad_account_id: "act_1".to_owned(),
                    source: AdImageAssetSource::HttpsUrl {
                        url: "https://dns-test.example.test/image.png?sig=private_sig".to_owned(),
                    },
                },
                &config,
            )
            .await;
            match response {
                ToolResponse::Error { error } => {
                    assert_eq!(error.code, "UNSAFE_MEDIA_SOURCE", "{resolved:?}");
                    assert!(!error.retryable, "{resolved:?}");
                    assert!(!error.message.contains("private_sig"), "{resolved:?}");
                }
                ToolResponse::Success { .. } => {
                    panic!("private DNS target should have been rejected: {resolved:?}")
                }
            }
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "private DNS targets must never be connected to"
        );
        server.abort();

        for non_public in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "100::1",
            "2001::1",
            "2001:2::1",
            "2001:10::1",
            "2001:20::1",
            "2001:db8::1",
            "2002:7f00:1::1",
            "3fff::1",
            "64:ff9b::127.0.0.1",
            "64:ff9b:1::1",
            "fc00::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(
                !is_public_ip(non_public.parse::<IpAddr>().unwrap()),
                "{non_public} must not be public"
            );
        }
        for public in [
            "8.8.8.8",
            "93.184.216.34",
            "2606:4700:4700::1111",
            "64:ff9b::93.184.216.34",
        ] {
            assert!(
                is_public_ip(public.parse::<IpAddr>().unwrap()),
                "{public} must be public"
            );
        }
    }

    #[tokio::test]
    async fn rejects_oversized_invalid_type_mismatched_magic_and_empty_remote_images() {
        assert_eq!(MAX_REMOTE_IMAGE_BYTES, 15 * 1024 * 1024);

        let origin_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();
        let origin_server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = origin_listener.accept().await else {
                    break;
                };
                let req =
                    String::from_utf8_lossy(&read_http_request(&mut socket).await).into_owned();
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                match path {
                    "/too-large-header" => {
                        let oversized = MAX_REMOTE_IMAGE_BYTES + 1;
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {oversized}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                    }
                    "/too-large-chunked" => {
                        let _ = socket
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                        let first = b"\x89PNG\r\n\x1a\n123456789012345678901234";
                        let chunk1 = format!("{:x}\r\n", first.len());
                        let _ = socket.write_all(chunk1.as_bytes()).await;
                        let _ = socket.write_all(first).await;
                        let _ = socket.write_all(b"\r\n").await;
                        let second = vec![b'A'; 64];
                        let chunk2 = format!("{:x}\r\n", second.len());
                        let _ = socket.write_all(chunk2.as_bytes()).await;
                        let _ = socket.write_all(&second).await;
                        let _ = socket.write_all(b"\r\n0\r\n\r\n").await;
                    }
                    "/empty" => {
                        let _ = socket
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    }
                    "/html" => {
                        let body = b"<html>not an image</html>";
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    "/webp" => {
                        let body = b"RIFF0000WEBPrest";
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/webp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    "/missing-ct" => {
                        let body = b"\x89PNG\r\n\x1a\nvalid-png";
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    "/jpeg-with-png-bytes" => {
                        let body = b"\x89PNG\r\n\x1a\nactually-png";
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    "/png-with-jpeg-bytes" => {
                        let body = b"\xff\xd8\xff\xe0actually-jpeg";
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    "/png-with-svg-bytes" => {
                        let body = b"<svg xmlns='http://www.w3.org/2000/svg'></svg>";
                        let headers = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    "/not-found" => {
                        let body = b"Origin private error prose: internal-bucket-name";
                        let headers = format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(headers.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                    _ => {}
                }
            }
        });

        let graph = GraphClient::new(&MetaConfig::for_test(
            "http://127.0.0.1:1",
            Some("test-access-token-1234567890"),
        ))
        .unwrap();
        let config = test_remote_config(
            [("cdn.example.test", vec!["93.184.216.34:443"])],
            [("cdn.example.test", origin_addr)],
        );

        let header_too_large = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn.example.test/too-large-header".to_owned(),
                },
            },
            &config,
        )
        .await;
        assert!(matches!(
            header_too_large,
            ToolResponse::Error { error } if error.code == "MEDIA_TOO_LARGE" && !error.retryable
        ));

        let mut small_limit_config = test_remote_config(
            [("cdn.example.test", vec!["93.184.216.34:443"])],
            [("cdn.example.test", origin_addr)],
        );
        small_limit_config.max_bytes = 64;
        let chunked_too_large = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn.example.test/too-large-chunked".to_owned(),
                },
            },
            &small_limit_config,
        )
        .await;
        assert!(matches!(
            chunked_too_large,
            ToolResponse::Error { error } if error.code == "MEDIA_TOO_LARGE" && !error.retryable
        ));

        for path in [
            "/empty",
            "/html",
            "/webp",
            "/missing-ct",
            "/jpeg-with-png-bytes",
            "/png-with-jpeg-bytes",
            "/png-with-svg-bytes",
        ] {
            let response = upload_ad_image_asset_with_remote_config(
                &graph,
                None,
                UploadAdImageAssetInput {
                    ad_account_id: "act_1".to_owned(),
                    source: AdImageAssetSource::HttpsUrl {
                        url: format!("https://cdn.example.test{path}"),
                    },
                },
                &config,
            )
            .await;
            match response {
                ToolResponse::Error { error } => {
                    assert_eq!(error.code, "UNSUPPORTED_MEDIA", "{path}");
                    assert!(!error.retryable, "{path}");
                }
                ToolResponse::Success { .. } => panic!("{path} should have been rejected"),
            }
        }

        let not_found = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn.example.test/not-found?sig=signed_secret".to_owned(),
                },
            },
            &config,
        )
        .await;
        match not_found {
            ToolResponse::Error { error } => {
                assert_eq!(error.code, "MEDIA_UNAVAILABLE");
                assert!(error.retryable);
                assert!(!error.message.contains("internal-bucket-name"));
                assert!(!error.message.contains("signed_secret"));
            }
            ToolResponse::Success { .. } => panic!("404 origin should fail"),
        }

        origin_server.abort();
    }

    #[tokio::test]
    async fn rejects_remote_image_timeout_and_sanitizes_graph_errors() {
        let slow_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let slow_addr = slow_listener.local_addr().unwrap();
        let slow_server = tokio::spawn(async move {
            let (mut socket, _) = slow_listener.accept().await.unwrap();
            let _req = read_http_request(&mut socket).await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        });

        let graph = GraphClient::new(&MetaConfig::for_test(
            "http://127.0.0.1:1",
            Some("test-access-token-1234567890"),
        ))
        .unwrap();
        let mut timeout_config = test_remote_config(
            [("slow.example.test", vec!["93.184.216.34:443"])],
            [("slow.example.test", slow_addr)],
        );
        timeout_config.request_timeout = Duration::from_millis(150);
        timeout_config.total_timeout = Duration::from_millis(300);

        let timed_out = upload_ad_image_asset_with_remote_config(
            &graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://slow.example.test/image.png?sig=private_timeout".to_owned(),
                },
            },
            &timeout_config,
        )
        .await;
        match timed_out {
            ToolResponse::Error { error } => {
                assert_eq!(error.code, "MEDIA_UNAVAILABLE");
                assert!(error.retryable);
                assert!(!error.message.contains("private_timeout"));
            }
            ToolResponse::Success { .. } => panic!("slow origin should time out"),
        }
        slow_server.abort();

        let origin_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();
        let origin_server = tokio::spawn(async move {
            let (mut socket, _) = origin_listener.accept().await.unwrap();
            let _req = read_http_request(&mut socket).await;
            let body = b"\x89PNG\r\n\x1a\nvalid-png-body";
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(headers.as_bytes()).await.unwrap();
            socket.write_all(body).await.unwrap();
        });

        let graph_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let graph_addr = graph_listener.local_addr().unwrap();
        let graph_server = tokio::spawn(async move {
            let (mut socket, _) = graph_listener.accept().await.unwrap();
            let _req = read_http_request(&mut socket).await;
            let body = r#"{"error":{"code":100,"type":"OAuthException","message":"Raw Meta prose mentioning private-account-detail"}}"#;
            let response = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });

        let failing_graph = GraphClient::new(&MetaConfig::for_test(
            format!("http://{graph_addr}"),
            Some("test-access-token-1234567890"),
        ))
        .unwrap();
        let config = test_remote_config(
            [("cdn.example.test", vec!["93.184.216.34:443"])],
            [("cdn.example.test", origin_addr)],
        );
        let rejected = upload_ad_image_asset_with_remote_config(
            &failing_graph,
            None,
            UploadAdImageAssetInput {
                ad_account_id: "act_1".to_owned(),
                source: AdImageAssetSource::HttpsUrl {
                    url: "https://cdn.example.test/image.png?sig=signed_query".to_owned(),
                },
            },
            &config,
        )
        .await;
        match rejected {
            ToolResponse::Error { error } => {
                assert_eq!(error.code, "META_API_ERROR");
                assert!(!error.retryable);
                let serialized = serde_json::to_string(&error).unwrap();
                assert!(!serialized.contains("private-account-detail"));
                assert!(!serialized.contains("signed_query"));
            }
            ToolResponse::Success { .. } => panic!("Graph error should fail upload"),
        }
        origin_server.await.unwrap();
        graph_server.await.unwrap();
    }

    #[tokio::test]
    async fn uploads_remote_video_via_native_meta_file_url_without_server_download() {
        let graph_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let graph_addr = graph_listener.local_addr().unwrap();
        let graph_server = tokio::spawn(async move {
            let (mut socket, _) = graph_listener.accept().await.unwrap();
            let req = String::from_utf8(read_http_request(&mut socket).await).unwrap();
            let body = r#"{"id":"987654"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            req
        });

        let graph = GraphClient::new(&MetaConfig::for_test(
            format!("http://{graph_addr}"),
            Some("test-access-token-1234567890"),
        ))
        .unwrap();

        for rejected in [
            "http://cdn.example.test/video.mp4",
            "https://localhost./video.mp4",
            "https://intranet/video.mp4",
            "https://169.254.169.254/video.mp4",
        ] {
            let err = upload_ad_video_asset(
                &graph,
                None,
                UploadAdVideoAssetInput {
                    ad_account_id: "act_42".to_owned(),
                    source: AdVideoAssetSource::HttpsUrl {
                        url: rejected.to_owned(),
                    },
                    name: None,
                    title: None,
                    description: None,
                },
            )
            .await;
            assert!(
                matches!(err, ToolResponse::Error { error } if error.code == "INVALID_INPUT"),
                "{rejected}"
            );
        }

        // Hostname does not resolve locally, proving the server passes file_url
        // natively to Meta instead of downloading the video itself.
        let result = upload_ad_video_asset(
            &graph,
            None,
            UploadAdVideoAssetInput {
                ad_account_id: "42".to_owned(),
                source: AdVideoAssetSource::HttpsUrl {
                    url: "https://unresolvable.example.invalid/promo.mp4?signature=ok".to_owned(),
                },
                name: Some("Promo".to_owned()),
                title: Some("Launch".to_owned()),
                description: Some("Short clip".to_owned()),
            },
        )
        .await;
        match result {
            ToolResponse::Success { data } => assert_eq!(data.ad_video_id, "987654"),
            ToolResponse::Error { error } => panic!("expected video URL upload success: {error:?}"),
        }

        let request = graph_server.await.unwrap();
        assert!(request.starts_with("POST /act_42/advideos HTTP/1.1\r\n"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("content-type: application/x-www-form-urlencoded")
        );
        assert!(request.contains(
            "file_url=https%3A%2F%2Funresolvable.example.invalid%2Fpromo.mp4%3Fsignature%3Dok"
        ));
        assert!(request.contains("name=Promo"));
        assert!(request.contains("title=Launch"));
        assert!(request.contains("description=Short+clip"));
    }
}
