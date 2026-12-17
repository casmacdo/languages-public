use crate::db;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{Duration, Utc};
use js_sys::{Array, ArrayBuffer, Object, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use url::form_urlencoded;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Crypto, CryptoKey, SubtleCrypto};
use worker::{Env, Headers, Request, Response, Result, RouteContext};

const ACCESS_TOKEN_TTL_SECS: i64 = 30 * 86_400; // 30 days
const REFRESH_TOKEN_TTL_SECS: i64 = 90 * 86_400; // 90 days
const AUTH_CODE_TTL_SECS: i64 = 300; // 5 minutes
pub const PLAYER_COOKIE_NAME: &str = "french_session";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenClaims {
    pub sub: String,
    pub aud: String,
    pub scope: String,
    pub client_id: String,
    pub iat: i64,
    pub exp: i64,
}

// --- Native Web Crypto helpers ---

fn get_crypto() -> Result<Crypto> {
    let global = js_sys::global();
    let crypto_val = Reflect::get(&global, &JsValue::from_str("crypto"))
        .map_err(|e| worker::Error::RustError(format!("missing global crypto: {e:?}")))?;
    Ok(crypto_val.unchecked_into::<Crypto>())
}

fn get_subtle() -> Result<SubtleCrypto> {
    Ok(get_crypto()?.subtle())
}

