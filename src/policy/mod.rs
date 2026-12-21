//! URL and capability policy for agent browsing.

use crate::error::{KovaxError, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PolicyConfig {
    /// If non-empty, only these hostnames (exact or `*.suffix`) are allowed.
    pub allow_hosts: Vec<String>,
    pub block_private_networks: bool,
    pub allow_http: bool,
    /// Allow `http://` (and `https://`) for loopback and private LAN addresses
    /// (`localhost`, `*.localhost`, `*.local`, `127.0.0.0/8`, `::1`, `10.0.0.0/8`,
    /// `172.16.0.0/12`, `192.168.0.0/16`, `fc00::/7`) even when `allow_http` is
    /// false and `block_private_networks` is true. Link-local/metadata and
    /// reserved ranges remain blocked when `block_private_networks` is true.
    pub allow_local_http: bool,
    pub allow_file: bool,
    pub allow_evaluate_js: bool,
    pub max_tabs_per_session: usize,
    pub max_sessions: usize,
    pub navigation_timeout_ms: u64,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            allow_hosts: Vec::new(),
            block_private_networks: true,
            allow_http: false,
            allow_local_http: true,
            allow_file: false,
            allow_evaluate_js: false,
            max_tabs_per_session: 8,
            max_sessions: 1,
            navigation_timeout_ms: 30_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IpClass {
    Public,
    LocalOrPrivateLan,
    LinkLocalOrReserved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiteralHostClass {
    LoopbackHostname,
    LocalHostname,
    Ip(IpClass),
    Hostname,
}

#[derive(Debug, Clone)]
pub struct PolicyGuard {
    config: PolicyConfig,
}

impl PolicyGuard {
    pub fn new(config: PolicyConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &PolicyConfig {
        &self.config
    }

    fn parse_and_check_basics(&self, raw_url: &str) -> Result<(Url, String, LiteralHostClass)> {
        let url = Url::parse(raw_url)
            .map_err(|e| KovaxError::InvalidArgument(format!("invalid url: {e}")))?;

        match url.scheme() {
            "https" | "http" => {}
            "file" if self.config.allow_file => {
                return Err(KovaxError::PolicyDenied(
                    "file:// is disabled (allow_file=false by default)".into(),
                ));
            }
            "file" => {
                return Err(KovaxError::PolicyDenied("file:// is not allowed".into()));
            }
            other => {
                return Err(KovaxError::PolicyDenied(format!(
                    "scheme `{other}` is not allowed"
                )));
            }
        }

        let host = url
            .host_str()
            .ok_or_else(|| KovaxError::InvalidArgument("url missing host".into()))?
            .to_string();

        if !self.config.allow_hosts.is_empty() && !host_allowed(&host, &self.config.allow_hosts) {
            return Err(KovaxError::PolicyDenied(format!(
                "host `{host}` is not in allow_hosts"
            )));
        }

        let host_class = classify_literal_host(&host);
        Ok((url, host, host_class))
    }

    pub fn check_navigation(&self, raw_url: &str) -> Result<Url> {
        let (url, host, host_class) = self.parse_and_check_basics(raw_url)?;

        match host_class {
            LiteralHostClass::Ip(IpClass::LinkLocalOrReserved)
                if self.config.block_private_networks =>
            {
                return Err(KovaxError::PolicyDenied(format!(
                    "link-local/reserved host blocked: {host}"
                )));
            }
            LiteralHostClass::LoopbackHostname
            | LiteralHostClass::LocalHostname
            | LiteralHostClass::Ip(IpClass::LocalOrPrivateLan)
                if self.config.block_private_networks && !self.config.allow_local_http =>
            {
                return Err(KovaxError::PolicyDenied(format!(
                    "private/loopback host blocked: {host}"
                )));
            }
            _ => {}
        }

        if url.scheme() == "http" && !self.config.allow_http {
            let local_allowed = self.config.allow_local_http
                && matches!(
                    host_class,
                    LiteralHostClass::LoopbackHostname
                        | LiteralHostClass::LocalHostname
                        | LiteralHostClass::Ip(IpClass::LocalOrPrivateLan)
                );
            if !local_allowed {
                return Err(KovaxError::PolicyDenied(format!(
                    "scheme `http` is not allowed for host `{host}`"
                )));
            }
        }

        Ok(url)
    }

    /// Async navigation check that also resolves DNS to defeat SSRF via
    /// hostnames that resolve to link-local/metadata/reserved addresses, and
    /// to verify whether `http://` targets a local/private host or a public one.
    pub async fn check_navigation_resolved(&self, raw_url: &str) -> Result<Url> {
        let (url, host, host_class) = self.parse_and_check_basics(raw_url)?;

        match host_class {
            LiteralHostClass::Ip(ip_class) => {
                if ip_class == IpClass::LinkLocalOrReserved && self.config.block_private_networks {
                    return Err(KovaxError::PolicyDenied(format!(
                        "link-local/reserved host blocked: {host}"
                    )));
                }
                if ip_class == IpClass::LocalOrPrivateLan
                    && self.config.block_private_networks
                    && !self.config.allow_local_http
                {
                    return Err(KovaxError::PolicyDenied(format!(
                        "private/loopback host blocked: {host}"
                    )));
                }
                if url.scheme() == "http" && !self.config.allow_http {
                    let local_allowed =
                        self.config.allow_local_http && ip_class == IpClass::LocalOrPrivateLan;
                    if !local_allowed {
                        return Err(KovaxError::PolicyDenied(format!(
                            "scheme `http` is not allowed for host `{host}`"
                        )));
                    }
                }
                return Ok(url);
            }
            LiteralHostClass::LoopbackHostname => {
                if self.config.block_private_networks && !self.config.allow_local_http {
                    return Err(KovaxError::PolicyDenied(format!(
                        "private/loopback host blocked: {host}"
                    )));
                }
                if url.scheme() == "http"
                    && !self.config.allow_http
                    && !self.config.allow_local_http
                {
                    return Err(KovaxError::PolicyDenied(format!(
                        "scheme `http` is not allowed for host `{host}`"
                    )));
                }
                return Ok(url);
            }
            LiteralHostClass::LocalHostname | LiteralHostClass::Hostname => {}
        }

        if url.scheme() == "http" && !self.config.allow_http && !self.config.allow_local_http {
            return Err(KovaxError::PolicyDenied(format!(
                "scheme `http` is not allowed for host `{host}`"
            )));
        }

        if !self.config.block_private_networks
            && (url.scheme() == "https" || self.config.allow_http)
        {
            return Ok(url);
        }

        // Strip IPv6 brackets before DNS lookup if ever present; hostnames are unaffected.
        let lookup_host = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(&host);

        // Fail closed: if DNS resolution fails we cannot verify whether the host
        // is public, private LAN, or link-local/metadata.
        let addrs =
            tokio::net::lookup_host((lookup_host, url.port_or_known_default().unwrap_or(443)))
                .await
                .map_err(|e| {
                    KovaxError::PolicyDenied(format!(
                        "DNS resolution failed for `{host}`: {e} (fail closed)"
                    ))
                })?;

        let mut saw_addr = false;
        for addr in addrs {
            saw_addr = true;
            match classify_ip(addr.ip()) {
                IpClass::LinkLocalOrReserved => {
                    if self.config.block_private_networks {
                        return Err(KovaxError::PolicyDenied(format!(
                            "host `{host}` resolves to a blocked link-local/reserved address: {}",
                            addr.ip()
                        )));
                    }
                    if url.scheme() == "http" && !self.config.allow_http {
                        return Err(KovaxError::PolicyDenied(format!(
                            "scheme `http` is not allowed for host `{host}` (resolved to {})",
                            addr.ip()
                        )));
                    }
                }
                IpClass::LocalOrPrivateLan => {
                    if self.config.block_private_networks && !self.config.allow_local_http {
                        return Err(KovaxError::PolicyDenied(format!(
                            "host `{host}` resolves to a blocked address: {}",
                            addr.ip()
                        )));
                    }
                }
                IpClass::Public => {
                    if url.scheme() == "http" && !self.config.allow_http {
                        return Err(KovaxError::PolicyDenied(format!(
                            "scheme `http` is not allowed for public host `{host}` (resolved to {})",
                            addr.ip()
                        )));
                    }
                }
            }
        }

        if !saw_addr {
            return Err(KovaxError::PolicyDenied(format!(
                "DNS resolution returned no addresses for `{host}` (fail closed)"
            )));
        }

        Ok(url)
    }

    pub fn check_evaluate_js(&self) -> Result<()> {
        if self.config.allow_evaluate_js {
            Ok(())
        } else {
            Err(KovaxError::PolicyDenied(
                "evaluate_js is disabled by policy".into(),
            ))
        }
    }
}

fn host_allowed(host: &str, allow: &[String]) -> bool {
    let host = host.to_ascii_lowercase();
    allow.iter().any(|pattern| {
        let p = pattern.to_ascii_lowercase();
        if let Some(suffix) = p.strip_prefix("*.") {
            host == suffix || host.ends_with(&format!(".{suffix}"))
        } else {
            host == p
        }
    })
}

fn classify_literal_host(host: &str) -> LiteralHostClass {
    let h = host.to_ascii_lowercase();

    // IPv6 literals may arrive with or without brackets depending on the URL
    // parser (`[fd00::1]` vs `fd00::1`). Strip brackets so both parse as IP.
    let ip_str = h
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&h);

    if let Ok(ip) = ip_str.parse::<IpAddr>() {
        return LiteralHostClass::Ip(classify_ip(ip));
    }

    let normalized = h.trim_end_matches('.');
    if normalized == "localhost" || normalized.ends_with(".localhost") {
        return LiteralHostClass::LoopbackHostname;
    }

    if normalized.ends_with(".local") && normalized.len() > ".local".len() {
        return LiteralHostClass::LocalHostname;
    }

    LiteralHostClass::Hostname
}

/// Classify an IP address into public, local/private LAN, or link-local/reserved.
///
/// - `LocalOrPrivateLan`: `127.0.0.0/8`, `::1`, `10.0.0.0/8`, `172.16.0.0/12`,
///   `192.168.0.0/16`, `fc00::/7`.
/// - `LinkLocalOrReserved`: `169.254.0.0/16`, `fe80::/10`, `0.0.0.0/8`, `::`,
///   `255.255.255.255`, `100.64.0.0/10`.
/// - IPv4-mapped (`::ffff:a.b.c.d`) and deprecated IPv4-compatible (`::a.b.c.d`)
///   addresses are unwrapped and classified by their embedded IPv4 address.
fn classify_ip(ip: IpAddr) -> IpClass {
    match ip {
        IpAddr::V4(v4) => classify_ipv4(v4),
        IpAddr::V6(v6) => classify_ipv6(v6),
    }
}

fn classify_ipv4(v4: Ipv4Addr) -> IpClass {
    let octets = v4.octets();
    if v4.is_link_local()
        || v4.is_unspecified()
        || octets[0] == 0
        || v4.is_broadcast()
        // Carrier-grade NAT (100.64.0.0/10).
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
    {
        return IpClass::LinkLocalOrReserved;
    }

    if v4.is_loopback() || v4.is_private() {
        return IpClass::LocalOrPrivateLan;
    }

    IpClass::Public
}

fn classify_ipv6(v6: Ipv6Addr) -> IpClass {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return classify_ipv4(v4);
    }

    if v6.is_unspecified() {
        return IpClass::LinkLocalOrReserved;
    }

    if v6.is_loopback() {
        return IpClass::LocalOrPrivateLan;
    }

    let seg = v6.segments();
    // Unique-local addresses: fc00::/7 (first 7 bits = 1111110).
    if (seg[0] & 0xfe00) == 0xfc00 {
        return IpClass::LocalOrPrivateLan;
    }

    // Link-local: fe80::/10.
    if (seg[0] & 0xffc0) == 0xfe80 {
        return IpClass::LinkLocalOrReserved;
    }

    // Deprecated IPv4-compatible IPv6 (::x.x.x.x) in ::/96.
    if seg[..6] == [0; 6] {
        let embedded = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return classify_ipv4(embedded);
    }

    IpClass::Public
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strict_config() -> PolicyConfig {
        PolicyConfig {
            allow_local_http: false,
            ..PolicyConfig::default()
        }
    }

    #[test]
    fn allows_https_public() {
        let guard = PolicyGuard::new(PolicyConfig::default());
        assert!(guard.check_navigation("https://example.com/x").is_ok());
    }

    #[test]
    fn allows_local_and_private_http_and_https_by_default() {
        let guard = PolicyGuard::new(PolicyConfig::default());
        for url in [
            "http://127.0.0.1/",
            "http://127.0.0.1:8080/api",
            "http://127.0.1.1:8080/",
            "https://127.0.0.1/",
            "http://localhost/",
            "http://localhost:3000/",
            "https://localhost/admin",
            "http://sub.localhost:5173/",
            "http://localhost./",
            "http://[::1]:8080/",
            "https://[::1]/",
            "http://[::ffff:127.0.0.1]:8080/",
            "http://10.0.0.1/",
            "http://172.16.0.1/",
            "http://172.31.255.254/",
            "http://192.168.1.10:3000/",
            "http://[fd00::1]/",
            "http://[fc00::1]/",
            "http://mybox.local:8000/",
        ] {
            assert!(
                guard.check_navigation(url).is_ok(),
                "expected default policy to allow {url}"
            );
        }
    }

    #[test]
    fn blocks_public_http_by_default() {
        let guard = PolicyGuard::new(PolicyConfig::default());
        assert!(guard.check_navigation("http://example.com").is_err());
        assert!(guard.check_navigation("http://8.8.8.8/").is_err());
    }

    #[test]
    fn blocks_link_local_metadata_and_reserved_by_default() {
        let guard = PolicyGuard::new(PolicyConfig::default());
        for url in [
            "http://169.254.169.254/",
            "https://169.254.169.254/",
            "http://[::ffff:169.254.169.254]/",
            "https://[::ffff:169.254.169.254]/",
            "http://[fe80::1]/",
            "https://[fe80::1]/",
            "http://0.0.0.0/",
            "https://0.0.0.0/",
            "http://100.64.0.1/",
            "http://255.255.255.255/",
        ] {
            assert!(
                guard.check_navigation(url).is_err(),
                "expected default policy to block {url}"
            );
        }
    }

    #[test]
    fn strict_mode_blocks_localhost_and_private_lan() {
        let guard = PolicyGuard::new(strict_config());
        for url in [
            "https://localhost/admin",
            "http://localhost/",
            "http://127.0.0.1/",
            "https://192.168.1.1/",
            "http://10.0.0.1/",
            "https://[fd00::1]/",
            "https://[::ffff:127.0.0.1]/",
            "http://mybox.local/",
        ] {
            assert!(
                guard.check_navigation(url).is_err(),
                "expected strict policy to block {url}"
            );
        }
    }

    #[test]
    fn allowlist_works_and_restricts_local_hosts() {
        let cfg = PolicyConfig {
            allow_hosts: vec!["example.com".into(), "*.github.com".into()],
            ..PolicyConfig::default()
        };
        let guard = PolicyGuard::new(cfg);
        assert!(guard.check_navigation("https://example.com").is_ok());
        assert!(guard.check_navigation("https://api.github.com").is_ok());
        assert!(guard.check_navigation("https://evil.com").is_err());
        assert!(guard.check_navigation("http://127.0.0.1:8080/").is_err());
    }

    #[test]
    fn classify_ip_handles_all_ranges_and_v4_compatible() {
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))),
            IpClass::LinkLocalOrReserved
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255))),
            IpClass::LinkLocalOrReserved
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0))),
            IpClass::LinkLocalOrReserved
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))),
            IpClass::LinkLocalOrReserved
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))),
            IpClass::LocalOrPrivateLan
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
            IpClass::LocalOrPrivateLan
        );
        assert_eq!(
            classify_ip("::169.254.169.254".parse::<IpAddr>().unwrap()),
            IpClass::LinkLocalOrReserved
        );
        assert_eq!(
            classify_ip("::127.0.0.1".parse::<IpAddr>().unwrap()),
            IpClass::LocalOrPrivateLan
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))),
            IpClass::Public
        );
        assert_eq!(
            classify_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))),
            IpClass::Public
        );
    }

    #[tokio::test]
    async fn resolved_check_allows_local_http_and_blocks_metadata_and_public_http() {
        let guard = PolicyGuard::new(PolicyConfig::default());
        assert!(guard
            .check_navigation_resolved("http://127.0.0.1:8080/")
            .await
            .is_ok());
        assert!(guard
            .check_navigation_resolved("http://localhost:3000/")
            .await
            .is_ok());
        assert!(guard
            .check_navigation_resolved("http://sub.localhost:3000/")
            .await
            .is_ok());
        assert!(guard
            .check_navigation_resolved("http://192.168.1.1:8080/")
            .await
            .is_ok());
        assert!(guard
            .check_navigation_resolved("http://169.254.169.254/")
            .await
            .is_err());
        assert!(guard
            .check_navigation_resolved("http://8.8.8.8/")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn resolved_check_blocks_localhost_in_strict_mode() {
        let guard = PolicyGuard::new(strict_config());
        assert!(guard
            .check_navigation_resolved("https://localhost/")
            .await
            .is_err());
    }
}
