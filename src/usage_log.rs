// SPDX-License-Identifier: AGPL-3.0-only

//! Local tool usage counter. Each tool call appends one short JSON line with the
//! UTC day, the tool name, its toolset and whether it succeeded, so the user can
//! find tools and toolsets they never use and turn them off with
//! `META_ADS_TOOLSETS`. Arguments, ids, accounts, tokens and messages are never
//! written, and nothing leaves the machine.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::toolsets::Toolset;

pub(crate) const USAGE_LOG_ENV: &str = "META_ADS_USAGE_LOG";
/// Once the file reaches this size, recording stops (no rotation).
pub(crate) const MAX_USAGE_LOG_BYTES: u64 = 20 * 1024 * 1024;
const APP_DIR: &str = "armavita-meta-ads-mcp";
const FILE_NAME: &str = "usage.jsonl";
const TOP_TOOLS: usize = 15;
pub const DEFAULT_REPORT_DAYS: u32 = 30;
pub const MAX_REPORT_DAYS: u32 = 3650;

/// Where usage is recorded, or why it is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UsageLogSetting {
    Disabled,
    /// A custom value that is not an absolute path.
    Invalid,
    /// No default location could be derived from the environment.
    Unavailable,
    Path(PathBuf),
}

/// Resolve `META_ADS_USAGE_LOG` with `lookup` reading other variables
/// (`LOCALAPPDATA`, `XDG_STATE_HOME`, `HOME`).
pub(crate) fn resolve_setting(
    raw: Option<&str>,
    lookup: impl Fn(&str) -> Option<String>,
) -> UsageLogSetting {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value)
            if ["off", "0", "false", "no"]
                .iter()
                .any(|off| value.eq_ignore_ascii_case(off)) =>
        {
            UsageLogSetting::Disabled
        }
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                UsageLogSetting::Path(path)
            } else {
                UsageLogSetting::Invalid
            }
        }
        None => default_path(lookup).map_or(UsageLogSetting::Unavailable, UsageLogSetting::Path),
    }
}

fn absolute_var(lookup: &impl Fn(&str) -> Option<String>, name: &str) -> Option<PathBuf> {
    lookup(name)
        .map(|value| PathBuf::from(value.trim()))
        .filter(|path| path.is_absolute())
}

fn default_path(lookup: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        absolute_var(&lookup, "LOCALAPPDATA")
    } else {
        absolute_var(&lookup, "XDG_STATE_HOME")
            .or_else(|| absolute_var(&lookup, "HOME").map(|home| home.join(".local/state")))
    }?;
    Some(base.join(APP_DIR).join(FILE_NAME))
}

pub(crate) fn setting_from_env() -> UsageLogSetting {
    resolve_setting(std::env::var(USAGE_LOG_ENV).ok().as_deref(), |name| {
        std::env::var(name).ok()
    })
}

/// Appends usage lines; failures are ignored and reported once at debug level.
#[derive(Debug)]
pub(crate) struct UsageLog {
    path: PathBuf,
    failure_reported: AtomicBool,
}

impl UsageLog {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            failure_reported: AtomicBool::new(false),
        }
    }

    /// Record one call without blocking the caller on file I/O.
    pub(crate) fn record(self: &std::sync::Arc<Self>, tool: &str, toolset: Toolset, ok: bool) {
        let line = usage_line(&today_utc(), tool, toolset, ok);
        let log = std::sync::Arc::clone(self);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            drop(handle.spawn_blocking(move || log.write_line(&line)));
        } else {
            log.write_line(&line);
        }
    }

    pub(crate) fn write_line(&self, line: &str) {
        if let Err(error) = append_line(&self.path, line)
            && !self.failure_reported.swap(true, Ordering::Relaxed)
        {
            tracing::debug!(kind = ?error.kind(), "tool usage log not written");
        }
    }
}

/// One JSONL record: only the day, tool name, toolset and outcome.
pub(crate) fn usage_line(day: &str, tool: &str, toolset: Toolset, ok: bool) -> String {
    let mut line = serde_json::json!({
        "day": day,
        "tool": tool,
        "toolset": toolset.name(),
        "ok": ok,
    })
    .to_string();
    line.push('\n');
    line
}

