// SPDX-License-Identifier: AGPL-3.0-only

//! Local tool usage counter. Each tool call appends one short JSON line with the
//! UTC day, the tool name, its toolset and whether it succeeded, so the user can
//! find tools and toolsets they never use and turn them off with
//! `META_ADS_TOOLSETS`. Arguments, ids, accounts, tokens and messages are never
//! written, and nothing leaves the machine.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, TrySendError},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use crate::toolsets::Toolset;

pub(crate) const USAGE_LOG_ENV: &str = "META_ADS_USAGE_LOG";
/// Once the file reaches this size, recording stops (no rotation). The limit
/// is approximate: processes sharing the file do not lock it, and each checks
/// the size on its open descriptor just before its own write, so concurrent
/// writers can go past it by a few lines.
pub(crate) const MAX_USAGE_LOG_BYTES: u64 = 20 * 1024 * 1024;
/// The report reads at most this much of the file.
const MAX_REPORT_READ_BYTES: u64 = 25 * 1024 * 1024;
/// Lines waiting for the writer thread; when full, new lines are dropped.
const WRITE_QUEUE_LINES: usize = 1024;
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

/// Appends usage lines from one dedicated writer thread, so slow file I/O never
/// occupies Tokio's blocking pool nor holds up shutdown. Failures and dropped
/// lines are ignored and reported once at debug level.
#[derive(Debug)]
pub(crate) struct UsageLog {
    writer: Arc<Writer>,
    /// `None` when the writer thread could not start: lines are then dropped.
    queue: Option<SyncSender<String>>,
}

#[derive(Debug)]
struct Writer {
    path: PathBuf,
    failure_reported: AtomicBool,
}

impl UsageLog {
    pub(crate) fn new(path: PathBuf) -> Self {
        let writer = Arc::new(Writer {
            path,
            failure_reported: AtomicBool::new(false),
        });
        let (sender, receiver) = std::sync::mpsc::sync_channel::<String>(WRITE_QUEUE_LINES);
        let worker = Arc::clone(&writer);
        // The thread ends when the log (and with it the sender) is dropped; it
        // is never joined, so a stuck write cannot delay process exit.
        let queue = std::thread::Builder::new()
            .name("usage-log".to_owned())
            .spawn(move || {
                for line in receiver {
                    worker.write_line(&line);
                }
            })
            .map_err(|error| tracing::debug!(kind = ?error.kind(), "tool usage log disabled"))
            .ok()
            .map(|_| sender);
        Self { writer, queue }
    }

    /// Record one call without ever blocking the caller: the line is queued for
    /// the writer thread, or dropped when the queue is full.
    pub(crate) fn record(&self, tool: &str, toolset: Toolset, ok: bool) {
        let line = usage_line(&today_utc(), tool, toolset, ok);
        let Some(queue) = &self.queue else {
            return;
        };
        if let Err(TrySendError::Full(_)) = queue.try_send(line)
            && !self.writer.failure_reported.swap(true, Ordering::Relaxed)
        {
            tracing::debug!("tool usage log queue full; line dropped");
        }
    }

    #[cfg(test)]
    pub(crate) fn write_line(&self, line: &str) {
        self.writer.write_line(line);
    }
}

impl Writer {
    fn write_line(&self, line: &str) {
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

/// `O_NONBLOCK`, so opening a FIFO never waits for its other end. Linux uses
/// 0o4000 on its common architectures and the BSDs (macOS included) 0x0004;
/// elsewhere the pre-open check in [`open_regular`] is the only guard.
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "sparc",
        target_arch = "sparc64"
    ))
))]
const O_NONBLOCK: i32 = 0o4000;
#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(all(
    unix,
    not(any(
        all(
            any(target_os = "linux", target_os = "android"),
            not(any(
                target_arch = "mips",
                target_arch = "mips64",
                target_arch = "sparc",
                target_arch = "sparc64"
            ))
        ),
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))
))]
const O_NONBLOCK: i32 = 0;

