use std::cell::Cell;
use std::cmp::Ordering as CmpOrdering;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows::core::{w, PCWSTR};

use crate::config::{UpdateChannel, UpdateSource};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/Young-ZJ66/KeyLume/releases";
const OFFICIAL_BASE_URL: &str = "https://github.com/Young-ZJ66/KeyLume";
const GITEE_RELEASES_API: &str = "https://gitee.com/api/v5/repos/young-zj66/keylume/releases";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_CHECKSUM_BYTES: usize = 64 * 1024;
const MAX_DOWNLOAD_BYTES: usize = 100 * 1024 * 1024;
const MAX_PORTABLE_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
pub const AUTO_CHECK_DELAY_SECS: u64 = 8;
const AUTO_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
const AUTO_RETRY_INTERVAL_SECS: u64 = 6 * 60 * 60;
const GITHUB_DOWNLOAD_PREFIX: &str = "/young-zj66/keylume/releases/download/";
const GITEE_DOWNLOAD_PREFIX: &str = "/young-zj66/keylume/releases/download/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    Installer,
    Portable,
}

impl UpdateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateKind::Installer => "installer",
            UpdateKind::Portable => "portable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "installer" => Some(UpdateKind::Installer),
            "portable" => Some(UpdateKind::Portable),
            _ => None,
        }
    }

    fn asset_name(self, version: &str) -> String {
        match self {
            UpdateKind::Installer => format!("KeyLume-{version}-setup.exe"),
            UpdateKind::Portable => format!("KeyLume-{version}-portable.zip"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateStatus {
    #[default]
    UpToDate,
    Checking,
    Available {
        version: String,
    },
    Downloading {
        version: String,
        percent: u32,
    },
    DownloadFailed {
        version: String,
    },
    ReadyInstall {
        version: String,
    },
    ReadyPortable {
        version: String,
    },
}

impl UpdateStatus {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            UpdateStatus::Checking | UpdateStatus::Downloading { .. }
        )
    }
}

#[derive(Debug, Clone)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: String,
    pub is_prerelease: bool,
    pub setup: Option<ReleaseAsset>,
    pub portable: Option<ReleaseAsset>,
    pub checksum: Option<ReleaseAsset>,
}

#[derive(Debug, Clone)]
pub struct UpdateOffer {
    pub version: String,
    pub kind: UpdateKind,
    pub asset: ReleaseAsset,
    pub checksum: ReleaseAsset,
    /// Source the offer was discovered on; downloads must stay on it.
    pub source: UpdateSource,
}

#[derive(Debug, Clone)]
pub struct DownloadResult {
    pub version: String,
    pub kind: UpdateKind,
    pub path: PathBuf,
    pub archive: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum CheckOutcome {
    UpToDate,
    Available(UpdateOffer),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingUpdate {
    pub version: String,
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub archive: Option<String>,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateStateFile {
    #[serde(default)]
    pub last_checked_unix: u64,
    #[serde(default)]
    pub last_failed_unix: u64,
    #[serde(default)]
    pub pending: Option<PendingUpdate>,
}

pub fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("KeyLume")
}

pub fn updates_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("KeyLume")
        .join("updates")
}

pub fn state_path() -> PathBuf {
    appdata_dir().join("update-state.json")
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_state() -> UpdateStateFile {
    fs::read_to_string(state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<UpdateStateFile>(&text).ok())
        .unwrap_or_default()
}

pub fn save_state(state: &UpdateStateFile) {
    let dir = appdata_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = state_path();
    let tmp = path.with_extension("json.tmp");
    let Ok(bytes) = serde_json::to_vec_pretty(state) else {
        return;
    };
    if fs::write(&tmp, &bytes).is_ok() {
        let _ = fs::remove_file(&path);
        let _ = fs::rename(&tmp, &path);
    }
}

/// Seconds until the next automatic update check.
pub fn next_auto_check_delay(state: &UpdateStateFile, now: u64) -> u64 {
    if state.pending.is_some() {
        return AUTO_CHECK_INTERVAL_SECS;
    }
    if state.last_failed_unix > state.last_checked_unix {
        let due = state.last_failed_unix + AUTO_RETRY_INTERVAL_SECS;
        if due <= now {
            AUTO_CHECK_DELAY_SECS
        } else {
            due - now
        }
    } else if state.last_checked_unix > 0 {
        let due = state.last_checked_unix + AUTO_CHECK_INTERVAL_SECS;
        if due <= now {
            AUTO_CHECK_DELAY_SECS
        } else {
            due - now
        }
    } else {
        AUTO_CHECK_DELAY_SECS
    }
}

fn parse_https_host_path(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(':')
        || authority.contains('[')
        || authority.contains(']')
        || authority.chars().any(|c| c.is_ascii_whitespace())
        || path.chars().any(|c| c.is_ascii_whitespace())
    {
        return None;
    }
    Some((authority, path))
}

fn ipv4_is_forbidden(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_documentation()
        || (o[0] == 100 && (64..128).contains(&o[1]))
        || o[0] >= 240
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
}

fn ipv6_is_forbidden(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return ipv4_is_forbidden(v4);
    }
    let seg = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00
        || (seg[0] & 0xffc0) == 0xfe80
        || (seg[0] & 0xffc0) == 0xfec0
        || (seg[0] == 0x2001 && seg[1] == 0x0db8)
        || (seg[0] == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0)
}

fn ip_is_forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => ipv4_is_forbidden(v4),
        IpAddr::V6(v6) => ipv6_is_forbidden(v6),
    }
}

fn host_is_forbidden(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower == "0.0.0.0"
    {
        return true;
    }
    match lower.parse::<IpAddr>() {
        Ok(ip) => ip_is_forbidden(ip),
        Err(_) => false,
    }
}

/// Hosts the two supported update sources are allowed to redirect to. Every
/// other host must resolve to a public address before a request is made.
fn host_is_official(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower == "github.com"
        || lower == "objects.githubusercontent.com"
        || lower == "release-assets.githubusercontent.com"
        || lower == "gitee.com"
        || lower == "foruda.gitee.com"
}

/// Validate any HTTPS URL used for update traffic: HTTPS only, no credentials
/// or explicit port, and never loopback/private/reserved hosts. Official
/// GitHub/Gitee hosts are allow-listed; any other host must resolve only to
/// public addresses.
pub fn validate_public_https_url(url: &str) -> bool {
    let Some((host, _)) = parse_https_host_path(url) else {
        return false;
    };
    if host_is_forbidden(host) {
        return false;
    }
    if host_is_official(host) {
        return true;
    }
    host_resolves_public(host)
}

