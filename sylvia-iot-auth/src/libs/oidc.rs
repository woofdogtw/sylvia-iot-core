//! OpenID Connect relying party to log in with external accounts.

use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{
    Algorithm, DecodingKey, Validation, decode, decode_header,
    jwk::{Jwk, JwkSet},
};
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};

use super::config::OidcProvider;

/// An OpenID Connect provider.
pub struct Provider {
    id: String,
    name: String,
    issuer: String,
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    auto_create: bool,
    /// Lowercase domains. Empty accepts all domains.
    allowed_domains: Vec<String>,
    client: reqwest::Client,
    cache: Mutex<Cache>,
}

/// The identity from the verified ID token.
pub struct Identity {
    /// The `sub` claim.
    pub subject: String,
    /// The lowercase email if it is verified.
    pub email: Option<String>,
    /// The `name` claim.
    pub name: Option<String>,
}

/// Errors of the login flow.
#[derive(Debug)]
pub enum Error {
    /// Failed to connect to the provider or the provider responds unexpected content.
    Unavailable(String),
    /// The provider rejects the request or the ID token is invalid.
    Invalid(String),
}

/// The cached provider metadata and keys.
#[derive(Default)]
struct Cache {
    metadata: Option<Arc<Metadata>>,
    jwks: Option<Arc<JwkSet>>,
    jwks_fetched_at: Option<Instant>,
}

/// The provider metadata from discovery.
#[derive(Deserialize)]
struct Metadata {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    id_token_signing_alg_values_supported: Vec<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

/// The token response.
#[derive(Deserialize)]
struct TokenResponse {
    id_token: Option<String>,
}

/// The error response of the token endpoint.
#[derive(Deserialize)]
struct ErrorResponse {
    error: String,
    error_description: Option<String>,
}

/// The ID token claims to use. `exp` and `aud` are validated by [`Validation`].
#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    nonce: Option<String>,
    azp: Option<String>,
    email: Option<String>,
    #[serde(default, deserialize_with = "bool_or_string")]
    email_verified: bool,
    /// Microsoft Entra ID: the tenant ID.
    tid: Option<String>,
    /// Microsoft Entra ID: the email domain is verified by the tenant.
    #[serde(default, deserialize_with = "bool_or_string")]
    xms_edov: bool,
    name: Option<String>,
}

/// The algorithms to accept. Symmetric algorithms are not accepted.
const ALGORITHMS: &'static [Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];
const SCOPE: &'static str = "openid email profile";
/// The issuer template of multi-tenant Microsoft Entra ID.
const TENANT_ID: &'static str = "{tenantid}";
const JWKS_REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const LEEWAY: u64 = 60;