fn not_a_regular_file() -> std::io::Error {
    std::io::Error::from(std::io::ErrorKind::InvalidInput)
}

/// Open `path` only if it is a regular file: a FIFO, device or directory is
/// refused before opening when visible, and always after opening by checking
/// the open descriptor itself (non-blocking on Unix, so a FIFO cannot hang).
fn open_regular(path: &Path, options: &mut OpenOptions) -> std::io::Result<File> {
    match std::fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Err(not_a_regular_file()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(O_NONBLOCK);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(not_a_regular_file())
    }
}

/// Append one whole line with a single write on an `O_APPEND` handle, so lines
/// from concurrent processes do not interleave. Stops at the (approximate)
/// size limit, checked on the open descriptor right before writing.
pub(crate) fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = open_regular(path, OpenOptions::new().create(true).append(true))?;
    if file.metadata()?.len() >= MAX_USAGE_LOG_BYTES {
        return Ok(());
    }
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

/// Days since 1970-01-01 for a civil date (inverse of [`civil_date`]).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Days since epoch for a real calendar date written exactly `YYYY-MM-DD`.
fn day_number(day: &str) -> Option<i64> {
    let bytes = day.as_bytes();
    let well_formed = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !well_formed {
        return None;
    }
    let year = day[0..4].parse::<i64>().ok()?;
    let month = day[5..7].parse::<i64>().ok()?;
    let date = day[8..10].parse::<i64>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&date) {
        return None;
    }
    let days = days_from_civil(year, month, date);
    // Rejects dates such as 2026-02-30 that would roll into the next month.
    (civil_date(days) == day).then_some(days)
}

#[cfg(test)]
fn valid_day(day: &str) -> bool {
    day_number(day).is_some()
}

/// Build the text report for the last `days` UTC days ending on `today_days`
/// (days since epoch); future days are ignored. `catalog` lists every tool name
/// per toolset: other names count only as unknown or retired. `log_full` says
/// the file reached its size limit, so later calls were not recorded.
pub(crate) fn build_report(
    contents: &str,
    days: u32,
    today_days: i64,
    catalog: &BTreeMap<Toolset, BTreeSet<String>>,
    log_full: bool,
) -> String {
    let since_days = today_days - i64::from(days.max(1)) + 1;
    let since = civil_date(since_days);
    let mut total = 0_u64;
    let mut failed = 0_u64;
    let mut unknown = 0_u64;
    let mut last_day: Option<i64> = None;
    let mut per_tool: BTreeMap<(Toolset, String), u64> = BTreeMap::new();
    for (day, record) in contents.lines().filter_map(|line| {
        let record = serde_json::from_str::<UsageRecord>(line).ok()?;
        let day = day_number(&record.day).filter(|day| *day <= today_days)?;
        Some((day, record))
    }) {
        last_day = last_day.max(Some(day));
        if day < since_days {
            continue;
        }
        let toolset = Toolset::ALL
            .into_iter()
            .find(|set| set.name() == record.toolset)
            .filter(|set| {
                catalog
                    .get(set)
                    .is_some_and(|tools| tools.contains(&record.tool))
            });
        let Some(toolset) = toolset else {
            unknown += 1;
            continue;
        };
        total += 1;
        if !record.ok {
            failed += 1;
        }
        *per_tool.entry((toolset, record.tool)).or_default() += 1;
    }

    let mut out = format!("Tool usage over the last {days} day(s) (since {since} UTC)\n");
    if log_full {
        let full_since = last_day.map_or_else(|| "an unknown day".to_owned(), civil_date);
        out.push_str(&format!(
            "Warning: the usage log reached its size limit (log full since about {full_since}); later calls were not recorded, so this report is incomplete.\n"
        ));
    }
    if unknown > 0 {
        out.push_str(&format!("Unknown or retired tools: {unknown} calls\n"));
    }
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
        if log_full {
            out.push_str(
                "No META_ADS_TOOLSETS suggestion: the log is full, so recent use is missing.\n",
            );
            return out;
        }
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
    let (contents, log_full) = match read_log(&path) {
        Ok(Some((contents, size))) => (contents, size >= MAX_USAGE_LOG_BYTES),
        Ok(None) => (String::new(), false),
        Err(error) => {
            return Err(format!(
                "cannot read the usage log at {}: {}",
                path.display(),
                error.kind()
            ));
        }
    };
    let catalog = crate::server::tool_catalog_by_toolset();
    let report = build_report(&contents, days, days_since_epoch_now(), &catalog, log_full);
    Ok(format!("Usage log: {}\n{report}", path.display()))
}