pub fn random_base64url(num_bytes: usize) -> Result<String> {
    let crypto = get_crypto()?;
    let mut buf = vec![0u8; num_bytes];
    crypto
        .get_random_values_with_u8_array(&mut buf)
        .map_err(|e| worker::Error::RustError(format!("getRandomValues failed: {e:?}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

pub async fn sha256(data: &[u8]) -> Result<Vec<u8>> {
    let subtle = get_subtle()?;
    let promise = subtle
        .digest_with_str_and_u8_array("SHA-256", data)
        .map_err(|e| worker::Error::RustError(format!("sha256 digest failed: {e:?}")))?;
    let buf: ArrayBuffer = JsFuture::from(promise)
        .await
        .map_err(|e| worker::Error::RustError(format!("sha256 await failed: {e:?}")))?
        .unchecked_into();
    Ok(Uint8Array::new(&buf).to_vec())
}

async fn import_hmac_key(secret: &[u8], usages: &[&str]) -> Result<CryptoKey> {
    let subtle = get_subtle()?;
    let algo = Object::new();
    let _ = Reflect::set(
        &algo,
        &JsValue::from_str("name"),
        &JsValue::from_str("HMAC"),
    );
    let _ = Reflect::set(
        &algo,
        &JsValue::from_str("hash"),
        &JsValue::from_str("SHA-256"),
    );

    let key_arr = Uint8Array::from(secret);
    let usage_arr = Array::new();
    for u in usages {
        usage_arr.push(&JsValue::from_str(u));
    }

    let promise = subtle
        .import_key_with_object("raw", &key_arr, &algo, false, &usage_arr)
        .map_err(|e| worker::Error::RustError(format!("importKey failed: {e:?}")))?;
    let key: CryptoKey = JsFuture::from(promise)
        .await
        .map_err(|e| worker::Error::RustError(format!("importKey await failed: {e:?}")))?
        .unchecked_into();
    Ok(key)
}

pub async fn hmac_sha256_sign(secret: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let subtle = get_subtle()?;
    let key = import_hmac_key(secret, &["sign"]).await?;
    let promise = subtle
        .sign_with_str_and_u8_array("HMAC", &key, data)
        .map_err(|e| worker::Error::RustError(format!("HMAC sign failed: {e:?}")))?;
    let buf: ArrayBuffer = JsFuture::from(promise)
        .await
        .map_err(|e| worker::Error::RustError(format!("HMAC sign await failed: {e:?}")))?
        .unchecked_into();
    Ok(Uint8Array::new(&buf).to_vec())
}

pub async fn hmac_sha256_verify(secret: &[u8], data: &[u8], sig: &[u8]) -> Result<bool> {
    let subtle = get_subtle()?;
    let key = import_hmac_key(secret, &["verify"]).await?;
    let promise = subtle
        .verify_with_str_and_u8_array_and_u8_array("HMAC", &key, sig, data)
        .map_err(|e| worker::Error::RustError(format!("HMAC verify failed: {e:?}")))?;
    let ok = JsFuture::from(promise)
        .await
        .map_err(|e| worker::Error::RustError(format!("HMAC verify await failed: {e:?}")))?;
    Ok(ok.as_bool().unwrap_or(false))
}

/// Constant-time secret equality using Web Crypto HMAC verification (safe even for unequal lengths).
pub async fn timing_safe_secret_eq(
    signing_secret: &str,
    expected: &str,
    provided: &str,
) -> Result<bool> {
    let expected_mac = hmac_sha256_sign(signing_secret.as_bytes(), expected.as_bytes()).await?;
    hmac_sha256_verify(
        signing_secret.as_bytes(),
        provided.as_bytes(),
        &expected_mac,
    )
    .await
}

fn secret_str(env: &Env, name: &str) -> Result<String> {
    env.secret(name)
        .map(|s| s.to_string())
        .or_else(|_| env.var(name).map(|v| v.to_string()))
        .map_err(|_| worker::Error::RustError(format!("missing required secret {name}")))
}

pub async fn issue_token(env: &Env, claims: &TokenClaims) -> Result<String> {
    let secret = secret_str(env, "TOKEN_SIGNING_SECRET")?;
    let payload_json = serde_json::to_vec(claims)
        .map_err(|e| worker::Error::RustError(format!("encode claims: {e}")))?;
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload_json);
    let signing_input = format!("v1.{payload_b64}");
    let sig = hmac_sha256_sign(secret.as_bytes(), signing_input.as_bytes()).await?;
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig);
    Ok(format!("{signing_input}.{sig_b64}"))
}

pub async fn verify_token(env: &Env, token: &str) -> Result<Option<TokenClaims>> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 || parts[0] != "v1" {
        return Ok(None);
    }
    let signing_input = format!("v1.{}", parts[1]);
    let Ok(sig) = URL_SAFE_NO_PAD.decode(parts[2]) else {
        return Ok(None);
    };
    let secret = secret_str(env, "TOKEN_SIGNING_SECRET")?;
    if !hmac_sha256_verify(secret.as_bytes(), signing_input.as_bytes(), &sig).await? {
        return Ok(None);
    }
    let Ok(payload_bytes) = URL_SAFE_NO_PAD.decode(parts[1]) else {
        return Ok(None);
    };
    let Ok(claims) = serde_json::from_slice::<TokenClaims>(&payload_bytes) else {
        return Ok(None);
    };
    if claims.exp < Utc::now().timestamp() {
        return Ok(None);
    }
    Ok(Some(claims))
}

pub fn extract_bearer(req: &Request) -> Option<String> {
    let auth = req.headers().get("Authorization").ok().flatten()?;
    let rest = auth
        .strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))?;
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn extract_cookie(cookie_header: &str, name: &str) -> Option<String> {
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

pub fn request_origin(req: &Request) -> Result<String> {
    let url = req.url()?;
    let scheme = url.scheme();
    let host = url.host_str().unwrap_or("localhost");
    match url.port() {
        Some(p) => Ok(format!("{scheme}://{host}:{p}")),
        None => Ok(format!("{scheme}://{host}")),
    }
}

pub async fn authenticate_mcp(
    req: &Request,
    env: &Env,
) -> Result<std::result::Result<TokenClaims, Response>> {
    if let Some(token) = extract_bearer(req) {
        if let Some(claims) = verify_token(env, &token).await? {
            if claims.aud == "mcp" {
                return Ok(Ok(claims));
            }
        }
    }
    let origin = request_origin(req)?;
    let headers = Headers::new();
    headers.set(
        "WWW-Authenticate",
        &format!(
            "Bearer resource_metadata=\"{origin}/.well-known/oauth-protected-resource\", scope=\"mcp:tools\""
        ),
    )?;
    headers.set("Content-Type", "application/json")?;
    let resp = Response::from_json(&json!({
        "error": "unauthorized",
        "error_description": "Valid OAuth 2.1 Bearer token required"
    }))?
    .with_status(401)
    .with_headers(headers);
    Ok(Err(resp))
}

pub async fn authenticate_ingest(req: &Request, env: &Env) -> Result<bool> {
    let Some(provided) = extract_bearer(req) else {
        return Ok(false);
    };
    let expected = secret_str(env, "INGEST_API_KEY")?;
    let signing_secret = secret_str(env, "TOKEN_SIGNING_SECRET")?;
    timing_safe_secret_eq(&signing_secret, &expected, &provided).await
}

pub async fn authenticate_player(req: &Request, env: &Env) -> Result<Option<TokenClaims>> {
    let candidate = if let Some(bearer) = extract_bearer(req) {
        Some(bearer)
    } else if let Ok(Some(cookie_hdr)) = req.headers().get("Cookie") {
        extract_cookie(&cookie_hdr, PLAYER_COOKIE_NAME)
    } else {
        None
    };

    let Some(token) = candidate else {
        return Ok(None);
    };
    let Some(claims) = verify_token(env, &token).await? else {
        return Ok(None);
    };
    if claims.aud == "player" || claims.aud == "mcp" {
        Ok(Some(claims))
    } else {
        Ok(None)
    }
}

// --- OAuth 2.1 + PKCE + DCR Handlers ---

pub async fn handle_protected_resource(req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    let origin = request_origin(&req)?;
    Response::from_json(&json!({
        "resource": format!("{origin}/mcp"),
        "authorization_servers": [origin],
        "scopes_supported": ["mcp:tools"],
        "bearer_methods_supported": ["header"]
    }))
}

pub async fn handle_auth_server_metadata(req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    let origin = request_origin(&req)?;
    Response::from_json(&json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/oauth/authorize"),
        "token_endpoint": format!("{origin}/oauth/token"),
        "registration_endpoint": format!("{origin}/oauth/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": ["mcp:tools"]
    }))
}

