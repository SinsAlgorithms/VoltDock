use std::fs;
use std::path::PathBuf;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::plugins::runner::{LoadedPlugin, PluginLoadError, PluginSource};
use crate::plugins::schema::PluginSpec;

const EMBEDDED_REGISTRY_JSON: &str = include_str!("../../registry/registry.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommunityRegistry {
    pub registry_version: u32,
    pub updated_at: String,
    pub plugins: Vec<PluginSpec>,
}

#[derive(Debug, Clone)]
pub struct RegistrySyncSummary {
    pub version: u32,
    pub updated_at: String,
    pub count: usize,
}

pub fn embedded_registry() -> CommunityRegistry {
    serde_json::from_str(EMBEDDED_REGISTRY_JSON.trim_start_matches('\u{feff}')).unwrap_or_else(
        |_| CommunityRegistry {
            registry_version: 1,
            updated_at: String::new(),
            plugins: Vec::new(),
        },
    )
}

pub fn load_registry_plugins() -> (Vec<LoadedPlugin>, Option<String>, Vec<PluginLoadError>) {
    let cache_path = AppConfig::registry_cache_path();
    let mut errors = Vec::new();
    let reg = if cache_path.is_file() {
        match fs::read_to_string(&cache_path)
            .map_err(anyhow::Error::from)
            .and_then(|s| {
                serde_json::from_str::<CommunityRegistry>(s.trim_start_matches('\u{feff}'))
                    .map_err(anyhow::Error::from)
            }) {
            Ok(parsed) => parsed,
            Err(e) => {
                errors.push(PluginLoadError {
                    path: cache_path.clone(),
                    error: format!("社区库缓存解析失败，已回退内置库: {e}"),
                });
                embedded_registry()
            }
        }
    } else {
        embedded_registry()
    };

    let updated = (!reg.updated_at.trim().is_empty()).then(|| reg.updated_at.clone());
    let loaded = reg
        .plugins
        .into_iter()
        .enumerate()
        .map(|(idx, mut spec)| {
            if spec.id.trim().is_empty() {
                spec.id = format!("registry-{idx}");
            }
            if spec.name.trim().is_empty() {
                spec.name = spec.id.clone();
            }
            LoadedPlugin {
                path: PathBuf::from(format!("registry/{}.json", spec.id)),
                spec,
                is_user_dir: false,
                source: PluginSource::Registry,
            }
        })
        .collect();
    (loaded, updated, errors)
}

fn parse_http_url(url: &str) -> Result<(bool, String, u16, String)> {
    let trimmed = url.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        bail!("URL must start with https:// or http://");
    };
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host_port.is_empty() {
        bail!("Empty host in URL");
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => {
            let parsed_port = p.parse::<u16>()?;
            (h.to_string(), parsed_port)
        }
        _ => (host_port.to_string(), if is_https { 443 } else { 80 }),
    };
    Ok((is_https, host, port, path.to_string()))
}

#[cfg(target_os = "windows")]
pub fn fetch_https_text(url: &str, timeout_ms: u32) -> Result<String> {
    use std::ffi::c_void;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{PCWSTR, w};

    struct WinHttpGuard(*mut c_void);
    impl Drop for WinHttpGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide_z(s: &str) -> Vec<u16> {
        let mut v: Vec<u16> = s.encode_utf16().collect();
        v.push(0);
        v
    }

    const MAX_BYTES: usize = 2 * 1024 * 1024;
    let (is_https, host, port, path) = parse_http_url(url)?;
    let host_w = to_wide_z(&host);
    let path_w = to_wide_z(&path);
    let t = timeout_ms.clamp(1000, 30_000) as i32;

    unsafe {
        let h_session = WinHttpOpen(
            w!("VoltDock/0.4"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            bail!("WinHttpOpen failed");
        }
        let _g_session = WinHttpGuard(h_session);
        let _ = WinHttpSetTimeouts(h_session, t, t, t, t);

        let h_connect = WinHttpConnect(h_session, PCWSTR(host_w.as_ptr()), port, 0);
        if h_connect.is_null() {
            bail!("WinHttpConnect({host}:{port}) failed");
        }
        let _g_connect = WinHttpGuard(h_connect);

        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            Default::default()
        };
        let h_req = WinHttpOpenRequest(
            h_connect,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_req.is_null() {
            bail!("WinHttpOpenRequest failed");
        }
        let _g_req = WinHttpGuard(h_req);

        WinHttpSendRequest(h_req, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(h_req, std::ptr::null_mut())?;

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let mut header_idx: u32 = 0;
        WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            &mut header_idx,
        )?;
        if status_code != 200 {
            bail!("HTTP status {status_code}");
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(h_req, &mut avail)?;
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(MAX_BYTES.saturating_sub(body.len()));
            if to_read == 0 {
                bail!("Response exceeded 2 MB limit");
            }
            let mut chunk = vec![0u8; to_read];
            let mut read: u32 = 0;
            WinHttpReadData(
                h_req,
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }

        Ok(String::from_utf8(body)?)
    }
}

#[cfg(not(target_os = "windows"))]
pub fn fetch_https_text(_url: &str, _timeout_ms: u32) -> Result<String> {
    bail!("WinHTTP registry sync is only supported on Windows")
}

pub fn sync_community_registry(url: &str) -> Result<RegistrySyncSummary> {
    let raw = fetch_https_text(url, 8000)?;
    let parsed: CommunityRegistry = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    if parsed.plugins.is_empty() {
        bail!("Registry JSON contains zero plugins");
    }

    let dir = AppConfig::registry_dir();
    fs::create_dir_all(&dir)?;
    let target = AppConfig::registry_cache_path();
    let tmp = dir.join("registry.json.tmp");
    let pretty = serde_json::to_string_pretty(&parsed)?;
    fs::write(&tmp, pretty)?;
    if target.exists() {
        let _ = fs::remove_file(&target);
    }
    fs::rename(&tmp, &target)?;

    Ok(RegistrySyncSummary {
        version: parsed.registry_version,
        updated_at: parsed.updated_at,
        count: parsed.plugins.len(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn embedded_registry_is_valid_unique_and_scoped() {
        let reg: CommunityRegistry =
            serde_json::from_str(EMBEDDED_REGISTRY_JSON.trim_start_matches('\u{feff}')).unwrap();
        assert_eq!(reg.registry_version, 1);
        assert!(reg.plugins.len() >= 10);

        let mut ids = HashSet::new();
        for p in &reg.plugins {
            assert!(!p.id.trim().is_empty());
            assert!(ids.insert(p.id.clone()), "duplicate registry id: {}", p.id);
            assert!(
                p.matcher.vid.is_some() && !p.matcher.pids.is_empty(),
                "registry entry {} must specify concrete vid + pids",
                p.id
            );
        }
    }

    #[test]
    fn parses_http_urls() {
        let (https, host, port, path) =
            parse_http_url("https://raw.githubusercontent.com/SinsAlgorithms/VoltDock/main/registry/registry.json").unwrap();
        assert!(https);
        assert_eq!(host, "raw.githubusercontent.com");
        assert_eq!(port, 443);
        assert_eq!(path, "/SinsAlgorithms/VoltDock/main/registry/registry.json");

        let (https2, host2, port2, path2) = parse_http_url("http://127.0.0.1:8080/reg.json").unwrap();
        assert!(!https2);
        assert_eq!(host2, "127.0.0.1");
        assert_eq!(port2, 8080);
        assert_eq!(path2, "/reg.json");
    }
}
