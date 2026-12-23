use std::{collections::BTreeMap, error::Error, net::SocketAddr, sync::Arc};

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine as _};
use hex::FromHex;
use sha2::{Digest, Sha256};
use subtle::{ConditionallySelectable, ConstantTimeEq};

use crate::config::{AuthConfig, McpConfig, TokenConfig};

type TokenHash = [u8; 32];

struct Token {
    mcp: Arc<McpConfig>,
    hash: TokenHash,
}

pub fn generate_token() -> Result<(), getrandom::Error> {
    let mut bytes = [0; 36];
    getrandom::fill(&mut bytes)?;
    let token = BASE64_URL_SAFE_NO_PAD.encode(bytes);
    let hash = hex::encode(Sha256::digest(token.as_bytes()));
    println!("Token:\n  {token}\n\nSHA-256:\n  sha256:{hash}");
    Ok(())
}

pub fn protect(
    app: Router,
    auth: AuthConfig,
    listen: &[SocketAddr],
    configured: BTreeMap<String, TokenConfig>,
    defaults: &McpConfig,
) -> Result<Router, Box<dyn Error>> {
    if auth.disabled {
        if !listen.iter().all(|addr| addr.ip().is_loopback()) {
            return Err("http.auth.disabled requires all listen addresses to be loopback".into());
        }
        if !configured.is_empty() {
            return Err("Cannot set both http.auth.disabled: true and tokens".into());
        }
        return Ok(app);
    }
    if configured.is_empty() {
        return Err("Set tokens using `byomem4ai generate-token` or set \
                    http.auth.disabled: true for local debugging"
            .into());
    }

    let mut tokens = Vec::new();
    for (name, value) in configured {
        if name.trim().is_empty() {
            return Err("HTTP token names cannot be empty".into());
        }
        let hash = value
            .hash
            .strip_prefix("sha256:")
            .and_then(|s| TokenHash::from_hex(s).ok())
            .ok_or_else(|| format!("Expected sha256:<64 hex digits> for tokens.{name}.hash"))?;
        if tokens.iter().any(|token: &Token| token.hash == hash) {
            return Err(format!("Duplicate token hash at tokens.{name}.hash").into());
        }
        tokens.push(Token {
            mcp: Arc::new(McpConfig {
                instructions: value
                    .instructions
                    .unwrap_or_else(|| defaults.instructions.clone()),
                exclude_tools: value
                    .exclude_tools
                    .unwrap_or_else(|| defaults.exclude_tools.clone()),
            }),
            hash,
        });
    }
    Ok(app.layer(middleware::from_fn_with_state(
        Arc::<[Token]>::from(tokens),
        authorize,
    )))
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (scheme, token) = values.next()?.to_str().ok()?.split_once(' ')?;
    if values.next().is_some() || !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let token = token.trim_start_matches(' ');
    if token.is_empty() || token.contains([' ', '\t', ',']) {
        return None;
    }
    Some(token)
}

async fn authorize(
    State(tokens): State<Arc<[Token]>>,
    mut request: Request,
    next: Next,
) -> Response {
    let matched = bearer_token(request.headers()).and_then(|token| {
        let digest = Sha256::digest(token.as_bytes());
        // Compare each hash in constant time and combine the results without
        // short-circuiting. `any()` could reveal which token matched by timing.
        let mut index = u64::MAX;
        for (i, entry) in tokens.iter().enumerate() {
            index.conditional_assign(&(i as u64), entry.hash.ct_eq(digest.as_slice()));
        }
        tokens.get(index as usize)
    });
    let Some(token) = matched else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    };
    request.headers_mut().remove(header::AUTHORIZATION);
    request.extensions_mut().insert(token.mcp.clone());
    next.run(request).await
}
