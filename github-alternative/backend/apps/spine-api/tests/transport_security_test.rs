//! Security regression (P2-5): transport-security policy must not trust
//! client-spoofable headers by default. `Host: localhost` and
//! `X-Forwarded-Proto: https` are ignored unless the deployment explicitly
//! opts in (SPINE_TRUST_PROXY / SPINE_ALLOW_PLAINTEXT_LOOPBACK).

use axum::http::{header, HeaderMap, HeaderValue};
use spine_api::api::routes_lfs::TransportSecurityPolicy;
use std::str::FromStr;

fn headers_with_host(host: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::HOST, HeaderValue::from_str(host).unwrap());
    h
}

fn headers_with_xfp(proto: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("X-Forwarded-Proto", HeaderValue::from_str(proto).unwrap());
    h
}

#[test]
fn plaintext_allowed_when_https_not_required() {
    let policy = TransportSecurityPolicy {
        require_https: false,
        trust_proxy: false,
        allow_plaintext_loopback: false,
    };
    assert!(policy.evaluate(&HeaderMap::new()).is_ok());
}

#[test]
fn spoofed_host_localhost_does_not_bypass_https_requirement() {
    let policy = TransportSecurityPolicy {
        require_https: true,
        trust_proxy: false,
        allow_plaintext_loopback: false,
    };
    // Previously this was allowed: the Host header alone granted the
    // loopback exemption, so any attacker could send Host: localhost.
    assert!(policy.evaluate(&headers_with_host("localhost")).is_err());
    assert!(policy
        .evaluate(&headers_with_host("127.0.0.1:8080"))
        .is_err());
    assert!(policy.evaluate(&headers_with_host("[::1]")).is_err());
}

#[test]
fn spoofed_forwarded_proto_does_not_bypass_https_requirement() {
    let policy = TransportSecurityPolicy {
        require_https: true,
        trust_proxy: false,
        allow_plaintext_loopback: false,
    };
    assert!(policy.evaluate(&headers_with_xfp("https")).is_err());
}

#[test]
fn trusted_proxy_forwarded_proto_is_honored() {
    let policy = TransportSecurityPolicy {
        require_https: true,
        trust_proxy: true,
        allow_plaintext_loopback: false,
    };
    assert!(policy.evaluate(&headers_with_xfp("https")).is_ok());
    assert!(policy.evaluate(&headers_with_xfp("http")).is_err());
}

#[test]
fn loopback_exemption_requires_explicit_opt_in() {
    let opted_in = TransportSecurityPolicy {
        require_https: true,
        trust_proxy: false,
        allow_plaintext_loopback: true,
    };
    assert!(opted_in.evaluate(&headers_with_host("localhost")).is_ok());
    assert!(opted_in
        .evaluate(&headers_with_host("evil.example"))
        .is_err());
}