async fn read_limited_body(
    req: &mut Request,
    limit: usize,
) -> Result<std::result::Result<String, Response>> {
    if let Some(len) = req
        .headers()
        .get("Content-Length")?
        .and_then(|s| s.trim().parse::<usize>().ok())
    {
        if len > limit {
            return Ok(Err(Response::error("Request too large", 413)?));
        }
    }
    let body = req.text().await?;
    if body.len() > limit {
        return Ok(Err(Response::error("Request too large", 413)?));
    }
    Ok(Ok(body))
}

#[derive(Deserialize)]
struct RegisterRequest {
    redirect_uris: Vec<String>,
    client_name: Option<String>,
}

pub async fn handle_register(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let body = match read_limited_body(&mut req, 16 * 1024).await? {
        Ok(body) => body,
        Err(resp) => return Ok(resp),
    };
    let parsed: RegisterRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => {
            return Ok(Response::from_json(&json!({
                "error": "invalid_client_metadata",
                "error_description": format!("invalid JSON: {e}")
            }))?
            .with_status(400));
        }
    };
    if parsed.redirect_uris.is_empty() {
        return Ok(Response::from_json(&json!({
            "error": "invalid_redirect_uri",
            "error_description": "redirect_uris must be non-empty"
        }))?
        .with_status(400));
    }
    for uri in &parsed.redirect_uris {
        let Ok(u) = url::Url::parse(uri) else {
            return Ok(Response::from_json(&json!({
                "error": "invalid_redirect_uri",
                "error_description": format!("invalid redirect_uri: {uri}")
            }))?
            .with_status(400));
        };
        let is_local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if u.scheme() != "https"
            && !(u.scheme() == "http" && is_local)
            && !is_custom_scheme(u.scheme())
        {
            return Ok(Response::from_json(&json!({
                "error": "invalid_redirect_uri",
                "error_description": "redirect_uri must use https, localhost http, or a custom app scheme"
            }))?
            .with_status(400));
        }
    }

    let client_id = format!("client_{}", random_base64url(16)?);
    let redirect_uris_json = serde_json::to_string(&parsed.redirect_uris)
        .map_err(|e| worker::Error::RustError(e.to_string()))?;
    let db = ctx.env.d1("DB")?;
    db::insert_oauth_client(
        &db,
        &client_id,
        &redirect_uris_json,
        parsed.client_name.as_deref(),
        Utc::now(),
    )
    .await?;

    Ok(Response::from_json(&json!({
        "client_id": client_id,
        "client_name": parsed.client_name,
        "redirect_uris": parsed.redirect_uris,
        "token_endpoint_auth_method": "none",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"]
    }))?
    .with_status(201))
}

