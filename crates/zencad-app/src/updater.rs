//! 纯手动、零外部依赖的 GitHub Releases 版本检查模块（alaonx/ZenCAD）。
//! 日常启动零后台网络请求，仅在用户在「关于」窗口主动点击检查更新时触发。

use serde::Deserialize;

const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_LATEST_PATH: &str = "/repos/alaonx/ZenCAD/releases/latest";
const GITHUB_RELEASES_FALLBACK_URL: &str = "https://github.com/alaonx/ZenCAD/releases";
const MAX_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub summary: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpdateCheckResult {
    UpToDate { latest_tag: Option<String> },
    Available(ReleaseInfo),
    Failed(String),
}

#[derive(Debug, Deserialize)]
struct GithubReleaseDto {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
}

pub fn check_latest_release(current_version: &str) -> UpdateCheckResult {
    let ua = format!("ZenCAD/{current_version}");
    match fetch_github_latest_json(&ua) {
        Ok((200, body)) => parse_release_response(current_version, &body),
        Ok((404, _)) => UpdateCheckResult::UpToDate { latest_tag: None },
        Ok((403, _)) => UpdateCheckResult::Failed("GitHub 请求频率受限，请稍后重试".to_string()),
        Ok((code, _)) => UpdateCheckResult::Failed(format!("检查更新失败 (HTTP {code})")),
        Err(msg) => UpdateCheckResult::Failed(msg),
    }
}

fn parse_release_response(current_version: &str, json_body: &str) -> UpdateCheckResult {
    let dto: GithubReleaseDto = match serde_json::from_str(json_body) {
        Ok(v) => v,
        Err(_) => return UpdateCheckResult::Failed("版本信息解析失败".to_string()),
    };
    let tag = dto.tag_name.trim().to_string();
    if tag.is_empty() {
        return UpdateCheckResult::Failed("远端版本号为空".to_string());
    }
    if is_newer_version(current_version, &tag) {
        let html_url = if dto.html_url.starts_with("https://github.com/") {
            dto.html_url
        } else {
            GITHUB_RELEASES_FALLBACK_URL.to_string()
        };
        let summary = dto.body.as_deref().and_then(summarize_release_notes);
        UpdateCheckResult::Available(ReleaseInfo {
            tag_name: tag,
            html_url,
            summary,
        })
    } else {
        UpdateCheckResult::UpToDate {
            latest_tag: Some(tag),
        }
    }
}

fn parse_semver_core(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let (core, is_prerelease) = match trimmed.split_once(['-', '+']) {
        Some((c, rest)) => (c, trimmed.contains('-') && !rest.is_empty()),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch, is_prerelease))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(cur), Some(lat)) = (parse_semver_core(current), parse_semver_core(latest)) else {
        return false;
    };
    match (lat.0, lat.1, lat.2).cmp(&(cur.0, cur.1, cur.2)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => cur.3 && !lat.3,
    }
}

