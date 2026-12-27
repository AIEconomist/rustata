//! Authentication and transport limits every protocol transport must enforce.
//!
//! The protocol crate itself is transport-neutral; these constants are the single source of
//! truth that `rustata serve` (and its tests) implement and that
//! `tests/protocol_fixtures/auth_contract.json` pins.

/// Cookie set by `POST /api/auth/session` after a successful token exchange.
pub const SESSION_COOKIE_NAME: &str = "rustata_session";
/// Lifetime of the session cookie (12 hours).
pub const SESSION_COOKIE_MAX_AGE_SECS: u64 = 43_200;
/// Attributes the session cookie must carry, in order.
pub const SESSION_COOKIE_ATTRIBUTES: [&str; 3] = ["HttpOnly", "SameSite=Strict", "Path=/"];
/// Token exchange endpoint.
pub const AUTH_SESSION_PATH: &str = "/api/auth/session";
/// JSON-RPC over HTTP endpoint.
pub const RPC_PATH: &str = "/api/rpc";
/// JSON-RPC + event push over WebSocket endpoint.
pub const WS_PATH: &str = "/ws";
/// Largest accepted HTTP request body (`413 Payload Too Large` beyond it).
pub const MAX_RPC_BODY_BYTES: usize = 1024 * 1024;
/// Largest accepted WebSocket message (close code 1009 beyond it).
pub const MAX_WS_MESSAGE_BYTES: usize = 1024 * 1024;
/// WebSocket close code for oversized messages.
pub const WS_CLOSE_MESSAGE_TOO_BIG: u16 = 1009;
/// Minimum entropy of generated bearer tokens, in bytes.
pub const MIN_TOKEN_BYTES: usize = 32;

/// `Set-Cookie` header value for a freshly issued session id.
#[must_use]
pub fn session_cookie_header(session_id: &str) -> String {
    format!(
        "{SESSION_COOKIE_NAME}={session_id}; {}; Max-Age={SESSION_COOKIE_MAX_AGE_SECS}",
        SESSION_COOKIE_ATTRIBUTES.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_header_carries_required_attributes() {
        let header = session_cookie_header("abc");
        assert_eq!(
            header,
            "rustata_session=abc; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200"
        );
    }
}