fn is_custom_scheme(scheme: &str) -> bool {
    !matches!(
        scheme,
        "http" | "https" | "javascript" | "data" | "vbscript"
    )
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

pub async fn handle_authorize_get(req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let url = req.url()?;
    let params: HashMap<String, String> = url.query_pairs().into_owned().collect();

    let response_type = params
        .get("response_type")
        .map(String::as_str)
        .unwrap_or("");
    let client_id = params.get("client_id").map(String::as_str).unwrap_or("");
    let redirect_uri = params.get("redirect_uri").map(String::as_str).unwrap_or("");
    let code_challenge = params
        .get("code_challenge")
        .map(String::as_str)
        .unwrap_or("");
    let code_challenge_method = params
        .get("code_challenge_method")
        .map(String::as_str)
        .unwrap_or("S256");
    let state = params.get("state").map(String::as_str).unwrap_or("");
    let scope = params
        .get("scope")
        .map(String::as_str)
        .unwrap_or("mcp:tools");
    let resource = params.get("resource").map(String::as_str).unwrap_or("");

    if response_type != "code"
        || client_id.is_empty()
        || redirect_uri.is_empty()
        || code_challenge.is_empty()
    {
        return Response::error("Missing required OAuth 2.1 parameters", 400);
    }
    if code_challenge_method != "S256" {
        return Response::error("Only PKCE S256 is supported", 400);
    }

    let db = ctx.env.d1("DB")?;
    let Some(client) = db::get_oauth_client(&db, client_id).await? else {
        return Response::error("Unknown client_id", 400);
    };
    let allowed: Vec<String> = serde_json::from_str(&client.redirect_uris_json).unwrap_or_default();
    if !allowed.iter().any(|u| u == redirect_uri) {
        return Response::error("Unregistered redirect_uri", 400);
    }

    let client_label = escape_html(client.client_name.as_deref().unwrap_or(client_id));
    let html = render_authorize_html(
        &client_label,
        client_id,
        redirect_uri,
        code_challenge,
        state,
        scope,
        resource,
    );
    Response::from_html(html)
}

#[allow(clippy::too_many_arguments)]
fn render_authorize_html(
    client_label: &str,
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
    scope: &str,
    resource: &str,
) -> String {
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<meta name="color-scheme" content="light only" />
<meta name="theme-color" content="#f8fafc" />
<title>Authorize Languages</title>
<style>
  :root {{ color-scheme: light; }}
  body {{ font-family: system-ui, sans-serif; background: #f8fafc; color: #0f172a; display: grid; place-items: center; min-height: 100vh; margin: 0; }}
  form {{ background: #ffffff; padding: 2rem; border-radius: 12px; border: 1px solid #e2e8f0; width: min(380px, 90vw); box-shadow: 0 10px 30px rgba(15,23,42,.08); }}
  h1 {{ font-size: 1.25rem; margin-top: 0; }}
  p {{ color: #475569; font-size: .9rem; }}
  input[type=password] {{ width: 100%; box-sizing: border-box; padding: .75rem; border-radius: 8px; border: 1px solid #cbd5e1; background: #ffffff; color: #0f172a; margin: .75rem 0 1rem; }}
  button {{ width: 100%; padding: .75rem; border: 0; border-radius: 8px; background: #0284c7; color: #ffffff; font-weight: 700; cursor: pointer; }}
</style>
</head>
<body>
  <form method="POST" action="/oauth/authorize">
    <h1>Languages</h1>
    <p>Authorize <strong>{client_label}</strong> to access your French learning MCP tools.</p>
    <input type="hidden" name="client_id" value="{}" />
    <input type="hidden" name="redirect_uri" value="{}" />
    <input type="hidden" name="code_challenge" value="{}" />
    <input type="hidden" name="code_challenge_method" value="S256" />
    <input type="hidden" name="state" value="{}" />
    <input type="hidden" name="scope" value="{}" />
    <input type="hidden" name="resource" value="{}" />
    <label for="passphrase">Passphrase</label>
    <input id="passphrase" name="passphrase" type="password" required autofocus />
    <button type="submit">Approve &amp; Continue</button>
  </form>
</body>
</html>"##,
        escape_html(client_id),
        escape_html(redirect_uri),
        escape_html(code_challenge),
        escape_html(state),
        escape_html(scope),
        escape_html(resource),
    )
}

pub async fn handle_authorize_post(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let body = match read_limited_body(&mut req, 16 * 1024).await? {
        Ok(body) => body,
        Err(resp) => return Ok(resp),
    };
    let params: HashMap<String, String> = form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();

    let passphrase = params.get("passphrase").map(String::as_str).unwrap_or("");
    let client_id = params.get("client_id").map(String::as_str).unwrap_or("");
    let redirect_uri = params.get("redirect_uri").map(String::as_str).unwrap_or("");
    let code_challenge = params
        .get("code_challenge")
        .map(String::as_str)
        .unwrap_or("");
    let code_challenge_method = params
        .get("code_challenge_method")
        .map(String::as_str)
        .unwrap_or("S256");
    let state = params.get("state").map(String::as_str).unwrap_or("");
    let scope = params
        .get("scope")
        .map(String::as_str)
        .filter(|s| !s.is_empty());
    let resource = params
        .get("resource")
        .map(String::as_str)
        .filter(|s| !s.is_empty());

    let expected_pass = secret_str(&ctx.env, "USER_PASSPHRASE")?;
    let signing_secret = secret_str(&ctx.env, "TOKEN_SIGNING_SECRET")?;
    if !timing_safe_secret_eq(&signing_secret, &expected_pass, passphrase).await? {
        return Response::error("Invalid passphrase", 401);
    }

    if client_id.is_empty()
        || redirect_uri.is_empty()
        || code_challenge.is_empty()
        || code_challenge_method != "S256"
    {
        return Response::error("Invalid OAuth parameters", 400);
    }

    let db = ctx.env.d1("DB")?;
    let Some(client) = db::get_oauth_client(&db, client_id).await? else {
        return Response::error("Unknown client_id", 400);
    };
    let allowed: Vec<String> = serde_json::from_str(&client.redirect_uris_json).unwrap_or_default();
    if !allowed.iter().any(|u| u == redirect_uri) {
        return Response::error("Unregistered redirect_uri", 400);
    }

    let code = random_base64url(32)?;
    let expires_at = Utc::now() + Duration::seconds(AUTH_CODE_TTL_SECS);
    db::insert_oauth_code(
        &db,
        &code,
        client_id,
        code_challenge,
        code_challenge_method,
        redirect_uri,
        scope,
        resource,
        expires_at,
    )
    .await?;

    let mut target = url::Url::parse(redirect_uri)
        .map_err(|e| worker::Error::RustError(format!("invalid redirect_uri: {e}")))?;
    {
        let mut qp = target.query_pairs_mut();
        qp.append_pair("code", &code);
        if !state.is_empty() {
            qp.append_pair("state", state);
        }
    }
    let headers = Headers::new();
    headers.set("Location", target.as_str())?;
    headers.set("Cache-Control", "no-store")?;
    Ok(Response::empty()?.with_status(302).with_headers(headers))
}

pub async fn handle_token(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let ct = req
        .headers()
        .get("Content-Type")
        .ok()
        .flatten()
        .unwrap_or_default();
    let body = match read_limited_body(&mut req, 16 * 1024).await? {
        Ok(body) => body,
        Err(resp) => return Ok(resp),
    };
    let params: HashMap<String, String> = if ct.contains("application/json") {
        serde_json::from_str(&body).unwrap_or_default()
    } else {
        form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect()
    };

    let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");
    let now = Utc::now();
    let db = ctx.env.d1("DB")?;

    let (client_id, scope) = match grant_type {
        "authorization_code" => {
            let code = params.get("code").map(String::as_str).unwrap_or("");
            let code_verifier = params
                .get("code_verifier")
                .map(String::as_str)
                .unwrap_or("");
            let client_id = params.get("client_id").map(String::as_str).unwrap_or("");
            let redirect_uri = params.get("redirect_uri").map(String::as_str).unwrap_or("");

            if code.is_empty() || code_verifier.is_empty() {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_request",
                    "error_description": "code and code_verifier are required"
                }))?
                .with_status(400));
            }

            let Some(code_row) = db::consume_oauth_code(&db, code).await? else {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "authorization code not found or already used"
                }))?
                .with_status(400));
            };

            let exp = db::parse_rfc3339(&code_row.expires_at)?;
            if exp < now {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "authorization code expired"
                }))?
                .with_status(400));
            }
            if !client_id.is_empty() && client_id != code_row.client_id {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "client_id mismatch"
                }))?
                .with_status(400));
            }
            if !redirect_uri.is_empty() && redirect_uri != code_row.redirect_uri {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "redirect_uri mismatch"
                }))?
                .with_status(400));
            }

            // PKCE S256 verification via Web Crypto SHA-256 + timing-safe compare
            let computed = URL_SAFE_NO_PAD.encode(sha256(code_verifier.as_bytes()).await?);
            let signing_secret = secret_str(&ctx.env, "TOKEN_SIGNING_SECRET")?;
            if !timing_safe_secret_eq(&signing_secret, &code_row.code_challenge, &computed).await? {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "PKCE code_verifier mismatch"
                }))?
                .with_status(400));
            }

            (
                code_row.client_id,
                code_row.scope.unwrap_or_else(|| "mcp:tools".to_string()),
            )
        }
        "refresh_token" => {
            let refresh_tok = params
                .get("refresh_token")
                .map(String::as_str)
                .unwrap_or("");
            let Some(claims) = verify_token(&ctx.env, refresh_tok).await? else {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "invalid or expired refresh_token"
                }))?
                .with_status(400));
            };
            if claims.aud != "refresh" {
                return Ok(Response::from_json(&json!({
                    "error": "invalid_grant",
                    "error_description": "token is not a refresh_token"
                }))?
                .with_status(400));
            }
            (claims.client_id, claims.scope)
        }
        _ => {
            return Ok(Response::from_json(&json!({
                "error": "unsupported_grant_type"
            }))?
            .with_status(400));
        }
    };

    let access_exp = now + Duration::seconds(ACCESS_TOKEN_TTL_SECS);
    let refresh_exp = now + Duration::seconds(REFRESH_TOKEN_TTL_SECS);

    let access_token = issue_token(
        &ctx.env,
        &TokenClaims {
            sub: "learner".to_string(),
            aud: "mcp".to_string(),
            scope: scope.clone(),
            client_id: client_id.clone(),
            iat: now.timestamp(),
            exp: access_exp.timestamp(),
        },
    )
    .await?;

    let refresh_token = issue_token(
        &ctx.env,
        &TokenClaims {
            sub: "learner".to_string(),
            aud: "refresh".to_string(),
            scope: scope.clone(),
            client_id: client_id.clone(),
            iat: now.timestamp(),
            exp: refresh_exp.timestamp(),
        },
    )
    .await?;

    // Audit record in oauth_tokens (hot MCP verification remains 100% stateless HMAC)
    let token_hash = URL_SAFE_NO_PAD.encode(sha256(access_token.as_bytes()).await?);
    let _ = db::record_oauth_token(&db, &token_hash, &client_id, Some(&scope), access_exp).await;

    let headers = Headers::new();
    headers.set("Cache-Control", "no-store")?;
    headers.set("Pragma", "no-cache")?;
    headers.set("Content-Type", "application/json")?;
    Ok(Response::from_json(&json!({
        "access_token": access_token,
        "token_type": "Bearer",
        "expires_in": ACCESS_TOKEN_TTL_SECS,
        "refresh_token": refresh_token,
        "scope": scope
    }))?
    .with_headers(headers))
}

