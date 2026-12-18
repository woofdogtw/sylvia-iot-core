use std::{borrow::Cow, str};

use axum::{
    body::{Body, Bytes},
    extract::{Form, FromRequest, Query, Request},
    http::{Method, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose};
use oxide_auth::code_grant::{
    accesstoken::{Authorization, Request as OxideAccessTokenRequest},
    authorization::Request as OxideAuthorizationRequest,
    client_credentials::Request as OxideClientCredentialsRequest,
    refresh::Request as OxideRefreshTokenRequest,
};
use serde::{Deserialize, Serialize};

use super::response::OAuth2Error;

#[derive(Deserialize, Serialize)]
pub struct GetAuthRequest {
    pub response_type: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: Option<String>,
    pub state: Option<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct GetLoginRequest {
    pub state: String,
}

#[derive(Deserialize)]
pub struct PostLoginRequest {
    pub account: String,
    pub password: String,
    pub state: String,
}

#[derive(Deserialize)]
pub struct PostSignUpRequest {
    pub account: String,
    pub password: String,
    pub confirm: String,
    pub name: Option<String>,
    pub state: String,
}

#[derive(Deserialize)]
pub struct GetOidcCallbackRequest {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct AuthorizationRequest {
    response_type: String,
    client_id: String,
    redirect_uri: String,
    scope: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    session_id: String,
    allow: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct AccessTokenRequest {
    #[serde(skip)]
    authorization: Option<(String, Vec<u8>)>,
    grant_type: String,
    code: Option<String>,         // for authorization code grant flow
    redirect_uri: Option<String>, // for authorization code grant flow
    client_id: Option<String>,
    scope: Option<String>,         // for client credentials grant flow
    code_verifier: Option<String>, // for authorization code grant flow
}

#[derive(Deserialize, Serialize)]
pub struct RefreshTokenRequest {
    #[serde(skip)]
    authorization: Option<(String, Vec<u8>)>,
    grant_type: String,
    refresh_token: String,
    scope: Option<String>,
    client_id: Option<String>,
}

pub const ALLOW_VALUE: &'static str = "yes";

/// The percent-encoded NUL character.
const NUL_ENCODED: &'static str = "%00";
/// The error message of input strings that contain NUL characters.
const NUL_ERR_MSG: &'static str = "NUL character is not allowed";

impl<S> FromRequest<S> for GetAuthRequest
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        reject_nul_query(&req)?;
        match Query::<GetAuthRequest>::from_request(req, state).await {
            Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
            Ok(request) => Ok(request.0),
        }
    }
}

impl<S> FromRequest<S> for GetLoginRequest
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        reject_nul_query(&req)?;
        match Query::<GetLoginRequest>::from_request(req, state).await {
            Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
            Ok(request) => Ok(request.0),
        }
    }
}

impl<S> FromRequest<S> for GetOidcCallbackRequest
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        reject_nul_query(&req)?;
        match Query::<GetOidcCallbackRequest>::from_request(req, state).await {
            Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
            Ok(request) => Ok(request.0),
        }
    }
}

impl<S> FromRequest<S> for PostLoginRequest
where
    Bytes: FromRequest<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let req = reject_nul_form(req, state).await?;
        match Form::<PostLoginRequest>::from_request(req, state).await {
            Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
            Ok(body) => Ok(body.0),
        }
    }
}

impl<S> FromRequest<S> for PostSignUpRequest
where
    Bytes: FromRequest<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let req = reject_nul_form(req, state).await?;
        match Form::<PostSignUpRequest>::from_request(req, state).await {
            Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
            Ok(body) => Ok(body.0),
        }
    }
}

impl AuthorizationRequest {
    pub fn session_id(&self) -> &str {
        self.session_id.as_str()
    }

    pub fn allowed(&self) -> Option<bool> {
        if let Some(allow_str) = self.allow.as_deref() {
            return Some(allow_str == ALLOW_VALUE);
        }
        None
    }
}

impl<S> FromRequest<S> for AuthorizationRequest
where
    Bytes: FromRequest<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        reject_nul_query(&req)?;
        let req = reject_nul_form(req, state).await?;
        match *req.method() {
            Method::GET => match Query::<AuthorizationRequest>::from_request(req, state).await {
                Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
                Ok(request) => {
                    // Only the grant page can allow the authorization with POST, so that other
                    // pages cannot skip the grant page by redirecting with `allow`.
                    let mut request = request.0;
                    request.allow = None;
                    Ok(request)
                }
            },
            Method::POST => match Form::<AuthorizationRequest>::from_request(req, state).await {
                Err(e) => Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
                Ok(request) => Ok(request.0),
            },
            _ => Err(OAuth2Error::new_request(Some("invalid method".to_string())).into_response()),
        }
    }
}