/// Read at most [`MAX_REPORT_READ_BYTES`] of a regular file, with its full size.
/// `None` when the file does not exist.
fn read_log(path: &Path) -> std::io::Result<Option<(String, u64)>> {
    let file = match open_regular(path, OpenOptions::new().read(true)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let size = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.take(MAX_REPORT_READ_BYTES).read_to_end(&mut bytes)?;
    Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), size)))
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
        assert!(log.writer.failure_reported.load(Ordering::Relaxed));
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
        let report = build_report(&contents, 7, 20_790, &catalog(), false);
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
        let report = build_report(&contents, 30, 20_790, &catalog(), false);
        assert!(
            report.contains("Suggestion: META_ADS_TOOLSETS=core,insights\n"),
            "{report}"
        );

        let empty = build_report("garbage\n\n", 30, 20_790, &catalog(), false);
        assert!(empty.contains("No tool calls recorded"), "{empty}");
        assert!(!empty.contains("Suggestion"), "{empty}");
    }

    #[test]
    fn report_window_uses_real_dates_and_ignores_future_days() {
        assert!(valid_day("2024-02-29"));
        for bad in [
            "2023-02-29",
            "2026-02-30",
            "2026-13-01",
            "2026-00-10",
            "2026-12-00",
            "2026-12-32",
            "2026-1-03",
        ] {
            assert!(!valid_day(bad), "{bad}");
        }
        let contents = [
            usage_line("2026-12-03", "list_campaigns", Toolset::Core, true),
            usage_line("2026-11-27", "list_ads", Toolset::Core, true),
            // Before the 7-day window, in the future, or not a real date.
            usage_line("2026-11-26", "list_ads", Toolset::Core, true),
            usage_line("2026-12-04", "list_ads", Toolset::Core, true),
            usage_line("2999-01-01", "list_ads", Toolset::Core, true),
            usage_line("2026-11-31", "list_ads", Toolset::Core, true),
            usage_line("2026-02-30", "list_ads", Toolset::Core, true),
        ]
        .concat();
        let report = build_report(&contents, 7, 20_790, &catalog(), false);
        assert!(report.contains("Total calls: 2 (0 failed)"), "{report}");
        assert!(!report.contains("Unknown or retired"), "{report}");
    }

    #[test]
    fn report_counts_unknown_or_retired_tools_without_naming_them() {
        let contents = [
            usage_line("2026-12-03", "list_campaigns", Toolset::Core, true),
            usage_line("2026-12-03", "retired_tool_name", Toolset::Core, true),
            // A real tool under the wrong toolset is not in the catalog either.
            usage_line("2026-12-03", "list_insights", Toolset::Core, true),
            "{\"day\":\"2026-12-03\",\"tool\":\"x\",\"toolset\":\"whatsapp\",\"ok\":true}\n"
                .to_owned(),
        ]
        .concat();
        let report = build_report(&contents, 7, 20_790, &catalog(), false);
        assert!(report.contains("Total calls: 1 (0 failed)"), "{report}");
        assert!(
            report.contains("Unknown or retired tools: 3 calls"),
            "{report}"
        );
        assert!(!report.contains("retired_tool_name"), "{report}");
        assert!(!report.contains("whatsapp"), "{report}");
        assert!(
            report.contains("core               1 calls    1/2 tools used"),
            "{report}"
        );

        let only_unknown = build_report(
            &usage_line("2026-12-03", "gone", Toolset::Core, true),
            7,
            20_790,
            &catalog(),
            false,
        );
        assert!(
            only_unknown.contains("Unknown or retired tools: 1 calls"),
            "{only_unknown}"
        );
        assert!(
            only_unknown.contains("No tool calls recorded"),
            "{only_unknown}"
        );
    }

    #[test]
    fn full_log_report_warns_and_makes_no_toolset_suggestion() {
        let contents = [
            usage_line("2026-11-30", "list_campaigns", Toolset::Core, true),
            usage_line("2026-12-01", "list_campaigns", Toolset::Core, true),
        ]
        .concat();
        let report = build_report(&contents, 7, 20_790, &catalog(), true);
        assert!(
            report.contains("log full since about 2026-12-01"),
            "{report}"
        );
        assert!(report.contains("later calls were not recorded"), "{report}");
        assert!(!report.contains("Suggestion:"), "{report}");
        assert!(!report.contains("META_ADS_TOOLSETS="), "{report}");

        let not_full = build_report(&contents, 7, 20_790, &catalog(), false);
        assert!(!not_full.contains("log full"), "{not_full}");
        assert!(
            not_full.contains("Suggestion: META_ADS_TOOLSETS=core\n"),
            "{not_full}"
        );
    }

    #[test]
    fn read_log_reports_size_and_detects_a_full_file() {
        let dir = temp_dir("read");
        let path = dir.join("usage.jsonl");
        assert!(read_log(&path).unwrap().is_none());
        std::fs::write(
            &path,
            usage_line("2026-12-03", "list_ads", Toolset::Core, true),
        )
        .unwrap();
        let (contents, size) = read_log(&path).unwrap().unwrap();
        assert_eq!(contents.len() as u64, size);
        assert!(size < MAX_USAGE_LOG_BYTES);

        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(MAX_USAGE_LOG_BYTES).unwrap();
        drop(file);
        let (_, size) = read_log(&path).unwrap().unwrap();
        assert!(size >= MAX_USAGE_LOG_BYTES);

        // A directory at the path is refused.
        let folder = dir.join("folder.jsonl");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(read_log(&folder).is_err());
        assert!(append_line(&folder, "{}\n").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Run `work` on its own thread and fail the test if it blocks.
    #[cfg(unix)]
    fn finishes_quickly<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(work());
        });
        wait.recv_timeout(std::time::Duration::from_secs(5))
            .expect("usage log I/O must not block on a FIFO or device")
    }

    #[cfg(unix)]
    #[test]
    fn fifo_and_device_paths_are_refused_without_blocking() {
        let dir = temp_dir("fifo");
        let fifo = dir.join("usage.jsonl");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        for path in [fifo, PathBuf::from("/dev/null")] {
            let append_path = path.clone();
            let appended = finishes_quickly(move || append_line(&append_path, "{}\n"));
            assert!(appended.is_err(), "{}", path.display());
            let read_path = path.clone();
            let read = finishes_quickly(move || read_log(&read_path).map(|_| ()));
            assert!(read.is_err(), "{}", path.display());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn record_queues_lines_for_the_writer_thread() {
        let dir = temp_dir("record");
        let path = dir.join("usage.jsonl");
        let log = UsageLog::new(path.clone());
        log.record("list_ads", Toolset::Core, true);
        log.record("list_insights", Toolset::Insights, false);
        let started = std::time::Instant::now();
        loop {
            let contents = std::fs::read_to_string(&path).unwrap_or_default();
            if contents.lines().count() == 2 {
                assert!(contents.contains("\"tool\":\"list_insights\""));
                break;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "{contents}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(log);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn record_drops_lines_when_the_queue_is_full_without_blocking() {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<String>(2);
        let log = UsageLog {
            writer: Arc::new(Writer {
                path: PathBuf::from("unused"),
                failure_reported: AtomicBool::new(false),
            }),
            queue: Some(sender),
        };
        let started = std::time::Instant::now();
        for _ in 0..5 {
            log.record("list_ads", Toolset::Core, true);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(receiver.try_iter().count(), 2);
        assert!(log.writer.failure_reported.load(Ordering::Relaxed));
    }
}