/// Append one whole line with a single write on an `O_APPEND` handle, so lines
/// from concurrent processes do not interleave. Stops at the size limit.
pub(crate) fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.len() >= MAX_USAGE_LOG_BYTES => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
        }
        Err(error) => return Err(error),
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let written = file.write(line.as_bytes())?;
    if written == line.len() {
        Ok(())
    } else {
        Err(std::io::Error::from(std::io::ErrorKind::WriteZero))
    }
}

fn days_since_epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| (elapsed.as_secs() / 86_400) as i64)
}

pub(crate) fn today_utc() -> String {
    civil_date(days_since_epoch_now())
}

/// `YYYY-MM-DD` for a count of days since 1970-01-01 (proleptic Gregorian).
pub(crate) fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[derive(serde::Deserialize)]
struct UsageRecord {
    day: String,
    tool: String,
    toolset: String,
    ok: bool,
}

fn valid_day(day: &str) -> bool {
    let bytes = day.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// Build the text report for the last `days` days ending on `today_days`
/// (days since epoch). `catalog` lists every tool name per toolset.
pub(crate) fn build_report(
    contents: &str,
    days: u32,
    today_days: i64,
    catalog: &BTreeMap<Toolset, BTreeSet<String>>,
) -> String {
    let since = civil_date(today_days - i64::from(days.max(1)) + 1);
    let mut total = 0_u64;
    let mut failed = 0_u64;
    let mut per_tool: BTreeMap<(Toolset, String), u64> = BTreeMap::new();
    for record in contents
        .lines()
        .filter_map(|line| serde_json::from_str::<UsageRecord>(line).ok())
        .filter(|record| valid_day(&record.day) && record.day >= since)
    {
        let Some(toolset) = Toolset::ALL
            .into_iter()
            .find(|set| set.name() == record.toolset)
        else {
            continue;
        };
        if record.tool.is_empty() || record.tool.len() > 128 {
            continue;
        }
        total += 1;
        if !record.ok {
            failed += 1;
        }
        *per_tool.entry((toolset, record.tool)).or_default() += 1;
    }

    let mut out = format!("Tool usage over the last {days} day(s) (since {since} UTC)\n");
    if total == 0 {
        out.push_str("No tool calls recorded in this period.\n");
        return out;
    }
    out.push_str(&format!(
        "Total calls: {total} ({failed} failed)\n\nBy toolset:\n"
    ));
    let mut used_sets = BTreeSet::new();
    for set in Toolset::ALL {
        let tools = per_tool
            .iter()
            .filter(|((toolset, _), _)| *toolset == set)
            .collect::<Vec<_>>();
        let calls: u64 = tools.iter().map(|(_, count)| **count).sum();
        let known = catalog.get(&set).map_or(0, BTreeSet::len);
        if calls > 0 {
            used_sets.insert(set);
        }
        out.push_str(&format!(
            "  {:<12} {:>7} calls  {:>3}/{} tools used\n",
            set.name(),
            calls,
            tools.len(),
            known
        ));
    }

    let mut ranked = per_tool.iter().collect::<Vec<_>>();
    ranked.sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
    out.push_str("\nMost used tools:\n");
    for ((set, tool), count) in ranked.into_iter().take(TOP_TOOLS) {
        out.push_str(&format!("  {count:>7}  {tool} ({})\n", set.name()));
    }

    let unused = Toolset::ALL
        .into_iter()
        .filter(|set| !used_sets.contains(set))
        .map(Toolset::name)
        .collect::<Vec<_>>();
    if unused.is_empty() {
        out.push_str("\nEvery toolset was used in this period.\n");
    } else {
        out.push_str(&format!("\nToolsets with no use: {}\n", unused.join(", ")));
        let mut keep = BTreeSet::from([Toolset::Core]);
        keep.extend(used_sets);
        let keep = keep.into_iter().map(Toolset::name).collect::<Vec<_>>();
        out.push_str(&format!(
            "Suggestion: META_ADS_TOOLSETS={}\n",
            keep.join(",")
        ));
    }
    out
}

/// Text report for `--usage-report`, reading the file chosen by
/// `META_ADS_USAGE_LOG`.
pub fn usage_report(days: u32) -> Result<String, String> {
    let path = match setting_from_env() {
        UsageLogSetting::Path(path) => path,
        UsageLogSetting::Disabled => {
            return Err(format!("the tool usage log is disabled ({USAGE_LOG_ENV})"));
        }
        UsageLogSetting::Invalid => {
            return Err(format!(
                "{USAGE_LOG_ENV} must be an absolute file path or off"
            ));
        }
        UsageLogSetting::Unavailable => {
            return Err(format!(
                "no default usage log location; set {USAGE_LOG_ENV} to an absolute file path"
            ));
        }
    };
    let contents = match std::fs::read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(format!(
                "cannot read the usage log at {}: {}",
                path.display(),
                error.kind()
            ));
        }
    };
    let catalog = crate::server::tool_catalog_by_toolset();
    let report = build_report(&contents, days, days_since_epoch_now(), &catalog);
    Ok(format!("Usage log: {}\n{report}", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    pub(crate) fn temp_dir(label: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "armavita-usage-{label}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn line_holds_only_day_tool_toolset_and_outcome() {
        let line = usage_line("2026-12-03", "list_campaigns", Toolset::Core, true);
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let value: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(
            object.keys().map(String::as_str).collect::<Vec<_>>(),
            ["day", "ok", "tool", "toolset"]
        );
        assert_eq!(value["day"], "2026-12-03");
        assert_eq!(value["tool"], "list_campaigns");
        assert_eq!(value["toolset"], "core");
        assert_eq!(value["ok"], true);
        assert!(line.len() < 120);
    }

    #[test]
    fn civil_date_matches_known_days() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(19_782), "2024-02-29");
        assert_eq!(civil_date(20_790), "2026-12-03");
        assert_eq!(civil_date(-1), "1969-12-31");
        assert!(valid_day(&today_utc()));
    }

    #[test]
    fn setting_honors_off_custom_and_default_paths() {
        for off in ["off", "OFF", "0", "false", "No", " no "] {
            assert_eq!(
                resolve_setting(Some(off), no_env),
                UsageLogSetting::Disabled
            );
        }
        let custom = std::env::temp_dir().join("custom-usage.jsonl");
        assert_eq!(
            resolve_setting(custom.to_str(), no_env),
            UsageLogSetting::Path(custom.clone())
        );
        assert_eq!(
            resolve_setting(Some("relative/usage.jsonl"), no_env),
            UsageLogSetting::Invalid
        );
        assert_eq!(resolve_setting(None, no_env), UsageLogSetting::Unavailable);
        assert_eq!(
            resolve_setting(Some("  "), no_env),
            UsageLogSetting::Unavailable
        );

        let base = std::env::temp_dir();
        let base_str = base.to_str().unwrap().to_owned();
        let expected = base.join(APP_DIR).join(FILE_NAME);
        if cfg!(windows) {
            let lookup = |name: &str| (name == "LOCALAPPDATA").then(|| base_str.clone());
            assert_eq!(
                resolve_setting(None, lookup),
                UsageLogSetting::Path(expected)
            );
        } else {
            let xdg = |name: &str| (name == "XDG_STATE_HOME").then(|| base_str.clone());
            assert_eq!(resolve_setting(None, xdg), UsageLogSetting::Path(expected));
            let home = |name: &str| (name == "HOME").then(|| "/opt/data".to_owned());
            assert_eq!(
                resolve_setting(None, home),
                UsageLogSetting::Path(PathBuf::from(
                    "/opt/data/.local/state/armavita-meta-ads-mcp/usage.jsonl"
                ))
            );
            let relative_xdg = |name: &str| match name {
                "XDG_STATE_HOME" => Some("state".to_owned()),
                "HOME" => Some("/opt/data".to_owned()),
                _ => None,
            };
            assert_eq!(
                resolve_setting(None, relative_xdg),
                UsageLogSetting::Path(PathBuf::from(
                    "/opt/data/.local/state/armavita-meta-ads-mcp/usage.jsonl"
                ))
            );
        }
    }

    #[test]
    fn append_creates_the_folder_and_writes_whole_lines() {
        let dir = temp_dir("append");
        let path = dir.join("nested").join("usage.jsonl");
        let log = UsageLog::new(path.clone());
        log.write_line(&usage_line("2026-12-03", "list_ads", Toolset::Core, true));
        log.write_line(&usage_line(
            "2026-12-03",
            "list_insights",
            Toolset::Insights,
            false,
        ));
        let contents = std::fs::read_to_string(&path).unwrap();
        assert_eq!(contents.lines().count(), 2);
        assert!(contents.contains("\"tool\":\"list_insights\""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn append_stops_at_the_size_limit() {
        let dir = temp_dir("limit");
        let path = dir.join("usage.jsonl");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_USAGE_LOG_BYTES).unwrap();
        drop(file);
        append_line(&path, "{}\n").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_USAGE_LOG_BYTES);

        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(MAX_USAGE_LOG_BYTES - 1).unwrap();
        drop(file);
        append_line(&path, "{}\n").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            MAX_USAGE_LOG_BYTES + 2
        );
        append_line(&path, "{}\n").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            MAX_USAGE_LOG_BYTES + 2
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn write_failures_are_swallowed() {
        let dir = temp_dir("fail");
        // A directory where the file should be makes every open fail.
        let path = dir.join("usage.jsonl");
        std::fs::create_dir_all(&path).unwrap();
        let log = UsageLog::new(path);
        log.write_line("{}\n");
        log.write_line("{}\n");
        assert!(log.failure_reported.load(Ordering::Relaxed));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn catalog() -> BTreeMap<Toolset, BTreeSet<String>> {
        BTreeMap::from([
            (
                Toolset::Core,
                BTreeSet::from(["list_ads".to_owned(), "list_campaigns".to_owned()]),
            ),
            (
                Toolset::Insights,
                BTreeSet::from(["list_insights".to_owned()]),
            ),
        ])
    }

    #[test]
    fn report_counts_the_period_and_suggests_used_toolsets() {
        // 2026-12-03 is day 20_790.
        let contents = [
            usage_line("2026-12-03", "list_campaigns", Toolset::Core, true),
            usage_line("2026-12-03", "list_campaigns", Toolset::Core, true),
            usage_line("2026-12-01", "list_insights", Toolset::Insights, false),
            usage_line("2026-11-27", "list_ads", Toolset::Core, true),
            // Outside the 7-day window.
            usage_line(
                "2026-11-26",
                "list_custom_audiences",
                Toolset::Audiences,
                true,
            ),
            "not json\n".to_owned(),
            "{\"day\":\"2026-12-03\",\"tool\":\"x\",\"toolset\":\"whatsapp\",\"ok\":true}\n"
                .to_owned(),
            "{\"day\":\"yesterday\",\"tool\":\"x\",\"toolset\":\"core\",\"ok\":true}\n".to_owned(),
            "{\"day\":\"2026-12-03\",\"tool\":\"x\"}\n".to_owned(),
        ]
        .concat();
        let report = build_report(&contents, 7, 20_790, &catalog());
        assert!(report.contains("since 2026-11-27 UTC"), "{report}");
        assert!(report.contains("Total calls: 4 (1 failed)"), "{report}");
        assert!(
            report.contains("core               3 calls    2/2 tools used"),
            "{report}"
        );
        assert!(
            report.contains("insights           1 calls    1/1 tools used"),
            "{report}"
        );
        assert!(
            report.contains("audiences          0 calls    0/0 tools used"),
            "{report}"
        );
        assert!(
            report.contains("        2  list_campaigns (core)"),
            "{report}"
        );
        assert!(
            report.contains(
                "Toolsets with no use: audiences, catalogs, measurement, leads, business, automation, planning, official"
            ),
            "{report}"
        );
        assert!(
            report.contains("Suggestion: META_ADS_TOOLSETS=core,insights\n"),
            "{report}"
        );
    }

    #[test]
    fn report_always_keeps_core_and_handles_an_empty_log() {
        let contents = usage_line("2026-12-03", "list_insights", Toolset::Insights, true);
        let report = build_report(&contents, 30, 20_790, &catalog());
        assert!(
            report.contains("Suggestion: META_ADS_TOOLSETS=core,insights\n"),
            "{report}"
        );

        let empty = build_report("garbage\n\n", 30, 20_790, &catalog());
        assert!(empty.contains("No tool calls recorded"), "{empty}");
        assert!(!empty.contains("Suggestion"), "{empty}");
    }
}