fn summarize_release_notes(body: &str) -> Option<String> {
    let mut lines = Vec::new();
    for raw in body.lines() {
        let cleaned = raw
            .trim()
            .trim_start_matches('#')
            .trim()
            .trim_start_matches(['-', '*', '•'])
            .trim()
            .replace("**", "")
            .replace('`', "");
        if cleaned.is_empty() || cleaned.starts_with("![") || cleaned.starts_with('<') {
            continue;
        }
        let clipped: String = if cleaned.chars().count() > 54 {
            let mut s: String = cleaned.chars().take(52).collect();
            s.push('…');
            s
        } else {
            cleaned
        };
        lines.push(format!("· {clipped}"));
        if lines.len() >= 3 {
            break;
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(target_os = "windows")]
fn fetch_github_latest_json(user_agent: &str) -> Result<(u32, String), String> {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(psz_agent: *const u16, dw_access_type: u32, psz_proxy: *const u16, psz_proxy_bypass: *const u16, dw_flags: u32) -> *mut c_void;
        fn WinHttpSetTimeouts(h_internet: *mut c_void, r: i32, c: i32, s: i32, rv: i32) -> i32;
        fn WinHttpConnect(h_session: *mut c_void, host: *const u16, port: u16, res: u32) -> *mut c_void;
        fn WinHttpOpenRequest(h_connect: *mut c_void, verb: *const u16, path: *const u16, ver: *const u16, refr: *const u16, acc: *const *const u16, flags: u32) -> *mut c_void;
        fn WinHttpAddRequestHeaders(h_req: *mut c_void, hdr: *const u16, len: u32, mods: u32) -> i32;
        fn WinHttpSendRequest(h_req: *mut c_void, hdr: *const u16, hlen: u32, opt: *mut c_void, olen: u32, tlen: u32, ctx: usize) -> i32;
        fn WinHttpReceiveResponse(h_req: *mut c_void, res: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(h_req: *mut c_void, lvl: u32, name: *const u16, buf: *mut c_void, blen: *mut u32, idx: *mut u32) -> i32;
        fn WinHttpQueryDataAvailable(h_req: *mut c_void, avail: *mut u32) -> i32;
        fn WinHttpReadData(h_req: *mut c_void, buf: *mut c_void, to_read: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(h: *mut c_void) -> i32;
    }

    struct HInternet(*mut c_void);
    impl Drop for HInternet {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }

    let wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain(Some(0)).collect() };
    unsafe {
        let ua_w = wide(user_agent);
        let mut h_session = WinHttpOpen(ua_w.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0);
        if h_session.is_null() {
            h_session = WinHttpOpen(ua_w.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        }
        if h_session.is_null() {
            return Err("无法初始化系统网络组件".to_string());
        }
        let session = HInternet(h_session);
        WinHttpSetTimeouts(session.0, 5000, 6000, 6000, 8000);

        let host_w = wide(GITHUB_API_HOST);
        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
        if h_connect.is_null() {
            return Err("无法连接 GitHub，请检查网络".to_string());
        }
        let connect = HInternet(h_connect);

        let verb_w = wide("GET");
        let path_w = wide(GITHUB_LATEST_PATH);
        let h_req = WinHttpOpenRequest(connect.0, verb_w.as_ptr(), path_w.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE);
        if h_req.is_null() {
            return Err("无法创建网络请求".to_string());
        }
        let req = HInternet(h_req);
        let headers_w = wide("Accept: application/vnd.github+json\r\n");
        WinHttpAddRequestHeaders(req.0, headers_w.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE);
        if WinHttpSendRequest(req.0, null(), 0, null_mut(), 0, 0, 0) == 0 {
            return Err("无法连接 GitHub，请检查网络或代理".to_string());
        }
        if WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return Err("连接 GitHub 超时，请稍后重试".to_string());
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_len,
            null_mut(),
        ) == 0
        {
            return Err("读取响应状态失败".to_string());
        }

        let mut buf = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req.0, &mut avail) == 0 || avail == 0 {
                break;
            }
            let remaining = MAX_RESPONSE_BYTES.saturating_sub(buf.len());
            if remaining == 0 {
                break;
            }
            let to_read = (avail as usize).min(remaining).min(8192);
            let mut chunk = vec![0u8; to_read];
            let mut read: u32 = 0;
            if WinHttpReadData(req.0, chunk.as_mut_ptr().cast::<c_void>(), to_read as u32, &mut read) == 0 || read == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..read as usize]);
        }
        Ok((status_code, String::from_utf8_lossy(&buf).into_owned()))
    }
}

#[cfg(not(target_os = "windows"))]
fn fetch_github_latest_json(user_agent: &str) -> Result<(u32, String), String> {
    let url = format!("https://{GITHUB_API_HOST}{GITHUB_LATEST_PATH}");
    let output = std::process::Command::new("curl")
        .args([
            "-sS", "-L", "--max-time", "10",
            "-H", "Accept: application/vnd.github+json",
            "-H", &format!("User-Agent: {user_agent}"),
            "-w", "\n%{http_code}",
            &url,
        ])
        .output()
        .map_err(|_| "系统缺少 curl，请直接访问 GitHub 检查新版".to_string())?;
    if !output.status.success() {
        return Err("无法连接 GitHub，请检查网络".to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, code_str) = text.rsplit_once('\n').ok_or_else(|| "响应格式异常".to_string())?;
    let code: u32 = code_str.trim().parse().map_err(|_| "无法解析响应状态码".to_string())?;
    Ok((code, body.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison_and_release_parse() {
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.0", "v1.2.0"));
        assert!(is_newer_version("1.0.0-rc1", "v1.0.0"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.1.0", "v1.0.9"));

        let json = r###"{
            "tag_name": "v1.1.0",
            "html_url": "https://github.com/alaonx/ZenCAD/releases/tag/v1.1.0",
            "body": "## 更新\n- **新增** 2D 阵列\n- 优化 3D 渲染"
        }"###;
        match parse_release_response("1.0.0", json) {
            UpdateCheckResult::Available(info) => {
                assert_eq!(info.tag_name, "v1.1.0");
                assert!(info.summary.unwrap().contains("新增 2D 阵列"));
            }
            other => panic!("应为 Available, 实际 {other:?}"),
        }
    }
}