/// Resolve a host and reject any address in loopback, private, link-local or
/// reserved ranges before a request is made.
fn host_resolves_public(host: &str) -> bool {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !ip_is_forbidden(ip);
    }
    let Ok(addrs) = (host, 443u16).to_socket_addrs() else {
        return false;
    };
    let mut any = false;
    for addr in addrs {
        any = true;
        if ip_is_forbidden(addr.ip()) {
            return false;
        }
    }
    any
}

/// Validate a fixed update-service URL (API endpoint or Atom feed). HTTPS
/// only, no credentials or explicit port, never loopback/private/reserved
/// hosts.
fn validate_update_service_url(url: &str) -> bool {
    let Some((host, _)) = parse_https_host_path(url) else {
        return false;
    };
    !host_is_forbidden(host) && host_is_official(host)
}

/// Download URLs must be HTTPS, use the allow-listed update hosts for the
/// selected source and never target loopback, private or reserved hosts.
pub fn validate_download_url(url: &str) -> bool {
    let Some((host, path)) = parse_https_host_path(url) else {
        return false;
    };
    if host_is_forbidden(host) {
        return false;
    }
    if host.eq_ignore_ascii_case("github.com") {
        return path
            .to_ascii_lowercase()
            .starts_with(GITHUB_DOWNLOAD_PREFIX);
    }
    if host.eq_ignore_ascii_case("gitee.com") {
        let lower = path.to_ascii_lowercase();
        return lower.starts_with(GITEE_DOWNLOAD_PREFIX)
            || lower.starts_with("/young-zj66/keylume/attach_files/");
    }
    host.eq_ignore_ascii_case("objects.githubusercontent.com")
        || host.eq_ignore_ascii_case("release-assets.githubusercontent.com")
        || host.eq_ignore_ascii_case("foruda.gitee.com")
}

/// Download URL validator bound to the selected update source. The package and
/// checksum must come from the same source that advertised them: GitHub offers
/// never download from Gitee and vice versa.
fn validate_source_download_url(source: UpdateSource, url: &str) -> bool {
    let Some((host, _)) = parse_https_host_path(url) else {
        return false;
    };
    if host_is_forbidden(host) || !validate_download_url(url) {
        return false;
    }
    let github_host = host.eq_ignore_ascii_case("github.com")
        || host.eq_ignore_ascii_case("objects.githubusercontent.com")
        || host.eq_ignore_ascii_case("release-assets.githubusercontent.com");
    let gitee_host =
        host.eq_ignore_ascii_case("gitee.com") || host.eq_ignore_ascii_case("foruda.gitee.com");
    match source {
        UpdateSource::GitHub => github_host,
        UpdateSource::Gitee => gitee_host,
    }
}

pub fn validate_release_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    rest.eq_ignore_ascii_case("github.com/Young-ZJ66/KeyLume/releases")
        || rest
            .to_ascii_lowercase()
            .starts_with("github.com/young-zj66/keylume/releases/")
}

fn normalize_version(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).trim().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedVersion {
    core: [u32; 3],
    pre: Vec<String>,
}

impl ParsedVersion {
    fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

fn compare_prerelease_id(a: &str, b: &str) -> CmpOrdering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => CmpOrdering::Less,
        (Err(_), Ok(_)) => CmpOrdering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

impl Ord for ParsedVersion {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        let core = self.core.cmp(&other.core);
        if core != CmpOrdering::Equal {
            return core;
        }
        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => CmpOrdering::Equal,
            (true, false) => CmpOrdering::Greater,
            (false, true) => CmpOrdering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                    let ord = compare_prerelease_id(a, b);
                    if ord != CmpOrdering::Equal {
                        return ord;
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        }
    }
}