#[derive(Deserialize)]
struct PlayerLoginRequest {
    passphrase: String,
}

pub async fn handle_player_login(mut req: Request, ctx: RouteContext<()>) -> Result<Response> {
    let body = match read_limited_body(&mut req, 8 * 1024).await? {
        Ok(body) => body,
        Err(resp) => return Ok(resp),
    };
    let parsed: PlayerLoginRequest = match serde_json::from_str(&body) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("Invalid JSON: {e}"), 400),
    };
    let expected_pass = secret_str(&ctx.env, "USER_PASSPHRASE")?;
    let signing_secret = secret_str(&ctx.env, "TOKEN_SIGNING_SECRET")?;
    if !timing_safe_secret_eq(&signing_secret, &expected_pass, &parsed.passphrase).await? {
        return Ok(
            Response::from_json(&json!({ "error": "Invalid passphrase" }))?.with_status(401),
        );
    }

    let now = Utc::now();
    let exp = now + Duration::seconds(ACCESS_TOKEN_TTL_SECS);
    let token = issue_token(
        &ctx.env,
        &TokenClaims {
            sub: "learner".to_string(),
            aud: "player".to_string(),
            scope: "player".to_string(),
            client_id: "web_player".to_string(),
            iat: now.timestamp(),
            exp: exp.timestamp(),
        },
    )
    .await?;

    let is_https = req.url().map(|u| u.scheme() == "https").unwrap_or(false);
    let secure_attr = if is_https { "; Secure" } else { "" };
    let cookie = format!(
        "{PLAYER_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={ACCESS_TOKEN_TTL_SECS}{secure_attr}"
    );
    let headers = Headers::new();
    headers.set("Set-Cookie", &cookie)?;
    headers.set("Content-Type", "application/json")?;
    headers.set("Cache-Control", "no-store")?;
    Ok(Response::from_json(&json!({
        "ok": true,
        "expires_in": ACCESS_TOKEN_TTL_SECS
    }))?
    .with_headers(headers))
}

pub async fn handle_player_logout(_req: Request, _ctx: RouteContext<()>) -> Result<Response> {
    let headers = Headers::new();
    headers.set(
        "Set-Cookie",
        &format!("{PLAYER_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"),
    )?;
    headers.set("Content-Type", "application/json")?;
    headers.set("Cache-Control", "no-store")?;
    Ok(Response::from_json(&json!({ "ok": true }))?.with_headers(headers))
}
