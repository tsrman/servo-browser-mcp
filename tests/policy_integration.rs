//! Integration tests for PolicyGuard — comprehensive URL policy checks.

use kovax_mcp::policy::{PolicyConfig, PolicyGuard};

#[test]
fn https_public_allowed() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    assert!(guard.check_navigation("https://example.com").is_ok());
    assert!(guard
        .check_navigation("https://api.github.com/repos")
        .is_ok());
    assert!(guard
        .check_navigation("https://docs.rs/chromiumoxide/latest/chromiumoxide/")
        .is_ok());
}

#[test]
fn public_http_blocked_by_default() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    assert!(guard.check_navigation("http://example.com").is_err());
    assert!(guard.check_navigation("http://8.8.8.8/").is_err());
}

#[test]
fn http_allowed_when_configured() {
    let cfg = PolicyConfig {
        allow_http: true,
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_navigation("http://example.com").is_ok());
}

#[test]
fn file_blocked_by_default() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    assert!(guard.check_navigation("file:///etc/passwd").is_err());
}

#[test]
fn other_schemes_blocked() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    assert!(guard.check_navigation("ftp://example.com").is_err());
    assert!(guard.check_navigation("javascript:alert(1)").is_err());
    assert!(guard
        .check_navigation("data:text/html,<h1>hi</h1>")
        .is_err());
}

#[test]
fn local_and_private_http_allowed_by_default() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    for url in [
        "http://127.0.0.1/",
        "http://127.0.0.1:8080/api",
        "http://127.1.2.3:3000/",
        "https://127.0.0.1/",
        "http://localhost/",
        "http://localhost:5173/",
        "https://localhost/",
        "http://sub.localhost/",
        "http://app.local:8080/",
        "http://[::1]:8080/",
        "http://10.0.0.1/",
        "http://172.16.0.1/",
        "http://172.31.255.254/",
        "http://192.168.1.1/",
        "http://[fd00::1]/",
    ] {
        assert!(guard.check_navigation(url).is_ok(), "should allow {url}");
    }
}

#[test]
fn link_local_metadata_and_reserved_blocked_by_default() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    for url in [
        "http://169.254.169.254/",
        "https://169.254.1.1/",
        "http://[::ffff:169.254.169.254]/",
        "http://0.0.0.0/",
        "https://0.0.0.0/",
        "http://[fe80::1]/",
        "http://100.64.0.1/",
    ] {
        assert!(guard.check_navigation(url).is_err(), "should block {url}");
    }
}

#[test]
fn localhost_and_private_networks_blocked_in_strict_mode() {
    let cfg = PolicyConfig {
        allow_local_http: false,
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_navigation("https://localhost").is_err());
    assert!(guard.check_navigation("https://sub.localhost").is_err());
    assert!(guard.check_navigation("https://127.0.0.1").is_err());
    assert!(guard.check_navigation("http://127.0.0.1").is_err());
    assert!(guard.check_navigation("https://0.0.0.0").is_err());
    assert!(guard.check_navigation("https://10.0.0.1").is_err());
    assert!(guard.check_navigation("https://172.16.0.1").is_err());
    assert!(guard.check_navigation("https://192.168.1.1").is_err());
    assert!(guard.check_navigation("https://169.254.1.1").is_err()); // link-local
}

#[test]
fn private_networks_allowed_when_disabled() {
    let cfg = PolicyConfig {
        block_private_networks: false,
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_navigation("https://192.168.1.1").is_ok());
    assert!(guard.check_navigation("https://10.0.0.1").is_ok());
    assert!(guard.check_navigation("https://169.254.1.1").is_ok());
}

#[test]
fn allowlist_exact_match() {
    let cfg = PolicyConfig {
        allow_hosts: vec!["example.com".into()],
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_navigation("https://example.com").is_ok());
    assert!(guard.check_navigation("https://sub.example.com").is_err());
    assert!(guard.check_navigation("https://evil.com").is_err());
    assert!(guard.check_navigation("http://127.0.0.1").is_err());
}

#[test]
fn allowlist_wildcard() {
    let cfg = PolicyConfig {
        allow_hosts: vec!["*.github.com".into()],
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_navigation("https://github.com").is_ok());
    assert!(guard.check_navigation("https://api.github.com").is_ok());
    assert!(guard.check_navigation("https://docs.github.com").is_ok());
    // raw.githubusercontent.com is a different domain, should NOT match *.github.com
    assert!(guard
        .check_navigation("https://raw.githubusercontent.com")
        .is_err());
    assert!(guard.check_navigation("https://evil.com").is_err());
    assert!(guard.check_navigation("https://notgithub.com").is_err());
}

#[test]
fn allowlist_case_insensitive() {
    let cfg = PolicyConfig {
        allow_hosts: vec!["Example.COM".into()],
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_navigation("https://example.com").is_ok());
    assert!(guard.check_navigation("https://EXAMPLE.com").is_ok());
}

#[test]
fn invalid_url_rejected() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    assert!(guard.check_navigation("not a url").is_err());
    assert!(guard.check_navigation("").is_err());
}

#[test]
fn evaluate_js_blocked_by_default() {
    let guard = PolicyGuard::new(PolicyConfig::default());
    assert!(guard.check_evaluate_js().is_err());
}

#[test]
fn evaluate_js_allowed_when_configured() {
    let cfg = PolicyConfig {
        allow_evaluate_js: true,
        ..Default::default()
    };
    let guard = PolicyGuard::new(cfg);
    assert!(guard.check_evaluate_js().is_ok());
}