impl PartialOrd for ParsedVersion {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

fn parse_version(version: &str) -> Option<ParsedVersion> {
    let trimmed = version.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next()?;
    let (core_str, pre_str) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let mut core = [0u32; 3];
    let mut parts = core_str.split('.');
    for slot in &mut core {
        match parts.next() {
            Some(part) if !part.is_empty() => *slot = part.parse().ok()?,
            Some(_) => return None,
            None => break,
        }
    }
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre_str {
        Some(pre) => {
            let identifiers: Vec<&str> = pre.split('.').collect();
            if identifiers.is_empty() || identifiers.iter().any(|part| part.is_empty()) {
                return None;
            }
            identifiers.into_iter().map(str::to_string).collect()
        }
        None => Vec::new(),
    };
    Some(ParsedVersion { core, pre })
}

pub fn is_prerelease_version(version: &str) -> bool {
    match parse_version(version) {
        Some(parsed) => parsed.is_prerelease(),
        None => version.trim().trim_start_matches(['v', 'V']).contains('-'),
    }
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Selects the best release for the chosen channel that is newer than
/// `current`. Stable ignores prereleases; preview considers every published
/// release (including rc/alpha/beta versions) and picks the highest version.
pub fn select_release<'a>(
    releases: &'a [ReleaseInfo],
    channel: UpdateChannel,
    current: &str,
) -> Option<&'a ReleaseInfo> {
    let mut best: Option<&ReleaseInfo> = None;
    for release in releases {
        if channel == UpdateChannel::Stable && release.is_prerelease {
            continue;
        }
        if !is_newer_version(&release.version, current) {
            continue;
        }
        match best {
            None => best = Some(release),
            Some(current_best) => {
                let newer = match (
                    parse_version(&release.version),
                    parse_version(&current_best.version),
                ) {
                    (Some(a), Some(b)) => a > b,
                    _ => false,
                };
                if newer {
                    best = Some(release);
                }
            }
        }
    }
    best
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn xml_unescape(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn is_safe_release_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

fn atom_entry_tag(entry: &str) -> Option<String> {
    let mut rest = entry;
    while let Some(pos) = rest.find("<link") {
        let after = &rest[pos..];
        let end = after.find('>')?;
        let tag = &after[..=end];
        if tag.contains("rel=\"alternate\"") {
            if let Some(href_pos) = tag.find("href=\"") {
                let value = &tag[href_pos + 6..];
                if let Some(q) = value.find('"') {
                    let href = xml_unescape(&value[..q]);
                    if let Some(found) = href.split("/releases/tag/").nth(1) {
                        let found = found.split(['?', '#']).next().unwrap_or(found).trim();
                        if is_safe_release_tag(found) {
                            return Some(found.to_string());
                        }
                        // The feed explicitly names an unsafe tag: skip the
                        // entry instead of falling back to its id.
                        return None;
                    }
                }
            }
        }
        rest = &after[end..];
    }
    // Fallback: tag:github.com,2008:Repository/<id>/<tag>
    if let Some(start) = entry.find("<id>") {
        let after = &entry[start + 4..];
        if let Some(end) = after.find("</id>") {
            let id = xml_unescape(after[..end].trim());
            if let Some(tag) = id.rsplit('/').next() {
                if is_safe_release_tag(tag) {
                    return Some(tag.to_string());
                }
            }
        }
    }
    None
}

/// Parse the GitHub Releases Atom feed. Unlike the REST API this endpoint is
/// served by github.com itself, has no API rate limit, and lists prereleases
/// alongside stable releases. Asset filenames are deterministic for a tag, so
/// download URLs are constructed against `download_base`.
fn parse_atom_feed(xml: &str, download_base: &str) -> Vec<ReleaseInfo> {
    let mut releases = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<entry") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let body_start = open_end + 1;
        let Some(close) = after[body_start..].find("</entry>") else {
            break;
        };
        let entry = &after[body_start..body_start + close];
        rest = &after[body_start + close + "</entry>".len()..];
        let Some(tag) = atom_entry_tag(entry) else {
            continue;
        };
        let version = normalize_version(&tag);
        if parse_version(&version).is_none() {
            continue;
        }
        let is_prerelease = is_prerelease_version(&version);
        let asset = |name: String| ReleaseAsset {
            url: format!("{download_base}/releases/download/{tag}/{name}"),
            name,
            size: 0,
        };
        releases.push(ReleaseInfo {
            version: version.clone(),
            is_prerelease,
            setup: Some(asset(UpdateKind::Installer.asset_name(&version))),
            portable: Some(asset(UpdateKind::Portable.asset_name(&version))),
            checksum: Some(asset("SHA256SUMS.txt".to_string())),
        });
    }
    releases
}

fn read_releases_atom(feed_base: &str, download_base: &str) -> Result<Vec<ReleaseInfo>, String> {
    let feed_url = format!("{feed_base}/releases.atom");
    if !validate_update_service_url(&feed_url) {
        return Err("不安全的更新源地址".to_string());
    }
    let cancel = AtomicBool::new(false);
    let mut body = Vec::new();
    http_get(
        &feed_url,
        MAX_RESPONSE_BYTES,
        &cancel,
        validate_update_service_url,
        |_| {},
        |chunk| {
            body.extend_from_slice(chunk);
            if body.len() > MAX_RESPONSE_BYTES {
                Err("更新源响应过大".to_string())
            } else {
                Ok(())
            }
        },
    )?;
    let xml = String::from_utf8_lossy(&body);
    if !xml.contains("<feed") {
        return Err("更新源不是有效的 Atom 源".to_string());
    }
    Ok(parse_atom_feed(&xml, download_base))
}

/// Read releases from the Gitee v5 API. Gitee exposes no Atom feed, so the
/// JSON release list is used; only release attachments are considered, never
/// the auto-generated `archive/refs/tags/*.zip|tar.gz` archives.
fn parse_gitee_releases(body: &[u8]) -> Result<Vec<ReleaseInfo>, String> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("解析 Gitee 更新响应失败: {e}"))?;
    let mut releases = Vec::new();
    let Some(items) = value.as_array() else {
        return Err("Gitee 更新响应格式无效".to_string());
    };
    for item in items {
        let Some(tag) = item
            .get("tag_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|tag| is_safe_release_tag(tag))
        else {
            continue;
        };
        let version = normalize_version(tag);
        if parse_version(&version).is_none() {
            continue;
        }
        let is_prerelease = item
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || is_prerelease_version(&version);
        let assets: Vec<ReleaseAsset> = item
            .get("assets")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let name = item.get("name")?.as_str()?.trim().to_string();
                        let url = item
                            .get("browser_download_url")?
                            .as_str()?
                            .trim()
                            .to_string();
                        // Gitee appends auto-generated source archives to every
                        // release; they are not update packages.
                        if url.contains("/archive/refs/tags/") || !is_safe_asset_name(&name) {
                            return None;
                        }
                        Some(ReleaseAsset { name, url, size: 0 })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let find = |name: String| {
            assets
                .iter()
                .find(|asset| asset.name.eq_ignore_ascii_case(&name))
                .cloned()
        };
        releases.push(ReleaseInfo {
            version: version.clone(),
            is_prerelease,
            setup: find(UpdateKind::Installer.asset_name(&version)),
            portable: find(UpdateKind::Portable.asset_name(&version)),
            checksum: find("SHA256SUMS.txt".to_string()),
        });
    }
    Ok(releases)
}

fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn read_releases_gitee() -> Result<Vec<ReleaseInfo>, String> {
    let api_url = format!("{GITEE_RELEASES_API}?per_page=30&direction=desc");
    if !validate_update_service_url(&api_url) {
        return Err("不安全的更新源地址".to_string());
    }
    let cancel = AtomicBool::new(false);
    let mut body = Vec::new();
    http_get(
        &api_url,
        MAX_RESPONSE_BYTES,
        &cancel,
        validate_update_service_url,
        |_| {},
        |chunk| {
            body.extend_from_slice(chunk);
            if body.len() > MAX_RESPONSE_BYTES {
                Err("更新源响应过大".to_string())
            } else {
                Ok(())
            }
        },
    )?;
    parse_gitee_releases(&body)
}

/// Checks published releases for an update matching `kind` and `channel`.
/// GitHub is read through its Atom feed (no REST API / API rate limit); Gitee
/// through its v5 release API. Unavailable assets or network/host problems
/// are treated as up to date by the caller.
pub fn check_for_update(
    kind: UpdateKind,
    channel: UpdateChannel,
    source: UpdateSource,
) -> Result<CheckOutcome, String> {
    let releases = match source {
        UpdateSource::GitHub => read_releases_atom(OFFICIAL_BASE_URL, OFFICIAL_BASE_URL)?,
        UpdateSource::Gitee => read_releases_gitee()?,
    };
    let Some(info) = select_release(&releases, channel, CURRENT_VERSION) else {
        return Ok(CheckOutcome::UpToDate);
    };
    let asset = match kind {
        UpdateKind::Installer => info.setup.clone(),
        UpdateKind::Portable => info.portable.clone(),
    };
    let (Some(asset), Some(checksum)) = (asset, info.checksum.clone()) else {
        return Ok(CheckOutcome::UpToDate);
    };
    Ok(CheckOutcome::Available(UpdateOffer {
        version: info.version.clone(),
        kind,
        asset,
        checksum,
        source,
    }))
}

pub fn can_auto_download(offer: &UpdateOffer) -> bool {
    let dir = updates_dir();
    let _ = fs::create_dir_all(&dir);
    let Some(free) = crate::platform::disk_free_bytes(&dir) else {
        return true;
    };
    let required = (offer.asset.size.max(1) * 3).max(200 * 1024 * 1024);
    free >= required
}

