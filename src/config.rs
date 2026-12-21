//! Configuration loading from `config/default.toml` and environment overrides.

use crate::content_block::ContentBlockConfig;
use crate::policy::PolicyConfig;
use crate::ratelimit::RateLimitConfig;
use serde::Deserialize;
use std::path::Path;

/// Top-level application config mirroring `config/default.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub policy: PolicySection,
    pub observation: ObservationSection,
    pub backend: BackendSection,
    pub transport: TransportSection,
    pub audit: AuditSection,
    pub rate_limit: RateLimitSection,
    pub content_block: ContentBlockSection,
    pub cookies: CookieSection,
    pub tls: TlsSection,
    pub extractor: Vec<ExtractorSection>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ExtractorSection {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub url_pattern: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PolicySection {
    pub allow_hosts: Vec<String>,
    pub block_private_networks: bool,
    pub allow_http: bool,
    pub allow_local_http: bool,
    pub allow_file: bool,
    pub allow_evaluate_js: bool,
    pub max_tabs_per_session: usize,
    pub max_sessions: usize,
    pub navigation_timeout_ms: u64,
}

impl Default for PolicySection {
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

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ObservationSection {
    pub default_format: String,
    pub max_snapshot_chars: usize,
}

impl Default for ObservationSection {
    fn default() -> Self {
        Self {
            default_format: "a11y".into(),
            max_snapshot_chars: 48_000,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BackendSection {
    /// Always `servo` (only supported backend).
    pub kind: String,
}

impl Default for BackendSection {
    fn default() -> Self {
        Self {
            kind: "servo".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TransportSection {
    pub kind: String,
    pub port: u16,
    pub bind: String,
    /// Bearer token for HTTP transport. Required when binding to a non-loopback
    /// address. Set via KOVAX_HTTP_TOKEN env var or this config field.
    pub http_token: String,
}

impl Default for TransportSection {
    fn default() -> Self {
        Self {
            kind: "stdio".into(),
            port: 3000,
            bind: "127.0.0.1".into(),
            http_token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AuditSection {
    /// Path to audit log file. Empty = disabled.
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RateLimitSection {
    pub enabled: bool,
    pub max_navigations_per_min: u32,
    pub max_snapshots_per_min: u32,
    pub max_clicks_per_min: u32,
    pub max_fills_per_min: u32,
}

impl Default for RateLimitSection {
    fn default() -> Self {
        Self {
            enabled: false,
            max_navigations_per_min: 60,
            max_snapshots_per_min: 120,
            max_clicks_per_min: 120,
            max_fills_per_min: 60,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ContentBlockSection {
    pub enabled: bool,
    pub extra_block_domains: Vec<String>,
    pub allow_domains: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CookieSection {
    /// Directory for cookie persistence. Empty = disabled.
    /// Set KOVAX_COOKIES_DIR env var to override.
    pub dir: String,
    /// Optional profile label loaded/saved for the single agent process.
    /// Set KOVAX_COOKIE_PROFILE env var to override.
    pub profile: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TlsSection {
    /// Optional path to an extra PEM CA bundle loaded alongside system root CAs.
    /// System root certificates are used by default via `rustls-platform-verifier`
    /// (on Linux this respects `SSL_CERT_FILE` / `SSL_CERT_DIR` and probes standard
    /// system bundles such as `/etc/ssl/certs/ca-certificates.crt`).
    /// Set `KOVAX_CERTIFICATE_PATH` env var to override.
    pub certificate_path: String,
}

impl AppConfig {
    /// Load config from a TOML file, falling back to defaults for missing fields.
    ///
    /// Search order:
    /// 1. `KOVAX_CONFIG` env var (explicit path)
    /// 2. `config/default.toml` relative to CWD
    /// 3. Built-in defaults
    pub fn load() -> Self {
        // 1. Explicit env var
        if let Ok(path) = std::env::var("KOVAX_CONFIG") {
            if let Ok(config) = Self::load_file(Path::new(&path)) {
                tracing::info!("loaded config from KOVAX_CONFIG={path}");
                return config;
            }
            tracing::warn!("KOVAX_CONFIG={path} not found or invalid, using defaults");
        }

        // 2. Default config file
        let default_path = Path::new("config/default.toml");
        if default_path.exists() {
            if let Ok(config) = Self::load_file(default_path) {
                tracing::info!("loaded config from config/default.toml");
                return config;
            }
        }

        // 3. Pure defaults
        tracing::info!("using built-in default config");
        Self::default()
    }

    fn load_file(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let config: AppConfig = toml::from_str(&content)?;
        Ok(config)
    }

    /// Convert to `PolicyConfig`, applying optional environment overrides:
    /// `KOVAX_ALLOW_LOCAL_HTTP`, `KOVAX_ALLOW_HTTP`, and `KOVAX_BLOCK_PRIVATE_NETWORKS`.
    pub fn to_policy_config(&self) -> PolicyConfig {
        let block_private_networks = std::env::var("KOVAX_BLOCK_PRIVATE_NETWORKS")
            .ok()
            .and_then(|v| parse_bool_flag(&v))
            .unwrap_or(self.policy.block_private_networks);
        let allow_http = std::env::var("KOVAX_ALLOW_HTTP")
            .ok()
            .and_then(|v| parse_bool_flag(&v))
            .unwrap_or(self.policy.allow_http);
        let allow_local_http = std::env::var("KOVAX_ALLOW_LOCAL_HTTP")
            .ok()
            .and_then(|v| parse_bool_flag(&v))
            .unwrap_or(self.policy.allow_local_http);

        PolicyConfig {
            allow_hosts: self.policy.allow_hosts.clone(),
            block_private_networks,
            allow_http,
            allow_local_http,
            allow_file: self.policy.allow_file,
            allow_evaluate_js: self.policy.allow_evaluate_js,
            max_tabs_per_session: self.policy.max_tabs_per_session,
            max_sessions: self.policy.max_sessions,
            navigation_timeout_ms: self.policy.navigation_timeout_ms,
        }
    }

    /// Resolve backend kind: env var overrides config file.
    pub fn resolve_backend_kind(&self) -> String {
        std::env::var("KOVAX_BACKEND")
            .unwrap_or_else(|_| self.backend.kind.clone())
            .to_lowercase()
    }

    /// Resolve transport kind: env var overrides config file.
    pub fn resolve_transport_kind(&self) -> String {
        std::env::var("KOVAX_TRANSPORT")
            .unwrap_or_else(|_| self.transport.kind.clone())
            .to_lowercase()
    }

    /// Resolve HTTP port: env var overrides config file.
    pub fn resolve_port(&self) -> u16 {
        std::env::var("KOVAX_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(self.transport.port)
    }

    /// Resolve HTTP bind address: env var overrides config file.
    /// Default is 127.0.0.1 (loopback only).
    pub fn resolve_bind(&self) -> String {
        std::env::var("KOVAX_BIND").unwrap_or_else(|_| self.transport.bind.clone())
    }

    /// Resolve HTTP bearer token: env var overrides config file.
    pub fn resolve_http_token(&self) -> Option<String> {
        std::env::var("KOVAX_HTTP_TOKEN")
            .ok()
            .filter(|t| !t.is_empty())
            .or_else(|| {
                if self.transport.http_token.is_empty() {
                    None
                } else {
                    Some(self.transport.http_token.clone())
                }
            })
    }

    /// Check whether a bind address is loopback (127.0.0.1, ::1, localhost).
    pub fn is_loopback_bind(bind: &str) -> bool {
        matches!(bind, "127.0.0.1" | "::1" | "localhost")
    }

    /// Optional cookie profile name loaded at startup (`KOVAX_COOKIE_PROFILE`).
    pub fn resolve_cookie_profile(&self) -> Option<String> {
        std::env::var("KOVAX_COOKIE_PROFILE")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if self.cookies.profile.is_empty() {
                    None
                } else {
                    Some(self.cookies.profile.clone())
                }
            })
    }

    /// Build `RateLimitConfig` from the config file.
    pub fn to_rate_limit_config(&self) -> RateLimitConfig {
        if !self.rate_limit.enabled {
            return RateLimitConfig {
                max_navigations_per_min: 0,
                max_snapshots_per_min: 0,
                max_clicks_per_min: 0,
                max_fills_per_min: 0,
            };
        }
        RateLimitConfig {
            max_navigations_per_min: self.rate_limit.max_navigations_per_min,
            max_snapshots_per_min: self.rate_limit.max_snapshots_per_min,
            max_clicks_per_min: self.rate_limit.max_clicks_per_min,
            max_fills_per_min: self.rate_limit.max_fills_per_min,
        }
    }

    /// Build `ContentBlockConfig` from the config file.
    pub fn to_content_block_config(&self) -> ContentBlockConfig {
        ContentBlockConfig {
            enabled: self.content_block.enabled,
            extra_block_domains: self.content_block.extra_block_domains.clone(),
            allow_domains: self.content_block.allow_domains.clone(),
        }
    }

    /// Resolve audit log path: env var overrides config file.
    pub fn resolve_audit_path(&self) -> Option<String> {
        std::env::var("KOVAX_AUDIT_LOG").ok().or_else(|| {
            if self.audit.path.is_empty() {
                None
            } else {
                Some(self.audit.path.clone())
            }
        })
    }

    /// Resolve cookie store directory: env var overrides config file.
    pub fn resolve_cookies_dir(&self) -> String {
        std::env::var("KOVAX_COOKIES_DIR").unwrap_or_else(|_| self.cookies.dir.clone())
    }

    /// Resolve optional extra PEM CA bundle path: `KOVAX_CERTIFICATE_PATH` overrides config file.
    pub fn resolve_certificate_path(&self) -> Option<String> {
        std::env::var("KOVAX_CERTIFICATE_PATH")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if self.tls.certificate_path.is_empty() {
                    None
                } else {
                    Some(self.tls.certificate_path.clone())
                }
            })
    }

    /// Get custom extractor definitions from config.
    pub fn to_extractor_defs(&self) -> Vec<crate::extractor::ExtractorDef> {
        self.extractor
            .iter()
            .filter(|e| !e.name.is_empty() && !e.script.is_empty())
            .map(|e| crate::extractor::ExtractorDef {
                name: e.name.clone(),
                description: e.description.clone(),
                script: e.script.clone(),
                url_pattern: e.url_pattern.clone(),
            })
            .collect()
    }
}

fn parse_bool_flag(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_expected_values() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.backend.kind, "servo");
        assert!(cfg.policy.block_private_networks);
        assert!(!cfg.policy.allow_http);
        assert!(cfg.policy.allow_local_http);
        assert_eq!(cfg.observation.default_format, "a11y");
        assert!(cfg.tls.certificate_path.is_empty());
        assert_eq!(cfg.resolve_certificate_path(), None);
    }

    #[test]
    fn parse_toml_string() {
        let toml_str = r#"
[policy]
allow_hosts = ["example.com"]
block_private_networks = false
allow_http = true
allow_local_http = false

[backend]
kind = "servo"

[tls]
certificate_path = "/etc/ssl/certs/custom.pem"
"#;
        let cfg: AppConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.backend.kind, "servo");
        assert_eq!(cfg.policy.allow_hosts, vec!["example.com"]);
        assert!(!cfg.policy.block_private_networks);
        assert!(cfg.policy.allow_http);
        assert!(!cfg.policy.allow_local_http);
        assert_eq!(cfg.tls.certificate_path, "/etc/ssl/certs/custom.pem");
        assert_eq!(
            cfg.resolve_certificate_path(),
            Some("/etc/ssl/certs/custom.pem".into())
        );
    }

    #[test]
    fn default_toml_parses_with_local_http_enabled() {
        let cfg = AppConfig::load_file(Path::new("config/default.toml")).unwrap();
        assert!(cfg.policy.block_private_networks);
        assert!(!cfg.policy.allow_http);
        assert!(cfg.policy.allow_local_http);
        assert!(cfg.tls.certificate_path.is_empty());
        assert_eq!(cfg.resolve_certificate_path(), None);
    }

    #[test]
    fn parse_bool_flag_accepts_common_values() {
        for v in ["1", "true", "TRUE", "yes", " on "] {
            assert_eq!(parse_bool_flag(v), Some(true), "expected true for {v:?}");
        }
        for v in ["0", "false", "FALSE", "no", " off "] {
            assert_eq!(parse_bool_flag(v), Some(false), "expected false for {v:?}");
        }
        assert_eq!(parse_bool_flag(""), None);
        assert_eq!(parse_bool_flag("maybe"), None);
    }

    #[test]
    fn to_policy_config_maps_fields() {
        let cfg = AppConfig::default();
        let policy = cfg.to_policy_config();
        assert!(policy.block_private_networks);
        assert!(!policy.allow_http);
        assert!(policy.allow_local_http);
        assert_eq!(policy.max_sessions, 1);
    }

    #[test]
    fn env_overrides_backend_kind() {
        let cfg = AppConfig::default();
        let kind = cfg.resolve_backend_kind();
        assert_eq!(kind, "servo");
    }

    #[test]
    fn default_bind_is_loopback() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.transport.bind, "127.0.0.1");
        assert!(AppConfig::is_loopback_bind(&cfg.transport.bind));
    }

    #[test]
    fn is_loopback_bind_detects_correctly() {
        assert!(AppConfig::is_loopback_bind("127.0.0.1"));
        assert!(AppConfig::is_loopback_bind("::1"));
        assert!(AppConfig::is_loopback_bind("localhost"));
        assert!(!AppConfig::is_loopback_bind("0.0.0.0"));
        assert!(!AppConfig::is_loopback_bind("192.168.1.1"));
        assert!(!AppConfig::is_loopback_bind(""));
    }

    #[test]
    fn resolve_http_token_from_config() {
        let mut cfg = AppConfig::default();
        cfg.transport.http_token = "test-token".into();
        assert_eq!(cfg.resolve_http_token(), Some("test-token".into()));
    }

    #[test]
    fn resolve_http_token_empty_is_none() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.resolve_http_token(), None);
    }
}
