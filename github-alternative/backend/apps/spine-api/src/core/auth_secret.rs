//! Capability-ticket signing key resolution.
//!
//! Security context: the default HMAC key (`spine_net::auth::DEFAULT_SECRET_KEY`)
//! is a public constant published in this repository. Any deployment that signs
//! capability tickets with it lets anyone forge Admin tickets for any repository.
//! Under the `core-forge-v1` profile the server must therefore refuse to start
//! with an unset or default key, and ticket signing must use the configured key.

use crate::core::profile::DeploymentProfile;
use spine_net::auth::DEFAULT_SECRET_KEY;

/// Parses a secret key string with the same semantics as `spine-daemon`:
/// 64 hexadecimal characters decode to 32 bytes; any other value is used as
/// raw bytes, zero-padded or truncated to 32.
pub fn parse_auth_secret_key(key_str: &str) -> [u8; 32] {
    let trimmed = key_str.trim();
    if trimmed.len() == 64 {
        if let Ok(oid) = spine_core::ObjectId::from_hex(trimmed) {
            return *oid.as_bytes();
        }
    }
    let bytes = key_str.as_bytes();
    let mut secret = [0u8; 32];
    let copy_len = bytes.len().min(32);
    secret[..copy_len].copy_from_slice(&bytes[..copy_len]);
    secret
}

/// Resolves the capability-ticket signing key from the configured secret.
///
/// `env_value` is the first non-empty value of `SPINE_AUTH_SECRET_KEY` /
/// `SPINE_LFS_SECRET` (mirrors `validate_production_secrets`). Under
/// `core-forge-v1`, an unset value or the public development default is a
/// fatal configuration error. Under development/test profiles the historic
/// default is retained so local workflows keep working.
pub fn resolve_auth_secret_key(
    profile: &DeploymentProfile,
    env_value: Option<&str>,
) -> Result<[u8; 32], String> {
    let trimmed = env_value.map(str::trim).filter(|s| !s.is_empty());
    if let Some(value) = trimmed {
        let key = parse_auth_secret_key(value);
        if matches!(profile, DeploymentProfile::CoreForge) && key == *DEFAULT_SECRET_KEY {
            return Err(
                "the configured secret key equals the public development default; \
                 refusing to sign capability tickets with a forgeable key under core-forge-v1"
                    .to_string(),
            );
        }
        return Ok(key);
    }
    if matches!(profile, DeploymentProfile::CoreForge) {
        return Err(
            "SPINE_AUTH_SECRET_KEY (or SPINE_LFS_SECRET) must be set under the core-forge-v1 \
             profile; refusing to start without a configured capability-ticket signing key"
                .to_string(),
        );
    }
    Ok(*DEFAULT_SECRET_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUSTOM_ASCII: &str = "custom-signing-key-for-unit-tests-32x";
    const CUSTOM_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    #[test]
    fn parse_matches_daemon_semantics() {
        // 64 hex chars decode to bytes.
        let hex_key = parse_auth_secret_key(CUSTOM_HEX);
        assert_eq!(hex_key[0], 0x00);
        assert_eq!(hex_key[1], 0x01);
        assert_eq!(hex_key[31], 0x1f);
        // Shorter values are zero-padded ASCII (daemon parity).
        let short = parse_auth_secret_key("abc");
        assert_eq!(&short[..3], b"abc");
        assert!(short[3..].iter().all(|&b| b == 0));
    }

    #[test]
    fn coreforge_rejects_unset_and_default() {
        assert!(resolve_auth_secret_key(&DeploymentProfile::CoreForge, None).is_err());
        assert!(resolve_auth_secret_key(&DeploymentProfile::CoreForge, Some("   ")).is_err());
        assert!(resolve_auth_secret_key(
            &DeploymentProfile::CoreForge,
            Some("spine-development-auth-secret-32")
        )
        .is_err());
    }

    #[test]
    fn coreforge_accepts_custom_key() {
        let key =
            resolve_auth_secret_key(&DeploymentProfile::CoreForge, Some(CUSTOM_ASCII)).unwrap();
        assert_eq!(key, parse_auth_secret_key(CUSTOM_ASCII));
        assert_ne!(key, *DEFAULT_SECRET_KEY);
    }

    #[test]
    fn development_profile_retains_default_when_unset() {
        let key = resolve_auth_secret_key(&DeploymentProfile::Development, None).unwrap();
        assert_eq!(key, *DEFAULT_SECRET_KEY);
        let custom =
            resolve_auth_secret_key(&DeploymentProfile::Development, Some(CUSTOM_HEX)).unwrap();
        assert_eq!(custom, parse_auth_secret_key(CUSTOM_HEX));
    }

    #[test]
    fn ticket_signed_with_custom_key_rejects_default_key_verification() {
        use spine_net::auth::{CapabilityTicket, Role};
        let now = 1_700_000_000_000_000_000i64;
        let ticket = CapabilityTicket::new(
            "user-1".into(),
            "alice".into(),
            "repo-1".into(),
            "alice_repo".into(),
            Role::Admin,
            3600 * 1_000_000_000,
            now,
        );
        let custom = parse_auth_secret_key(CUSTOM_ASCII);
        let signed = ticket.encode_and_sign(&custom);
        // Verifies with the configured key...
        assert!(CapabilityTicket::decode_and_verify(&signed, &custom, now).is_ok());
        // ...and is rejected when a verifier still uses the public default.
        assert!(CapabilityTicket::decode_and_verify(&signed, DEFAULT_SECRET_KEY, now).is_err());
        // A ticket signed with the public default is rejected by a custom-key verifier.
        let forged = ticket.encode_and_sign(DEFAULT_SECRET_KEY);
        assert!(CapabilityTicket::decode_and_verify(&forged, &custom, now).is_err());
    }
}