fn resolve_redirect(base_host: &str, location: &str) -> Option<String> {
    let loc = location.trim();
    if loc.starts_with("https://") {
        Some(loc.to_string())
    } else if loc.starts_with('/') {
        Some(format!("https://{base_host}{loc}"))
    } else {
        None
    }
}

fn http_get(
    url: &str,
    max_bytes: usize,
    cancel: &AtomicBool,
    validate: impl Fn(&str) -> bool,
    mut on_total: impl FnMut(Option<u64>),
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut current = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::SeqCst) {
            return Err("已取消".to_string());
        }
        if !validate(&current) {
            return Err("不安全的更新地址".to_string());
        }
        let (host, path) = parse_https_host_path(&current).ok_or("更新地址格式无效")?;
        let host_wide = crate::platform::wide_null(host);
        let path_wide = crate::platform::wide_null(path);

        unsafe {
            let session = WinHttpOpen(
                w!("KeyLume"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if session.is_null() {
                return Err("WinHttpOpen 失败".to_string());
            }
            let session = WinHttpHandle(session);
            let _ = WinHttpSetTimeouts(session.0, 6000, 6000, 10000, 15000);

            let connect = WinHttpConnect(
                session.0,
                PCWSTR(host_wide.as_ptr()),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            );
            if connect.is_null() {
                return Err("无法连接更新服务器".to_string());
            }
            let connect = WinHttpHandle(connect);

            let request = WinHttpOpenRequest(
                connect.0,
                w!("GET"),
                PCWSTR(path_wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if request.is_null() {
                return Err("创建下载请求失败".to_string());
            }
            let request = WinHttpHandle(request);

            let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            let _ = WinHttpSetOption(
                Some(request.0 as *const c_void),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(std::slice::from_raw_parts(
                    &policy as *const u32 as *const u8,
                    size_of::<u32>(),
                )),
            );

            let headers: Vec<u16> =
                format!("User-Agent: KeyLume/{CURRENT_VERSION}\r\nAccept: */*\r\n")
                    .encode_utf16()
                    .collect();
            WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)
                .map_err(|e| format!("发送下载请求失败: {e}"))?;
            WinHttpReceiveResponse(request.0, ptr::null_mut())
                .map_err(|e| format!("接收下载响应失败: {e}"))?;

            let mut status = 0u32;
            let mut status_len = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut status_len,
                ptr::null_mut(),
            )
            .map_err(|e| format!("读取下载状态码失败: {e}"))?;

            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let mut buf = [0u16; 2048];
                let mut len = (buf.len() * 2) as u32;
                WinHttpQueryHeaders(
                    request.0,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    Some(buf.as_mut_ptr() as *mut c_void),
                    &mut len,
                    ptr::null_mut(),
                )
                .map_err(|e| format!("读取重定向地址失败: {e}"))?;
                let n = ((len as usize) / 2).min(buf.len());
                let text = String::from_utf16_lossy(&buf[..n]);
                let location = text.trim_end_matches('\0').trim();
                current =
                    resolve_redirect(host, location).ok_or("更新服务器返回了无效的重定向地址")?;
                continue;
            }
            if status != 200 {
                return Err(format!("下载返回 HTTP {status}"));
            }
            let mut content_length = 0u32;
            let mut content_length_size = size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut content_length as *mut u32 as *mut c_void),
                &mut content_length_size,
                ptr::null_mut(),
            )
            .is_ok()
                && content_length > 0
            {
                on_total(Some(content_length as u64));
            }

            let mut total = 0usize;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return Err("已取消".to_string());
                }
                let mut available = 0u32;
                WinHttpQueryDataAvailable(request.0, &mut available)
                    .map_err(|e| format!("读取下载数据失败: {e}"))?;
                if available == 0 {
                    break;
                }
                let chunk = available.min(64 * 1024);
                let mut buffer = vec![0u8; chunk as usize];
                let mut read = 0u32;
                WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr() as *mut c_void,
                    chunk,
                    &mut read,
                )
                .map_err(|e| format!("读取下载内容失败: {e}"))?;
                if read == 0 {
                    break;
                }
                total += read as usize;
                if total > max_bytes {
                    return Err("下载内容过大".to_string());
                }
                sink(&buffer[..read as usize])?;
            }
            return Ok(());
        }
    }
    Err("重定向次数过多".to_string())
}

pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim_start();
        let name = rest.strip_prefix('*').unwrap_or(rest).trim();
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && name.eq_ignore_ascii_case(filename)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn safe_asset_filename(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
    {
        return Err("更新文件名无效".to_string());
    }
    Ok(name)
}

fn extract_portable_zip(zip_path: &Path, staging: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("打开便携包失败: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("解析便携包失败: {e}"))?;
    let mut seen_exe = false;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取便携包条目失败: {e}"))?;
        let raw = entry
            .name()
            .map_err(|e| format!("读取便携包条目名失败: {e}"))?
            .replace('\\', "/");
        if entry.is_dir() {
            continue;
        }
        let rel = raw.strip_prefix("KeyLume/").unwrap_or(&raw);
        if !matches!(
            rel,
            "keylume.exe" | "LICENSE" | "README.md" | "portable.flag"
        ) {
            return Err(format!("便携包包含未知文件: {raw}"));
        }
        if entry.size() > MAX_PORTABLE_FILE_BYTES {
            return Err("便携包文件过大".to_string());
        }
        let out_path = staging.join(rel);
        let mut out = File::create(&out_path).map_err(|e| format!("写入便携包文件失败: {e}"))?;
        let mut limited = (&mut entry).take(MAX_PORTABLE_FILE_BYTES + 1);
        let copied =
            std::io::copy(&mut limited, &mut out).map_err(|e| format!("解压便携包失败: {e}"))?;
        if copied > MAX_PORTABLE_FILE_BYTES {
            return Err("便携包文件过大".to_string());
        }
        if rel == "keylume.exe" {
            seen_exe = true;
        }
    }
    if !seen_exe || !staging.join("keylume.exe").is_file() {
        return Err("便携包缺少主程序".to_string());
    }
    Ok(())
}

