//! Explicit, ordered routes for both GitHub API and raw market requests.
//! A configured proxy tunnels HTTPS. It never replaces the repository URL.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub(in crate::ui) enum Route {
    #[default]
    Auto,
    Manual,
    Direct,
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(default)]
pub(in crate::ui) struct Network {
    pub route: Route,
    pub proxy: String,
}

impl Network {
    pub fn normalized(route: Route, input: &str) -> Result<Self> {
        let raw = input.trim();
        if raw.is_empty() {
            ensure!(route != Route::Manual, "仅用指定代理时，请填写代理地址");
            return Ok(Self {
                route,
                proxy: String::new(),
            });
        }
        let (scheme, address) = raw.split_once("://").unwrap_or(("http", raw));
        let scheme = scheme.to_ascii_lowercase();
        ensure!(
            matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h"),
            "支持 HTTP、HTTPS 和 SOCKS5 代理"
        );
        let valid = address.rsplit_once(':').is_some_and(|(host, port)| {
            let ipv6 = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok());
            let domain = host.len() <= 253
                && host.split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                });
            (domain || ipv6)
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|v| v > 0)
        });
        ensure!(valid, "请填写主机和端口，不含账号、密码或路径");
        Ok(Self {
            route,
            proxy: format!("{scheme}://{}", address.to_ascii_lowercase()),
        })
    }

    fn plan(&self, system: Option<String>, environment: Option<String>) -> Vec<Option<String>> {
        let mut routes = Vec::new();
        if self.route == Route::Auto
            && let Some(proxy) = system
        {
            routes.push(Some(proxy));
        }
        if self.route != Route::Direct && !self.proxy.is_empty() {
            routes.push(Some(self.proxy.clone()));
        }
        if self.route == Route::Auto
            && let Some(proxy) = environment
        {
            routes.push(Some(proxy));
        }
        let mut seen = std::collections::HashSet::new();
        routes.retain(|entry| {
            let p = entry.as_deref().unwrap_or_default();
            !p.is_empty() && seen.insert(p.strip_prefix("http://").unwrap_or(p).to_owned())
        });
        if self.route != Route::Manual {
            routes.push(None);
        }
        routes
    }

    fn routes(&self, host: &str) -> Vec<Option<String>> {
        if self.route != Route::Auto {
            return self.plan(None, None);
        }
        let env = ["HTTPS_PROXY", "ALL_PROXY"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|s| !s.trim().is_empty());
        self.plan(system_proxy(host), env)
    }

    pub(super) fn system_enabled(&self) -> bool {
        self.route == Route::Auto
            && (system_proxy("api.github.com").is_some()
                || system_proxy(super::MARKET_HOST).is_some())
    }

    // Keep only an in-memory comparison token, never a log of system proxy details.
    pub fn fingerprint(&self) -> u64 {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hash);
        self.routes("api.github.com").hash(&mut hash);
        self.routes(super::MARKET_HOST).hash(&mut hash);
        hash.finish()
    }

    pub(super) fn try_routes<T>(
        &self,
        host: &str,
        attempt: impl FnMut(Option<&str>, usize) -> Result<T>,
    ) -> Result<T> {
        fallback(self.routes(host), attempt)
    }
}

fn fallback<T>(
    routes: Vec<Option<String>>,
    mut attempt: impl FnMut(Option<&str>, usize) -> Result<T>,
) -> Result<T> {
    let mut last = anyhow::anyhow!("请先设置代理地址");
    let total = routes.len();
    for (index, route) in routes.into_iter().enumerate() {
        match attempt(route.as_deref(), total - index) {
            Ok(value) => return Ok(value),
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn system_proxy(target: &str) -> Option<String> {
    let settings = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if settings.get_value::<u32, _>("ProxyEnable").ok()? == 0 {
        return None;
    }
    let servers: String = settings.get_value("ProxyServer").ok()?;
    let bypass: String = settings.get_value("ProxyOverride").unwrap_or_default();
    https_proxy(target, &servers, &bypass).map(str::to_owned)
}

fn https_proxy<'a>(target: &str, servers: &'a str, bypass: &str) -> Option<&'a str> {
    use windows_sys::Win32::UI::Shell::PathMatchSpecW;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let host = wide(target);
    for rule in bypass.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let rule = rule.strip_prefix("https://").unwrap_or(rule);
        let pattern = wide(rule.strip_suffix(":443").unwrap_or(rule));
        // Both strings are NUL-terminated and live through the call.
        if unsafe { PathMatchSpecW(host.as_ptr(), pattern.as_ptr()) } != 0 {
            return None;
        }
    }
    let server = if servers.contains('=') {
        servers.split(';').find_map(|pair| {
            let (protocol, address) = pair.split_once('=')?;
            protocol
                .trim()
                .eq_ignore_ascii_case("https")
                .then_some(address)
        })?
    } else {
        servers
    };
    let server = server.trim();
    (!server.is_empty()).then_some(server)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_proxy_honors_https_and_windows_exceptions() {
        let servers = "http=proxy:80; HTTPS=secure:8080;ftp=files:21";
        assert_eq!(
            https_proxy(super::super::MARKET_HOST, servers, "<local>;*.internal"),
            Some("secure:8080")
        );
        assert_eq!(
            https_proxy(super::super::MARKET_HOST, "proxy:80", ""),
            Some("proxy:80")
        );
        assert_eq!(
            https_proxy(super::super::MARKET_HOST, "http=proxy:80", ""),
            None
        );
        assert_eq!(
            https_proxy(
                super::super::MARKET_HOST,
                servers,
                "localhost;*.githubusercontent.com"
            ),
            None
        );
        assert_eq!(
            https_proxy(
                super::super::MARKET_HOST,
                servers,
                "raw.githubusercontent.com:443"
            ),
            None
        );
        assert_eq!(https_proxy(super::super::MARKET_HOST, " ", ""), None);
    }

    #[test]
    fn route_order_fallback_and_no_leak_in_manual_mode() -> Result<()> {
        let mut net = Network::normalized(Route::Auto, "localhost:8888")?;
        let plan = net.plan(Some("system:80".into()), Some("localhost:8888".into()));
        assert_eq!(
            plan,
            [
                Some("system:80".into()),
                Some("http://localhost:8888".into()),
                None
            ]
        );
        let mut tried = Vec::new();
        fallback(plan, |p, remaining| {
            assert_eq!(remaining, 3 - tried.len());
            tried.push(p.map(str::to_owned));
            ensure!(tried.len() == 2);
            Ok(())
        })?;
        assert_eq!(tried.len(), 2);
        net.route = Route::Manual;
        assert_eq!(
            net.plan(Some("system".into()), None),
            [Some(net.proxy.clone())]
        );
        net.route = Route::Direct;
        assert_eq!(net.plan(Some("system".into()), None), [None]);
        assert_eq!(Network::default().plan(None, None), [None]);
        assert!(https_proxy("api.github.com", "system:80", "*.github.com").is_none());
        Ok(())
    }

    #[test]
    fn do_not_save_credentials_or_invalid_proxy_endpoints() {
        for bad in [
            "",
            "https://user:pass@proxy:80",
            "proxy:0",
            "p:65536",
            "proxy:80/a",
            "proxy:80?x",
            "file://h:1",
            "host:1\nhost:2",
        ] {
            assert!(Network::normalized(Route::Manual, bad).is_err(), "{bad}");
        }
        for good in [
            "socks5h://[::1]:1080",
            "https://proxy.example:443",
            "127.0.0.1:7890",
        ] {
            assert!(Network::normalized(Route::Manual, good).is_ok());
        }
    }
}
