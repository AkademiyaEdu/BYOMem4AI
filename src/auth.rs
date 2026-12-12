use std::{error::Error, net::SocketAddr, sync::Arc};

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
use subtle::{Choice, ConstantTimeEq};

use crate::config::AuthConfig;

type TokenHash = [u8; 32];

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
) -> Result<Router, Box<dyn Error>> {
    if auth.disabled {
        if !listen.iter().all(|addr| addr.ip().is_loopback()) {
            return Err("http.auth.disabled requires all listen addresses to be loopback".into());
        }
        if !auth.tokens.is_empty() {
            return Err("Cannot set both http.auth.disabled: true and http.auth.tokens".into());
        }
        return Ok(app);
    }
    if auth.tokens.is_empty() {
        return Err(
            "Set http.auth.tokens using `byomem4ai generate-token` or set \
                    http.auth.disabled: true for local debugging"
                .into(),
        );
    }

    let mut hashes = Vec::new();
    for (name, value) in auth.tokens {
        if name.trim().is_empty() {
            return Err("HTTP token names cannot be empty".into());
        }
        let hash = value
            .strip_prefix("sha256:")
            .and_then(|s| TokenHash::from_hex(s).ok())
            .ok_or_else(|| {
                format!("Expected sha256:<64 hex digits> for http.auth.tokens.{name}")
            })?;
        hashes.push(hash);
    }
    Ok(app.layer(middleware::from_fn_with_state(
        Arc::<[TokenHash]>::from(hashes),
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
    State(hashes): State<Arc<[TokenHash]>>,
    mut request: Request,
    next: Next,
) -> Response {
    let valid = bearer_token(request.headers()).is_some_and(|token| {
        let digest = Sha256::digest(token.as_bytes());
        // Compare each hash in constant time and combine the results without
        // short-circuiting. `any()` could reveal which token matched by timing.
        let mut matched = Choice::from(0);
        for hash in hashes.iter() {
            matched |= hash.ct_eq(digest.as_slice());
        }
        bool::from(matched)
    });
    if !valid {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    }
    request.headers_mut().remove(header::AUTHORIZATION);
    next.run(request).await
}