pub fn download_update(
    offer: &UpdateOffer,
    mut progress: impl FnMut(u32),
    cancel: &AtomicBool,
) -> Result<DownloadResult, String> {
    let dir = updates_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建更新目录失败: {e}"))?;

    let validate = |url: &str| validate_source_download_url(offer.source, url);
    let mut sums = Vec::new();
    http_get(
        &offer.checksum.url,
        MAX_CHECKSUM_BYTES,
        cancel,
        validate,
        |_| {},
        |chunk| {
            sums.extend_from_slice(chunk);
            if sums.len() > MAX_CHECKSUM_BYTES {
                Err("校验文件过大".to_string())
            } else {
                Ok(())
            }
        },
    )?;
    let expected = parse_sha256sums(&String::from_utf8_lossy(&sums), &offer.asset.name)
        .ok_or_else(|| "校验文件中未找到更新包".to_string())?;

    let file_name = safe_asset_filename(&offer.asset.name)?;
    let final_path = dir.join(file_name);
    let part_path = dir.join(format!("{file_name}.part"));
    let _ = fs::remove_file(&part_path);
    let mut file = File::create(&part_path).map_err(|e| format!("创建更新文件失败: {e}"))?;
    // Atom feeds do not carry asset sizes; use the download response's
    // Content-Length header when available for accurate progress.
    let expected_size = Cell::new(offer.asset.size);
    let mut written = 0u64;
    let mut last_pct = 0u32;
    let result = http_get(
        &offer.asset.url,
        MAX_DOWNLOAD_BYTES,
        cancel,
        validate,
        |total| {
            if let Some(total) = total {
                expected_size.set(total);
            }
        },
        |chunk| {
            if written + chunk.len() as u64 > MAX_DOWNLOAD_BYTES as u64 {
                return Err("更新包过大".to_string());
            }
            file.write_all(chunk)
                .map_err(|e| format!("写入更新包失败: {e}"))?;
            written += chunk.len() as u64;
            let expected = expected_size.get();
            let pct = (written.min(expected) * 90)
                .checked_div(expected)
                .unwrap_or(0) as u32;
            let pct = pct.min(90);
            if pct != last_pct {
                last_pct = pct;
                progress(pct);
            }
            Ok(())
        },
    );
    drop(file);
    if let Err(e) = result {
        let _ = fs::remove_file(&part_path);
        return Err(e);
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_file(&part_path);
        return Err("已取消".to_string());
    }
    if written == 0 {
        let _ = fs::remove_file(&part_path);
        return Err("更新包为空".to_string());
    }
    let actual = sha256_file(&part_path)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        let _ = fs::remove_file(&part_path);
        return Err("更新包 SHA256 校验失败".to_string());
    }
    let _ = fs::remove_file(&final_path);
    fs::rename(&part_path, &final_path).map_err(|e| format!("保存更新包失败: {e}"))?;
    progress(92);

    match offer.kind {
        UpdateKind::Installer => {
            progress(100);
            Ok(DownloadResult {
                version: offer.version.clone(),
                kind: offer.kind,
                path: final_path,
                archive: None,
            })
        }
        UpdateKind::Portable => {
            let staging = dir.join(format!("portable-{}", offer.version));
            if staging.exists() {
                let _ = fs::remove_dir_all(&staging);
            }
            fs::create_dir_all(&staging).map_err(|e| format!("创建便携更新目录失败: {e}"))?;
            if let Err(e) = extract_portable_zip(&final_path, &staging) {
                let _ = fs::remove_dir_all(&staging);
                let _ = fs::remove_file(&final_path);
                return Err(e);
            }
            progress(100);
            Ok(DownloadResult {
                version: offer.version.clone(),
                kind: offer.kind,
                path: staging,
                archive: Some(final_path),
            })
        }
    }
}

/// Applies a staged portable update from `--portable-apply` helper mode:
/// `--portable-apply <staging_dir> <app_dir> <old_pid> <run_as_admin> <relaunch> <open_settings>`.
pub fn maybe_run_portable_apply() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some("--portable-apply") {
        return None;
    }
    Some(run_portable_apply(&args[2..]))
}

fn run_portable_apply(args: &[String]) -> i32 {
    let log = |msg: &str| crate::platform::log_line(&format!("[portable-update] {msg}"));
    let warn = |msg: &str| crate::platform::log_warn(&format!("[portable-update] {msg}"));
    if args.len() < 6 {
        warn("参数不足");
        return 2;
    }
    let staging = PathBuf::from(&args[0]);
    let app_dir = PathBuf::from(&args[1]);
    let old_pid = args[2].parse::<u32>().unwrap_or(0);
    let run_as_admin = args[3] == "1";
    let relaunch = args[4] == "1";
    let open_settings = args[5] == "1";
    let staged_exe = staging.join("keylume.exe");
    let exe_path = app_dir.join("keylume.exe");
    if !staged_exe.is_file() || !app_dir.is_dir() {
        warn("暂存程序或目标目录不存在");
        return 2;
    }
    // Keep the backup on the same volume as the app so renaming the running
    // executable never fails with a cross-device link error.
    let backup_dir = app_dir.join(format!(
        ".keylume-backup-{}-{}",
        std::process::id(),
        old_pid
    ));
    if fs::create_dir_all(&backup_dir).is_err() {
        warn("创建备份目录失败");
        return 2;
    }
    let backup_exe = backup_dir.join("keylume.exe");
    let mut moved = false;
    for attempt in 0..150 {
        match fs::rename(&exe_path, &backup_exe) {
            Ok(()) => {
                moved = true;
                break;
            }
            Err(_) if attempt < 149 => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                warn(&format!("等待旧版本退出失败: {e}"));
                return 1;
            }
        }
    }
    if !moved {
        warn("等待旧版本退出超时");
        return 1;
    }
    for name in ["README.md", "LICENSE", "portable.flag"] {
        let src = app_dir.join(name);
        if src.is_file() {
            let _ = fs::copy(&src, backup_dir.join(name));
        }
    }
    let rollback = || {
        let _ = fs::copy(&backup_exe, &exe_path);
        for name in ["README.md", "LICENSE", "portable.flag"] {
            let saved = backup_dir.join(name);
            if saved.is_file() {
                let _ = fs::copy(&saved, app_dir.join(name));
            }
        }
    };
    let failed = |rollback: &dyn Fn()| {
        rollback();
        if relaunch {
            let _ =
                crate::platform::launch_target_after_update(&exe_path, run_as_admin, open_settings);
        }
        1
    };
    if let Err(e) = fs::copy(&staged_exe, &exe_path) {
        warn(&format!("复制新主程序失败: {e}"));
        return failed(&rollback);
    }
    for name in ["README.md", "LICENSE"] {
        let src = staging.join(name);
        if src.is_file() {
            if let Err(e) = fs::copy(&src, app_dir.join(name)) {
                warn(&format!("复制 {name} 失败: {e}"));
                return failed(&rollback);
            }
        }
    }
    if !app_dir.join("portable.flag").is_file() {
        let src = staging.join("portable.flag");
        if src.is_file() {
            let _ = fs::copy(src, app_dir.join("portable.flag"));
        }
    }
    if !exe_path.is_file() {
        warn("替换后的主程序不存在");
        return failed(&rollback);
    }
    log("便携版替换完成");
    if relaunch {
        if let Err(e) =
            crate::platform::launch_target_after_update(&exe_path, run_as_admin, open_settings)
        {
            warn(&format!("启动新版本失败，正在回滚: {e}"));
            return failed(&rollback);
        }
    }
    let _ = fs::remove_dir_all(&backup_dir);
    0
}