impl OxideAuthorizationRequest for AuthorizationRequest {
    fn valid(&self) -> bool {
        true
    }

    fn client_id(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(self.client_id.as_str()))
    }

    fn scope(&'_ self) -> Option<Cow<'_, str>> {
        match self.scope.as_ref() {
            None => None,
            Some(scope) => Some(Cow::from(scope)),
        }
    }

    fn redirect_uri(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(&self.redirect_uri))
    }

    fn state(&'_ self) -> Option<Cow<'_, str>> {
        match self.state.as_ref() {
            None => None,
            Some(state) => Some(Cow::from(state)),
        }
    }

    fn response_type(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(&self.response_type))
    }

    fn extension(&'_ self, key: &str) -> Option<Cow<'_, str>> {
        let value = match key {
            "code_challenge" => self.code_challenge.as_ref(),
            "code_challenge_method" => self.code_challenge_method.as_ref(),
            _ => None,
        };
        value.map(|v| Cow::from(v.as_str()))
    }
}

impl<S> FromRequest<S> for AccessTokenRequest
where
    Bytes: FromRequest<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let authorization = match parse_basic_auth(&req) {
            Err(e) => return Err(e.into_response()),
            Ok(auth) => auth,
        };
        let req = reject_nul_form(req, state).await?;
        let mut request = match Form::<AccessTokenRequest>::from_request(req, state).await {
            Err(e) => return Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
            Ok(request) => request.0,
        };
        request.authorization = authorization;
        Ok(request)
    }
}

impl OxideAccessTokenRequest for AccessTokenRequest {
    fn valid(&self) -> bool {
        true
    }

