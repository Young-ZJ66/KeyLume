use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/Young-ZJ66/KeyLume/releases";
const LATEST_API_URL: &str = "https://api.github.com/repos/Young-ZJ66/KeyLume/releases/latest";
const LATEST_API_HOST: &str = "api.github.com";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate { latest: String },
    Available { latest: String, url: String },
    NoRelease,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag: String,
    pub url: String,
}

/// Only the fixed GitHub API endpoint is allowed; reject anything that is not
/// HTTPS or not the expected public API host.
pub fn validate_api_url(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "update endpoint must use HTTPS".to_string())?;
    let host = rest.split('/').next().unwrap_or_default();
    if !host.eq_ignore_ascii_case(LATEST_API_HOST) {
        return Err(format!("unexpected update host: {host}"));
    }
    Ok(())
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

fn parse_version(version: &str) -> Option<[u32; 3]> {
    let core = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut out = [0u32; 3];
    let mut parts = core.split('.');
    for slot in &mut out {
        match parts.next() {
            Some(part) if !part.is_empty() => *slot = part.parse().ok()?,
            Some(_) => return None,
            None => break,
        }
    }
    Some(out)
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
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

fn read_latest_release() -> Result<Option<ReleaseInfo>, String> {
    validate_api_url(LATEST_API_URL)?;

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
        let _ = WinHttpSetTimeouts(session.0, 4000, 4000, 5000, 8000);

        let connect = WinHttpConnect(
            session.0,
            w!("api.github.com"),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connect.is_null() {
            return Err("无法连接 GitHub API".to_string());
        }
        let connect = WinHttpHandle(connect);

        let request = WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            w!("/repos/Young-ZJ66/KeyLume/releases/latest"),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            return Err("创建更新请求失败".to_string());
        }
        let request = WinHttpHandle(request);

        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        let _ = WinHttpSetOption(
            Some(request.0 as *const c_void),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(std::slice::from_raw_parts(
                &policy as *const u32 as *const u8,
                size_of::<u32>(),
            )),
        );

        let headers: Vec<u16> = format!(
            "Accept: application/vnd.github+json\r\nUser-Agent: KeyLume/{CURRENT_VERSION}\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
        ).encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)
            .map_err(|e| format!("发送更新请求失败: {e}"))?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())
            .map_err(|e| format!("接收更新响应失败: {e}"))?;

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
        .map_err(|e| format!("读取更新状态码失败: {e}"))?;

        if status == 404 {
            return Ok(None);
        }
        if status == 403 || status == 429 {
            return Err("GitHub API 请求过于频繁，请稍后再试".to_string());
        }
        if status != 200 {
            return Err(format!("GitHub API 返回 HTTP {status}"));
        }

        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available)
                .map_err(|e| format!("读取更新数据失败: {e}"))?;
            if available == 0 {
                break;
            }
            let chunk = available.min(16 * 1024);
            let mut buffer = vec![0u8; chunk as usize];
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr() as *mut c_void,
                chunk,
                &mut read,
            )
            .map_err(|e| format!("读取更新内容失败: {e}"))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > MAX_RESPONSE_BYTES {
                return Err("更新响应过大".to_string());
            }
        }

        let value: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| format!("解析更新响应失败: {e}"))?;
        let Some(tag) = value
            .get("tag_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
        else {
            return Err("发布信息缺少版本号".to_string());
        };
        let url = value
            .get("html_url")
            .and_then(|v| v.as_str())
            .filter(|url| validate_release_url(url))
            .unwrap_or(RELEASES_PAGE_URL)
            .to_string();
        Ok(Some(ReleaseInfo {
            tag: tag.to_string(),
            url,
        }))
    }
}

/// Performs the GitHub Releases lookup on the calling thread. Intended to be
/// run from a background thread; never blocks the UI.
pub fn fetch_latest() -> UpdateStatus {
    match read_latest_release() {
        Ok(Some(info)) => {
            let latest = normalize_version(&info.tag);
            if is_newer_version(&latest, CURRENT_VERSION) {
                UpdateStatus::Available {
                    latest,
                    url: info.url,
                }
            } else {
                UpdateStatus::UpToDate { latest }
            }
        }
        Ok(None) => UpdateStatus::NoRelease,
        Err(error) => UpdateStatus::Failed(error),
    }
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
    }

    #[test]
    fn update_host_validation() {
        assert!(validate_api_url(
            "https://api.github.com/repos/Young-ZJ66/KeyLume/releases/latest"
        )
        .is_ok());
        assert!(validate_api_url("http://api.github.com/x").is_err());
        assert!(validate_api_url("https://localhost/releases").is_err());
        assert!(validate_api_url("https://evil.example/api.github.com").is_err());
        assert!(validate_release_url(
            "https://github.com/Young-ZJ66/KeyLume/releases/tag/v0.1.0"
        ));
        assert!(!validate_release_url(
            "http://github.com/Young-ZJ66/KeyLume"
        ));
    }

    #[test]
    #[ignore = "requires network access to GitHub API"]
    fn live_github_release_lookup() {
        let status = fetch_latest();
        println!("live update status: {status:?}");
        assert!(
            !matches!(status, UpdateStatus::Failed(ref e) if e.contains("解析")),
            "unexpected parse failure: {status:?}"
        );
    }
}