pub fn make_pending(result: &DownloadResult, sha256: String) -> PendingUpdate {
    PendingUpdate {
        version: result.version.clone(),
        kind: result.kind.as_str().to_string(),
        path: result.path.to_string_lossy().into_owned(),
        archive: result
            .archive
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        sha256,
    }
}

pub fn pending_is_valid(pending: &PendingUpdate) -> bool {
    let kind = UpdateKind::parse(&pending.kind);
    let path = PathBuf::from(&pending.path);
    match kind {
        Some(UpdateKind::Installer) => path.is_file(),
        Some(UpdateKind::Portable) => path.join("keylume.exe").is_file(),
        None => false,
    }
}

pub fn pending_sha256(pending: &PendingUpdate) -> Option<String> {
    match UpdateKind::parse(&pending.kind)? {
        UpdateKind::Installer => sha256_file(Path::new(&pending.path)).ok(),
        UpdateKind::Portable => {
            let archive = pending.archive.as_ref()?;
            sha256_file(Path::new(archive)).ok()
        }
    }
}

pub fn cleanup_update_artifacts() {
    let dir = updates_dir();
    let _ = fs::remove_dir_all(&dir);
}

// ---- SHA-256 (streaming, no external crypto dependency) ----

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.h[0] = self.h[0].wrapping_add(a);
        self.h[1] = self.h[1].wrapping_add(b);
        self.h[2] = self.h[2].wrapping_add(c);
        self.h[3] = self.h[3].wrapping_add(d);
        self.h[4] = self.h[4].wrapping_add(e);
        self.h[5] = self.h[5].wrapping_add(f);
        self.h[6] = self.h[6].wrapping_add(g);
        self.h[7] = self.h[7].wrapping_add(h);
    }

    fn update(&mut self, data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        let mut rest = data;
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(rest.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&rest[..take]);
            self.buf_len += take;
            rest = &rest[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while rest.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&rest[..64]);
            self.compress(&block);
            rest = &rest[64..];
        }
        if !rest.is_empty() {
            self.buf[..rest.len()].copy_from_slice(rest);
            self.buf_len = rest.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf = [0u8; 64];
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);
        let mut out = [0u8; 32];
        for (i, word) in self.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("打开文件失败: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("v0.0.9", "0.1.0"));
        assert!(is_newer_version("0.1.1", "0.1.0"));
        assert!(is_newer_version("0.1.0-rc.2", "0.1.0-rc.1"));
        assert!(is_newer_version("0.1.0-rc.10", "0.1.0-rc.2"));
        assert!(is_newer_version("0.1.0-beta.2", "0.1.0-alpha.9"));
        assert!(is_newer_version("0.1.0-rc.1", "0.1.0-beta.2"));
        assert!(is_newer_version("0.1.0", "0.1.0-rc.1"));
        assert!(!is_newer_version("0.1.0-rc.1", "0.1.0"));
        assert!(!is_newer_version("0.1.0-rc.1", "0.1.0-rc.1"));
    }

    #[test]
    fn release_channel_selection() {
        fn release(version: &str, is_prerelease: bool) -> ReleaseInfo {
            let asset = ReleaseAsset {
                name: UpdateKind::Installer.asset_name(version),
                url: format!(
                    "https://github.com/Young-ZJ66/KeyLume/releases/download/v{version}/KeyLume-{version}-setup.exe"
                ),
                size: 1,
            };
            let checksum = ReleaseAsset {
                name: "SHA256SUMS.txt".to_string(),
                url:
                    "https://github.com/Young-ZJ66/KeyLume/releases/download/v0.1.0/SHA256SUMS.txt"
                        .to_string(),
                size: 1,
            };
            ReleaseInfo {
                version: version.to_string(),
                is_prerelease,
                setup: Some(asset),
                portable: None,
                checksum: Some(checksum),
            }
        }
        let releases = vec![
            release("0.1.0-rc.2", true),
            release("0.1.0", false),
            release("0.2.0-beta.1", true),
        ];
        assert_eq!(
            select_release(&releases, UpdateChannel::Stable, "0.1.0-rc.1")
                .unwrap()
                .version,
            "0.1.0"
        );
        assert_eq!(
            select_release(&releases, UpdateChannel::Preview, "0.1.0-rc.1")
                .unwrap()
                .version,
            "0.2.0-beta.1"
        );
        assert_eq!(
            select_release(&releases, UpdateChannel::Stable, "0.0.9")
                .unwrap()
                .version,
            "0.1.0"
        );
        assert!(select_release(&releases, UpdateChannel::Stable, "0.1.0").is_none());
        let previews_only = vec![release("0.1.0-rc.1", true)];
        assert!(select_release(&previews_only, UpdateChannel::Stable, "0.0.9").is_none());
        assert!(select_release(&previews_only, UpdateChannel::Preview, "0.0.9").is_some());
        assert!(select_release(&previews_only, UpdateChannel::Preview, "0.1.0-rc.1").is_none());
        assert!(is_prerelease_version("0.1.0-rc.1"));
        assert!(is_prerelease_version("v0.1.0-alpha.2"));
        assert!(is_prerelease_version("0.1.0-beta.1"));
        assert!(!is_prerelease_version("0.1.0"));
    }

    #[test]
    fn update_url_validation() {
        // Fixed service endpoints: only HTTPS on the official hosts.
        assert!(validate_update_service_url(
            "https://github.com/Young-ZJ66/KeyLume/releases.atom"
        ));
        assert!(validate_update_service_url(
            "https://gitee.com/api/v5/repos/young-zj66/keylume/releases?per_page=30"
        ));
        assert!(!validate_update_service_url(
            "http://github.com/Young-ZJ66/KeyLume/releases.atom"
        ));
        assert!(!validate_update_service_url("https://api.github.com/x"));
        assert!(!validate_update_service_url("https://localhost/a"));
        assert!(!validate_update_service_url("https://127.0.0.1/a"));

        // Download URLs per source.
        let gh = "https://github.com/Young-ZJ66/KeyLume/releases/download/v0.2.0/KeyLume-0.2.0-setup.exe";
        let gh_cdn = "https://objects.githubusercontent.com/github-production-release-asset/file";
        let gh_cdn2 =
            "https://release-assets.githubusercontent.com/github-production-release-asset/file";
        let ge =
            "https://gitee.com/young-zj66/keylume/releases/download/v0.2.0/KeyLume-0.2.0-setup.exe";
        let ge_attach = "https://gitee.com/young-zj66/keylume/attach_files/1/download/KeyLume-0.2.0-portable.zip";
        let ge_cdn = "https://foruda.gitee.com/attach_file/1/KeyLume-0.2.0-setup.exe?token=abc";
        assert!(validate_source_download_url(UpdateSource::GitHub, gh));
        assert!(validate_source_download_url(UpdateSource::GitHub, gh_cdn));
        assert!(validate_source_download_url(UpdateSource::GitHub, gh_cdn2));
        assert!(validate_source_download_url(UpdateSource::Gitee, ge));
        assert!(validate_source_download_url(UpdateSource::Gitee, ge_attach));
        assert!(validate_source_download_url(UpdateSource::Gitee, ge_cdn));
        // A source must never download from the other source's hosts.
        assert!(!validate_source_download_url(UpdateSource::Gitee, gh));
        assert!(!validate_source_download_url(UpdateSource::GitHub, ge));
        // Hard rejects regardless of source.
        for bad in [
            "http://github.com/Young-ZJ66/KeyLume/releases/download/v0.2.0/a.exe",
            "https://github.com/Other/Repo/releases/download/v0.2.0/a.exe",
            "https://gitee.com/other/repo/releases/download/v0.2.0/a.exe",
            "https://localhost/a.exe",
            "https://127.0.0.1/a.exe",
            "https://192.168.1.2/a.exe",
            "https://10.0.0.1/a.exe",
            "https://user@github.com/a.exe",
            "https://evil.example/a.exe",
        ] {
            assert!(
                !validate_source_download_url(UpdateSource::GitHub, bad),
                "github should reject {bad}"
            );
            assert!(
                !validate_source_download_url(UpdateSource::Gitee, bad),
                "gitee should reject {bad}"
            );
        }
        assert!(!validate_public_https_url("https://[::1]/a"));
        assert!(validate_release_url(
            "https://github.com/Young-ZJ66/KeyLume/releases/tag/v0.1.0"
        ));
        assert!(!validate_release_url(
            "http://github.com/Young-ZJ66/KeyLume"
        ));
    }

    #[test]
    fn gitee_release_parsing() {
        let body = br#"[
          {"tag_name":"v0.2.0","prerelease":false,"assets":[
             {"name":"KeyLume-0.2.0-setup.exe","browser_download_url":"https://gitee.com/young-zj66/keylume/releases/download/v0.2.0/KeyLume-0.2.0-setup.exe"},
             {"name":"KeyLume-0.2.0-portable.zip","browser_download_url":"https://gitee.com/young-zj66/keylume/releases/download/v0.2.0/KeyLume-0.2.0-portable.zip"},
             {"name":"SHA256SUMS.txt","browser_download_url":"https://gitee.com/young-zj66/keylume/releases/download/v0.2.0/SHA256SUMS.txt"},
             {"name":"v0.2.0.zip","browser_download_url":"https://gitee.com/young-zj66/keylume/archive/refs/tags/v0.2.0.zip"}
          ]},
          {"tag_name":"v0.2.1-rc.1","prerelease":true,"assets":[
             {"name":"KeyLume-0.2.1-rc.1-setup.exe","browser_download_url":"https://gitee.com/young-zj66/keylume/releases/download/v0.2.1-rc.1/KeyLume-0.2.1-rc.1-setup.exe"},
             {"name":"KeyLume-0.2.1-rc.1-portable.zip","browser_download_url":"https://gitee.com/young-zj66/keylume/releases/download/v0.2.1-rc.1/KeyLume-0.2.1-rc.1-portable.zip"},
             {"name":"SHA256SUMS.txt","browser_download_url":"https://gitee.com/young-zj66/keylume/releases/download/v0.2.1-rc.1/SHA256SUMS.txt"}
          ]},
          {"tag_name":"v0.1.5","prerelease":false,"assets":[
             {"name":"v0.1.5.zip","browser_download_url":"https://gitee.com/young-zj66/keylume/archive/refs/tags/v0.1.5.zip"}
          ]}
        ]"#;
        let releases = parse_gitee_releases(body).unwrap();
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0].version, "0.2.0");
        assert!(!releases[0].is_prerelease);
        assert_eq!(
            releases[0].setup.as_ref().unwrap().url,
            "https://gitee.com/young-zj66/keylume/releases/download/v0.2.0/KeyLume-0.2.0-setup.exe"
        );
        assert_eq!(
            releases[0].portable.as_ref().unwrap().name,
            "KeyLume-0.2.0-portable.zip"
        );
        assert!(releases[0].checksum.is_some());
        assert!(releases[1].is_prerelease);
        // Only auto-generated source archives: not an installable release.
        assert!(releases[2].setup.is_none());
        assert!(releases[2].portable.is_none());
        assert!(releases[2].checksum.is_none());
        assert_eq!(
            select_release(&releases, UpdateChannel::Stable, "0.1.0")
                .unwrap()
                .version,
            "0.2.0"
        );
        assert_eq!(
            select_release(&releases, UpdateChannel::Preview, "0.2.0")
                .unwrap()
                .version,
            "0.2.1-rc.1"
        );
        // check_for_update treats a newer release without package assets as
        // up to date instead of offering the auto-generated source archive.
        let stable_only_latest = vec![ReleaseInfo {
            version: "0.1.5".to_string(),
            is_prerelease: false,
            setup: None,
            portable: None,
            checksum: None,
        }];
        assert_eq!(
            select_release(&stable_only_latest, UpdateChannel::Stable, "0.1.0")
                .unwrap()
                .version,
            "0.1.5"
        );
        assert!(stable_only_latest[0].setup.is_none());
    }

    #[test]
    fn atom_feed_parsing() {
        let xml = r#"<?xml version="1.0"?><feed xmlns="http://www.w3.org/2005/Atom">
<entry>
  <id>tag:github.com,2008:Repository/1515194907/v0.1.0-rc.8</id>
  <link rel="alternate" type="text/html" href="https://github.com/Young-ZJ66/KeyLume/releases/tag/v0.1.0-rc.8"/>
  <title>KeyLume v0.1.0-rc.8</title>
</entry>
<entry>
  <id>tag:github.com,2008:Repository/1515194907/v0.2.0</id>
  <link rel="alternate" type="text/html" href="https://github.com/Young-ZJ66/KeyLume/releases/tag/v0.2.0"/>
  <title>KeyLume v0.2.0</title>
</entry>
<entry>
  <id>tag:github.com,2008:Repository/1515194907/v9.9.9</id>
  <link rel="alternate" type="text/html" href="https://github.com/Young-ZJ66/KeyLume/releases/tag/..%2Fevil"/>
</entry>
</feed>"#;
        let base = "https://mirror.example.com/Young-ZJ66/KeyLume";
        let releases = parse_atom_feed(xml, base);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0].version, "0.1.0-rc.8");
        assert!(releases[0].is_prerelease);
        assert_eq!(
            releases[0].setup.as_ref().unwrap().url,
            format!("{base}/releases/download/v0.1.0-rc.8/KeyLume-0.1.0-rc.8-setup.exe")
        );
        assert_eq!(
            releases[0].checksum.as_ref().unwrap().url,
            format!("{base}/releases/download/v0.1.0-rc.8/SHA256SUMS.txt")
        );
        assert_eq!(releases[1].version, "0.2.0");
        assert!(!releases[1].is_prerelease);
        assert_eq!(
            select_release(&releases, UpdateChannel::Stable, "0.1.0")
                .unwrap()
                .version,
            "0.2.0"
        );
        assert_eq!(
            select_release(&releases, UpdateChannel::Preview, "0.1.0-rc.7")
                .unwrap()
                .version,
            "0.2.0"
        );
    }

    #[test]
    fn download_url_validation() {
        assert!(validate_download_url(
            "https://github.com/Young-ZJ66/KeyLume/releases/download/v0.2.0/KeyLume-0.2.0-setup.exe"
        ));
        assert!(validate_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/file"
        ));
        assert!(validate_download_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/file"
        ));
        assert!(!validate_download_url(
            "http://github.com/Young-ZJ66/KeyLume/releases/download/v0.2.0/a.exe"
        ));
        assert!(!validate_download_url(
            "https://github.com/Other/Repo/releases/download/v0.2.0/a.exe"
        ));
        assert!(!validate_download_url("https://localhost/a.exe"));
        assert!(!validate_download_url("https://127.0.0.1/a.exe"));
        assert!(!validate_download_url("https://192.168.1.2/a.exe"));
        assert!(!validate_download_url("https://10.0.0.1/a.exe"));
        assert!(!validate_download_url("https://evil.example/a.exe"));
        assert!(!validate_download_url("https://api.github.com/a.exe"));
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn checksum_parsing() {
        let sums = "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789  KeyLume-0.2.0-setup.exe\n\
0000000000000000000000000000000000000000000000000000000000000000 *KeyLume-0.2.0-portable.zip\n";
        assert_eq!(
            parse_sha256sums(sums, "KeyLume-0.2.0-setup.exe").as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert_eq!(
            parse_sha256sums(sums, "KeyLume-0.2.0-portable.zip").as_deref(),
            Some("0000000000000000000000000000000000000000000000000000000000000000")
        );
        assert!(parse_sha256sums(sums, "other.exe").is_none());
    }

    #[test]
    fn auto_check_schedule() {
        let mut state = UpdateStateFile::default();
        assert_eq!(next_auto_check_delay(&state, 1000), 8);
        state.last_checked_unix = 1000;
        assert_eq!(next_auto_check_delay(&state, 1000), 24 * 3600);
        assert_eq!(next_auto_check_delay(&state, 1000 + 24 * 3600), 8);
        state.last_failed_unix = 2000;
        assert_eq!(next_auto_check_delay(&state, 2000), 6 * 3600);
        assert_eq!(next_auto_check_delay(&state, 2000 + 6 * 3600), 8);
    }

    #[test]
    fn portable_zip_extraction_is_restricted() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!(
            "keylume-zip-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let make_zip = |name: &str, files: &[(&str, &[u8])]| -> PathBuf {
            let path = dir.join(name);
            let file = File::create(&path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            for (file_name, data) in files {
                writer.start_file(*file_name, options).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
            path
        };
        let good = make_zip(
            "good.zip",
            &[
                ("KeyLume/keylume.exe", b"exe"),
                ("KeyLume/LICENSE", b"lic"),
                ("KeyLume/README.md", b"readme"),
                ("KeyLume/portable.flag", b""),
            ],
        );
        let staging = dir.join("staging");
        fs::create_dir_all(&staging).unwrap();
        assert!(extract_portable_zip(&good, &staging).is_ok());
        assert!(staging.join("keylume.exe").is_file());
        assert!(!staging.join("config.json").exists());

        let bad = make_zip(
            "bad.zip",
            &[
                ("KeyLume/keylume.exe", b"exe"),
                ("KeyLume/extra.exe", b"bad"),
            ],
        );
        let staging2 = dir.join("staging2");
        fs::create_dir_all(&staging2).unwrap();
        assert!(extract_portable_zip(&bad, &staging2).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn portable_apply_replaces_program_and_preserves_config() {
        let dir = std::env::temp_dir().join(format!(
            "keylume-apply-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let staging = dir.join("staging");
        let app = dir.join("app");
        fs::create_dir_all(&staging).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(staging.join("keylume.exe"), b"new-exe").unwrap();
        fs::write(staging.join("README.md"), b"new-readme").unwrap();
        fs::write(staging.join("LICENSE"), b"new-license").unwrap();
        fs::write(app.join("keylume.exe"), b"old-exe").unwrap();
        fs::write(app.join("config.json"), b"original-config").unwrap();
        fs::write(app.join("portable.flag"), b"").unwrap();
        let args = vec![
            staging.to_string_lossy().into_owned(),
            app.to_string_lossy().into_owned(),
            "0".to_string(),
            "0".to_string(),
            "0".to_string(),
            "0".to_string(),
        ];
        assert_eq!(run_portable_apply(&args), 0);
        assert_eq!(fs::read(app.join("keylume.exe")).unwrap(), b"new-exe");
        assert_eq!(fs::read(app.join("README.md")).unwrap(), b"new-readme");
        assert_eq!(fs::read(app.join("LICENSE")).unwrap(), b"new-license");
        assert_eq!(
            fs::read(app.join("config.json")).unwrap(),
            b"original-config"
        );
        assert!(app.join("portable.flag").is_file());
        assert!(!app.read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".keylume-backup-")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires network access to the GitHub Releases Atom feed"]
    fn live_github_release_lookup() {
        let outcome = check_for_update(
            UpdateKind::Installer,
            UpdateChannel::Preview,
            UpdateSource::GitHub,
        );
        println!("live github outcome: {outcome:?}");
        assert!(outcome.is_ok());
        let gitee = check_for_update(
            UpdateKind::Installer,
            UpdateChannel::Preview,
            UpdateSource::Gitee,
        );
        println!("live gitee outcome: {gitee:?}");
    }
}