impl Provider {
    /// To create a provider with the configuration after [`super::config::apply_default()`].
    pub fn new(id: &str, conf: &OidcProvider, client: reqwest::Client) -> Result<Self, String> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err(format!("invalid OIDC provider ID {}", id));
        }
        let field = |value: &Option<String>, name: &str| match value.as_deref() {
            None | Some("") => Err(format!("OIDC provider {} needs {}", id, name)),
            Some(value) => Ok(value.to_string()),
        };
        let issuer = field(&conf.issuer, "issuer")?;
        if let Err(e) = Url::parse(issuer.as_str()) {
            return Err(format!("OIDC provider {} issuer error: {}", id, e));
        }
        let redirect_uri = field(&conf.redirect_uri, "redirectUri")?;
        if let Err(e) = Url::parse(redirect_uri.as_str()) {
            return Err(format!("OIDC provider {} redirectUri error: {}", id, e));
        }
        Ok(Provider {
            id: id.to_string(),
            name: conf.name.clone().unwrap_or(id.to_string()),
            issuer,
            client_id: field(&conf.client_id, "clientId")?,
            client_secret: field(&conf.client_secret, "clientSecret")?,
            redirect_uri,
            auto_create: conf.auto_create.unwrap_or(true),
            allowed_domains: conf
                .allowed_domains
                .as_ref()
                .map(|d| d.iter().map(|d| d.to_lowercase()).collect())
                .unwrap_or_default(),
            client,
            cache: Mutex::new(Cache::default()),
        })
    }

    /// The provider ID.
    pub fn id(&self) -> &str {
        self.id.as_str()
    }

    /// The provider name on the login page.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Creates users for new external accounts.
    pub fn auto_create(&self) -> bool {
        self.auto_create
    }

    /// To check if the verified email is in the allowed domains.
    pub fn allows(&self, email: Option<&str>) -> bool {
        if self.allowed_domains.is_empty() {
            return true;
        }
        match email.and_then(|email| email.rsplit_once('@')) {
            None => false,
            Some((_, domain)) => self
                .allowed_domains
                .iter()
                .any(|d| d.eq_ignore_ascii_case(domain)),
        }
    }

    /// To get the URL of the provider authorization endpoint.
    pub async fn auth_url(
        &self,
        state: &str,
        nonce: &str,
        code_verifier: &str,
    ) -> Result<String, Error> {
        let metadata = self.metadata().await?;
        let mut url = match Url::parse(metadata.authorization_endpoint.as_str()) {
            Err(e) => {
                return Err(Error::Unavailable(format!(
                    "authorization_endpoint error: {}",
                    e
                )));
            }
            Ok(url) => url,
        };
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", self.client_id.as_str())
            .append_pair("redirect_uri", self.redirect_uri.as_str())
            .append_pair("scope", SCOPE)
            .append_pair("state", state)
            .append_pair("nonce", nonce)
            .append_pair("code_challenge", code_challenge(code_verifier).as_str())
            .append_pair("code_challenge_method", "S256");
        Ok(url.to_string())
    }

    /// To exchange the authorization code and to get the identity from the verified ID token.
    pub async fn identity(
        &self,
        code: &str,
        code_verifier: &str,
        nonce: &str,
    ) -> Result<Identity, Error> {
        let metadata = self.metadata().await?;
        let id_token = self.exchange(&metadata, code, code_verifier).await?;
        let claims = self.verify(&metadata, id_token.as_str()).await?;
        if claims.nonce.as_deref() != Some(nonce) {
            return Err(Error::Invalid("nonce mismatch".to_string()));
        } else if claims
            .azp
            .as_ref()
            .is_some_and(|azp| azp.as_str() != self.client_id.as_str())
        {
            return Err(Error::Invalid("azp mismatch".to_string()));
        }
        Ok(Identity {
            subject: claims.sub,
            email: match claims.email_verified || claims.xms_edov {
                false => None,
                true => claims.email.map(|email| email.to_lowercase()),
            },
            name: claims.name,
        })
    }

    /// To lock the cache. The cache is always consistent, so a poisoned lock is used as is.
    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// To get the cached metadata or to discover it.
    async fn metadata(&self) -> Result<Arc<Metadata>, Error> {
        if let Some(metadata) = self.cache().metadata.as_ref() {
            return Ok(metadata.clone());
        }
        let uri = format!(
            "{}/.well-known/openid-configuration",
            self.issuer.trim_end_matches('/')
        );
        let metadata: Metadata = self.get_json(uri.as_str()).await?;
        if !issuer_matches(metadata.issuer.as_str(), self.issuer.as_str()) {
            return Err(Error::Unavailable(format!(
                "issuer mismatch: {}",
                metadata.issuer
            )));
        }
        let metadata = Arc::new(metadata);
        self.cache().metadata = Some(metadata.clone());
        Ok(metadata)
    }

    /// To get the key set. Fetches it again for unknown key IDs at most once a minute.
    async fn jwks(&self, metadata: &Metadata, kid: Option<&str>) -> Result<Arc<JwkSet>, Error> {
        {
            let cache = self.cache();
            if let Some(jwks) = cache.jwks.as_ref() {
                let found = match kid {
                    None => true,
                    Some(kid) => jwks.find(kid).is_some(),
                };
                let recent = cache
                    .jwks_fetched_at
                    .is_some_and(|t| t.elapsed() < JWKS_REFRESH_INTERVAL);
                if found || recent {
                    return Ok(jwks.clone());
                }
            }
        }
        let jwks: JwkSet = self.get_json(metadata.jwks_uri.as_str()).await?;
        let jwks = Arc::new(jwks);
        let mut cache = self.cache();
        cache.jwks = Some(jwks.clone());
        cache.jwks_fetched_at = Some(Instant::now());
        Ok(jwks)
    }

    /// To exchange the authorization code for the ID token.
    async fn exchange(
        &self,
        metadata: &Metadata,
        code: &str,
        code_verifier: &str,
    ) -> Result<String, Error> {
        // Client credentials are form-encoded before HTTP Basic authentication (RFC 6749 2.3.1).
        let client_id: String =
            form_urlencoded::byte_serialize(self.client_id.as_bytes()).collect();
        let client_secret: String =
            form_urlencoded::byte_serialize(self.client_secret.as_bytes()).collect();
        // Some providers do not decode them, so send encoded ones in the body if supported.
        let encoded = client_id != self.client_id || client_secret != self.client_secret;
        let post = encoded
            && metadata
                .token_endpoint_auth_methods_supported
                .iter()
                .any(|m| m == "client_secret_post");
        let body = {
            let mut body = form_urlencoded::Serializer::new(String::new());
            body.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("redirect_uri", self.redirect_uri.as_str())
                .append_pair("code_verifier", code_verifier);
            if post {
                body.append_pair("client_id", self.client_id.as_str())
                    .append_pair("client_secret", self.client_secret.as_str());
            }
            body.finish()
        };
        let mut req = self.client.post(metadata.token_endpoint.as_str());
        if !post {
            req = req.basic_auth(client_id, Some(client_secret));
        }
        let resp = match req
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
        {
            Err(e) => return Err(Error::Unavailable(format!("token request error: {}", e))),
            Ok(resp) => resp,
        };
        let status = resp.status();
        let body = match resp.bytes().await {
            Err(e) => return Err(Error::Unavailable(format!("token response error: {}", e))),
            Ok(body) => body,
        };
        if !status.is_success() {
            return Err(match serde_json::from_slice::<ErrorResponse>(&body) {
                Err(_) => Error::Unavailable(format!("token response status {}", status)),
                Ok(e) => Error::Invalid(format!(
                    "token error: {} {}",
                    e.error,
                    e.error_description.unwrap_or_default()
                )),
            });
        }
        match serde_json::from_slice::<TokenResponse>(&body) {
            Err(e) => Err(Error::Unavailable(format!("token response error: {}", e))),
            Ok(TokenResponse { id_token: None }) => {
                Err(Error::Unavailable("no id_token".to_string()))
            }
            Ok(TokenResponse {
                id_token: Some(id_token),
            }) => Ok(id_token),
        }
    }

    /// To verify the ID token signature, `exp`, `iss` and `aud`. The `{tenantid}` of the issuer
    /// template is replaced with the `tid` claim.
    async fn verify(&self, metadata: &Metadata, id_token: &str) -> Result<Claims, Error> {
        let header = match decode_header(id_token) {
            Err(e) => return Err(Error::Invalid(format!("ID token header error: {}", e))),
            Ok(header) => header,
        };
        let alg = header.alg;
        let supported = metadata.id_token_signing_alg_values_supported.is_empty()
            || metadata
                .id_token_signing_alg_values_supported
                .iter()
                .any(|a| a.parse::<Algorithm>().is_ok_and(|a| a == alg));
        if !ALGORITHMS.contains(&alg) || !supported {
            return Err(Error::Invalid(format!("unsupported algorithm {:?}", alg)));
        }
        let template = metadata.issuer.contains(TENANT_ID);
        let mut validation = Validation::new(alg);
        if !template {
            validation.set_issuer(&[metadata.issuer.as_str()]);
        }
        validation.set_audience(&[self.client_id.as_str()]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        validation.leeway = LEEWAY;

        let kid = header.kid.as_deref();
        let jwks = self.jwks(metadata, kid).await?;
        let keys: Vec<&Jwk> = match kid {
            None => jwks.keys.iter().collect(),
            Some(kid) => jwks.find(kid).into_iter().collect(),
        };
        let mut last_err = "no matching key".to_string();
        for jwk in keys {
            let key = match DecodingKey::from_jwk(jwk) {
                Err(e) => {
                    last_err = e.to_string();
                    continue;
                }
                Ok(key) => key,
            };
            let claims = match decode::<Claims>(id_token, &key, &validation) {
                Err(e) => {
                    last_err = e.to_string();
                    continue;
                }
                Ok(data) => data.claims,
            };
            if template {
                let issuer = claims
                    .tid
                    .as_deref()
                    .filter(|tid| is_tenant(tid))
                    .map(|tid| metadata.issuer.replace(TENANT_ID, tid));
                if issuer.as_deref() != Some(claims.iss.as_str()) {
                    return Err(Error::Invalid("issuer mismatch".to_string()));
                }
            }
            return Ok(claims);
        }
        Err(Error::Invalid(format!("ID token error: {}", last_err)))
    }

    /// To GET JSON content.
    async fn get_json<T: for<'de> Deserialize<'de>>(&self, uri: &str) -> Result<T, Error> {
        let resp = match self
            .client
            .get(uri)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
        {
            Err(e) => return Err(Error::Unavailable(format!("GET {} error: {}", uri, e))),
            Ok(resp) => resp,
        };
        if !resp.status().is_success() {
            return Err(Error::Unavailable(format!(
                "GET {} status {}",
                uri,
                resp.status()
            )));
        }
        let body = match resp.bytes().await {
            Err(e) => return Err(Error::Unavailable(format!("GET {} error: {}", uri, e))),
            Ok(body) => body,
        };
        serde_json::from_slice::<T>(&body)
            .map_err(|e| Error::Unavailable(format!("GET {} content error: {}", uri, e)))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unavailable(e) => write!(f, "provider unavailable: {}", e),
            Error::Invalid(e) => write!(f, "invalid response: {}", e),
        }
    }
}

/// To check if the configured issuer matches the discovered issuer. The `{tenantid}` template
/// matches one tenant segment such as `organizations` or `common`.
fn issuer_matches(discovered: &str, configured: &str) -> bool {
    let discovered = discovered.trim_end_matches('/');
    let configured = configured.trim_end_matches('/');
    match discovered.split_once(TENANT_ID) {
        None => discovered == configured,
        Some((prefix, suffix)) => configured
            .strip_prefix(prefix)
            .and_then(|tenant| tenant.strip_suffix(suffix))
            .is_some_and(is_tenant),
    }
}

/// To check if the value is a tenant ID or name without path characters.
fn is_tenant(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
}

/// To get the PKCE S256 code challenge.
fn code_challenge(code_verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()))
}

/// To accept boolean claims as booleans, numbers or strings such as `"true"` and `"1"`.
fn bool_or_string<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Bool(bool),
        Number(i64),
        String(String),
    }
    Ok(match Value::deserialize(deserializer)? {
        Value::Bool(value) => value,
        Value::Number(value) => value == 1,
        Value::String(value) => value == "true" || value == "1",
    })
}