    fn code(&'_ self) -> Option<Cow<'_, str>> {
        match self.code.as_ref() {
            None => None,
            Some(code) => Some(Cow::from(code)),
        }
    }

    fn authorization(&'_ self) -> Authorization<'_> {
        match self.authorization.as_ref() {
            None => Authorization::None,
            Some(auth) => match auth.1.len() {
                0 => Authorization::Username(Cow::from(auth.0.as_str())),
                _ => Authorization::UsernamePassword(
                    Cow::from(auth.0.as_str()),
                    Cow::from(auth.1.as_slice()),
                ),
            },
        }
    }

    fn client_id(&'_ self) -> Option<Cow<'_, str>> {
        match self.client_id.as_ref() {
            None => None,
            Some(id) => Some(Cow::from(id)),
        }
    }

    fn redirect_uri(&'_ self) -> Option<Cow<'_, str>> {
        match self.redirect_uri.as_ref() {
            None => None,
            Some(uri) => Some(Cow::from(uri)),
        }
    }

    fn grant_type(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(&self.grant_type))
    }

    fn extension(&'_ self, key: &str) -> Option<Cow<'_, str>> {
        match key {
            "code_verifier" => self.code_verifier.as_ref().map(|v| Cow::from(v.as_str())),
            _ => None,
        }
    }

    fn allow_credentials_in_body(&self) -> bool {
        false
    }
}

impl OxideClientCredentialsRequest for AccessTokenRequest {
    fn valid(&self) -> bool {
        true
    }

    fn authorization(&'_ self) -> Option<(Cow<'_, str>, Cow<'_, [u8]>)> {
        match self.authorization.as_ref() {
            None => None,
            Some(auth) => Some((Cow::from(auth.0.as_str()), Cow::from(auth.1.as_slice()))),
        }
    }

    fn scope(&'_ self) -> Option<Cow<'_, str>> {
        match self.scope.as_ref() {
            None => None,
            Some(scope) => Some(Cow::from(scope)),
        }
    }

    fn grant_type(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(&self.grant_type))
    }

    fn extension(&'_ self, _key: &str) -> Option<Cow<'_, str>> {
        None
    }
}

impl<S> FromRequest<S> for RefreshTokenRequest
where
    Bytes: FromRequest<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let authorization = match parse_basic_auth(&req) {
            Err(e) => return Err(e.into_response()),
            Ok(auth) => auth,
        };
        let req = reject_nul_form(req, state).await?;
        let mut request = match Form::<RefreshTokenRequest>::from_request(req, state).await {
            Err(e) => {
                return Err(OAuth2Error::new_request(Some(e.to_string())).into_response());
            }
            Ok(request) => request.0,
        };
        request.authorization = authorization;
        Ok(request)
    }
}

impl OxideRefreshTokenRequest for RefreshTokenRequest {
    fn valid(&self) -> bool {
        true
    }

    fn refresh_token(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(&self.refresh_token))
    }

    fn scope(&'_ self) -> Option<Cow<'_, str>> {
        match self.scope.as_ref() {
            None => None,
            Some(scope) => Some(Cow::from(scope)),
        }
    }

    fn grant_type(&'_ self) -> Option<Cow<'_, str>> {
        Some(Cow::from(&self.grant_type))
    }

    fn authorization(&'_ self) -> Option<(Cow<'_, str>, Cow<'_, [u8]>)> {
        match self.authorization.as_ref() {
            None => None,
            Some(auth) => Some((Cow::from(auth.0.as_str()), Cow::from(auth.1.as_slice()))),
        }
    }

    fn extension(&'_ self, _key: &str) -> Option<Cow<'_, str>> {
        None
    }
}

fn parse_basic_auth(req: &Request) -> Result<Option<(String, Vec<u8>)>, OAuth2Error> {
    let mut auth_all = req.headers().get_all(header::AUTHORIZATION).iter();
    let auth = match auth_all.next() {
        None => return Ok(None),
        Some(auth) => match auth.to_str() {
            Err(e) => return Err(OAuth2Error::new_request(Some(e.to_string()))),
            Ok(auth) => auth,
        },
    };
    if auth_all.next() != None {
        return Err(OAuth2Error::new_request(Some(
            "invalid multiple Authorization header".to_string(),
        )));
    } else if !auth.starts_with("Basic ") || auth.len() < 7 {
        return Err(OAuth2Error::new_request(Some(
            "not a Basic header".to_string(),
        )));
    }
    let auth = match general_purpose::STANDARD.decode(&auth[6..]) {
        Err(e) => match general_purpose::STANDARD_NO_PAD.decode(&auth[6..]) {
            Err(_) => {
                return Err(OAuth2Error::new_request(Some(format!(
                    "invalid Basic content: {}",
                    e
                ))));
            }
            Ok(auth) => auth,
        },
        Ok(auth) => auth,
    };
    let (user, pass) = match auth.iter().position(|&c| c == b':') {
        None => {
            return Err(OAuth2Error::new_request(Some(
                "invalid Basic content".to_string(),
            )));
        }
        Some(i) => (&auth[..i], &auth[i + 1..]),
    };
    let user = match str::from_utf8(user) {
        Err(e) => {
            return Err(OAuth2Error::new_request(Some(format!(
                "invalid Basic content: {}",
                e
            ))));
        }
        Ok(user) => user,
    };
    if user.contains('\0') {
        return Err(OAuth2Error::new_request(Some(NUL_ERR_MSG.to_string())));
    }
    Ok(Some((user.to_string(), pass.to_vec())))
}

/// Rejects the request that contains NUL characters in the query.
fn reject_nul_query(req: &Request) -> Result<(), Response> {
    if let Some(query) = req.uri().query() {
        if query.contains(NUL_ENCODED) {
            return Err(OAuth2Error::new_request(Some(NUL_ERR_MSG.to_string())).into_response());
        }
    }
    Ok(())
}

/// Rejects the request that contains NUL characters in the form body.
async fn reject_nul_form<S>(req: Request, state: &S) -> Result<Request, Response>
where
    S: Send + Sync,
{
    let (parts, body) = req.into_parts();
    let bytes = match Bytes::from_request(Request::from_parts(parts.clone(), body), state).await {
        Err(e) => return Err(OAuth2Error::new_request(Some(e.to_string())).into_response()),
        Ok(bytes) => bytes,
    };
    if bytes.contains(&0)
        || bytes
            .windows(NUL_ENCODED.len())
            .any(|w| w == NUL_ENCODED.as_bytes())
    {
        return Err(OAuth2Error::new_request(Some(NUL_ERR_MSG.to_string())).into_response());
    }
    Ok(Request::from_parts(parts, Body::from(bytes)))
}
