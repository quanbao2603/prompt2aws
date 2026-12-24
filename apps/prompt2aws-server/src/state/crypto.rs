//! Layer-0 cryptographic token generation and constant-time comparison helpers (`P0-1`, `P0-4`, `S2-5`).

use p2a_application::AuthModelFacade;
use p2a_ports::EntropySourcePort;
use zeroize::Zeroize;

pub const TOKEN_HEADER_NAME: &str = "x-p2a-token";
pub const MCP_TOKEN_HEADER_NAME: &str = "x-p2a-mcp-token";
pub const ROTATED_TOKEN_HEADER_NAME: &str = "x-p2a-session-rotated";
pub const ROTATED_TOKEN_WIRE_NAME: &str = "X-P2A-Session-Rotated";

fn generate_256bit_hex_with(
    entropy: &dyn EntropySourcePort,
    label: &str,
) -> Result<String, String> {
    let mut hi = entropy
        .random_nonce_128()
        .map_err(|err| format!("CSPRNG failed while generating {label}: {err}"))?;
    let mut lo = entropy
        .random_nonce_128()
        .map_err(|err| format!("CSPRNG failed while generating {label}: {err}"))?;
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(&hi);
    bytes[16..].copy_from_slice(&lo);
    hi.zeroize();
    lo.zeroize();
    let encoded = hex::encode(bytes);
    bytes.zeroize();
    Ok(encoded)
}

/// Generates a 256-bit cryptographically random session token via injected [`EntropySourcePort`].
///
/// Hard-fails if the OS CSPRNG is unavailable — zero predictable fallback (`P0-1`, `P0-4`, `S2-5`).
pub fn generate_session_token_with(entropy: &dyn EntropySourcePort) -> Result<String, String> {
    generate_256bit_hex_with(entropy, "local session token")
}

/// Generates a dedicated 256-bit cryptographically random `mcp_http_token` via injected [`EntropySourcePort`].
pub fn generate_mcp_http_token_with(entropy: &dyn EntropySourcePort) -> Result<String, String> {
    generate_256bit_hex_with(entropy, "MCP HTTP token")
}

/// Generates a 256-bit random token via [`AuthModelFacade::random_nonce_hex`].
pub fn generate_token_256_from_auth(auth: &AuthModelFacade<'_>) -> Result<String, String> {
    let a = auth.random_nonce_hex().map_err(|err| err.to_string())?;
    let b = auth.random_nonce_hex().map_err(|err| err.to_string())?;
    Ok(format!("{a}{b}"))
}

/// Constant-time byte comparison to prevent timing side-channels on `X-P2A-Token`.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
