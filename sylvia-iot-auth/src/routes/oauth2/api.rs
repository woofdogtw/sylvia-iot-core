use std::{borrow::Cow, net::SocketAddr, sync::Arc};

use axum::{
    Extension,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use jiff::{SignedDuration, Timestamp};
use oxide_auth::{
    code_grant::{
        accesstoken::{Error as AccessTokenError, Request},
        authorization::{Error as AuthorizationError, Request as OxideAuthorizationRequest},
        client_credentials::Error as ClientCredentialsError,
        refresh::Error as RefreshTokenError,
    },
    primitives::scope::Scope,
};
use oxide_auth_async::code_grant;
use serde_urlencoded;
use tera::{Context, Tera};
use tracing::{error, warn};
use url::{Url, form_urlencoded};

use sylvia_iot_corelib::{constants::ContentType, http::Json, strings};

use super::{
    super::State as AppState,
    endpoint::Endpoint,
    primitive::SECRET_LEN,
    request::{
        self, AccessTokenRequest, AuthorizationRequest, GetAuthRequest, GetLoginRequest,
        PostLoginRequest, RefreshTokenRequest,
    },
    response::OAuth2Error,
};
use crate::{
    libs::password,
    models::{
        Model,
        client::QueryCond as ClientQueryCond,
        login_session::{self, LoginSession, QueryCond as SessionQueryCond},
        user::{QueryCond as UserQueryCond, Updates as UserUpdates},
    },
};

pub const TMPL_LOGIN: &'static str = "login.html";
pub const TMPL_GRANT: &'static str = "grant.html";
const ERR_TOO_MANY_ATTEMPTS: &'static str = "Too many attempts. Please try again later.";

/// `GET /{base}/oauth2/auth`
///
/// Authenticate client and redirect to the login page.
pub async fn get_auth(State(state): State<AppState>, req: GetAuthRequest) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_auth";

    if let Err(resp) = check_auth_params(FN_NAME, &req, &state.model).await {
        return resp;
    }

    let login_state: String = match serde_urlencoded::to_string(&req) {
        Err(e) => {
            let err_str = e.to_string();
            error!(
                "[{}] encode authorize state error: {}",
                FN_NAME,
                err_str.as_str()
            );
            return redirect_server_error(
                FN_NAME,
                req.redirect_uri.as_str(),
                Some(err_str.as_str()),
            );
        }
        Ok(str) => match serde_urlencoded::to_string(GetLoginRequest { state: str }) {
            Err(e) => {
                let err_str = e.to_string();
                error!(
                    "[{}] encode login state error: {}",
                    FN_NAME,
                    err_str.as_str()
                );
                return redirect_server_error(
                    FN_NAME,
                    req.redirect_uri.as_str(),
                    Some(err_str.as_str()),
                );
            }
            Ok(str) => str,
        },
    };
    resp_found(format!("{}/oauth2/login?{}", state.scope_path, login_state))
}

/// `GET /{base}/oauth2/login`
///
/// To render the login page.
pub async fn get_login(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    req: GetLoginRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_login";

    let (_, login_state) = match check_login_state(FN_NAME, req.state.as_str(), &state.model).await
    {
        Err(resp) => return resp,
        Ok(result) => result,
    };

    let mut context = Context::new();
    context.insert("scope_path", &state.scope_path);
    context.insert("state", &login_state);
    let page = match tera.render(TMPL_LOGIN, &context) {
        Err(e) => {
            let err_str = e.to_string();
            error!(
                "[{}] render login template error: {}",
                FN_NAME,
                err_str.as_str()
            );
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(page) => page,
    };

    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page).into_response()
}

/// `POST /{base}/oauth2/login`
///
/// Do the login process.
pub async fn post_login(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    req: PostLoginRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_login";

    let (inner_req, login_state) =
        match check_login_state(FN_NAME, req.state.as_str(), &state.model).await {
            Err(resp) => return resp,
            Ok(result) => result,
        };

    // Check limits before verifying the password. The response is the same whether the account
    // exists or not.
    let limiter = &state.login_limiter;
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr.ip());
    let ip = limiter.client_ip(peer, &headers);
    if !limiter.try_attempt(req.account.as_str(), ip) {
        warn!("[{}] too many attempts of {:?}", FN_NAME, ip);
        let mut context = Context::new();
        context.insert("scope_path", &state.scope_path);
        context.insert("state", &login_state);
        context.insert("error", ERR_TOO_MANY_ATTEMPTS);
        return match tera.render(TMPL_LOGIN, &context) {
            Err(e) => {
                let err_str = e.to_string();
                error!(
                    "[{}] render login template error: {}",
                    FN_NAME,
                    err_str.as_str()
                );
                resp_temporary_unavailable(Some(err_str))
            }
            Ok(page) => (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                page,
            )
                .into_response(),
        };
    }

    let user_cond = UserQueryCond {
        user_id: None,
        account: Some(req.account.as_str()),
    };
    let user = match state.model.user().get(&user_cond).await {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get user DB error: {}", FN_NAME, err_str.as_str());
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(user) => user,
    };

    // Verify the password before checking the user status, and verify with a dummy hash for
    // nonexistent users, so that the response time does not reveal the user status.
    let user_hash = user
        .as_ref()
        .map(|user| (user.salt.as_str(), user.password.as_str()));
    let new_salt_hash = match password::verify(req.password.as_str(), user_hash).await {
        Err(e) => {
            error!("[{}] {}", FN_NAME, e);
            return resp_server_error(Some(e));
        }
        Ok((false, _)) => {
            limiter.fail(req.account.as_str());
            return resp_invalid_auth(None);
        }
        Ok((true, new_salt_hash)) => new_salt_hash,
    };
    let user = match user {
        Some(user) if user.is_active() => user,
        _ => {
            limiter.fail(req.account.as_str());
            return resp_invalid_auth(None);
        }
    };
    limiter.succeed(req.account.as_str());
    // Re-hash the password with a new salt if the hash is generated by the legacy format or other
    // rounds.
    if let Some((new_salt, new_hash)) = new_salt_hash {
        let updates = UserUpdates {
            password: Some(new_hash),
            salt: Some(new_salt),
            ..Default::default()
        };
        if let Err(e) = state
            .model
            .user()
            .update(user.user_id.as_str(), &updates)
            .await
        {
            error!("[{}] re-hash password error: {}", FN_NAME, e);
        }
    }

    let session = LoginSession {
        session_id: strings::randomstring(SECRET_LEN),
        expires_at: Timestamp::now() + SignedDuration::from_secs(login_session::EXPIRES),
        user_id: user.user_id,
        client_id: inner_req.client_id,
        redirect_uri: inner_req.redirect_uri,
    };
    if let Err(e) = state.model.login_session().add(&session).await {
        let err_str = e.to_string();
        error!("[{}] add login session error: {}", FN_NAME, e);
        return resp_temporary_unavailable(Some(err_str));
    }
    resp_found(format!(
        "{}/oauth2/authorize?{}&session_id={}",
        state.scope_path, login_state, session.session_id
    ))
}

/// `GET /{base}/oauth2/authorize` and `POST /{base}/oauth2/authorize`
///
/// To render the OAuth2 grant page or to authorize the client and grant.
pub async fn authorize(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    req: AuthorizationRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "authorize";

    let mut endpoint = Endpoint::new(state.model.clone(), None);
    let pending = match code_grant::authorization::authorization_code(&mut endpoint, &req).await {
        Err(e) => match e {
            AuthorizationError::Ignore => {
                return resp_invalid_request(None);
            }
            AuthorizationError::Redirect(url) => {
                let url: Url = url.into();
                return resp_found(url.to_string());
            }
            AuthorizationError::PrimitiveError => {
                error!("[{}] authorize() with primitive error", FN_NAME);
                return resp_temporary_unavailable(None);
            }
        },
        Ok(pending) => pending,
    };

    if let Some(allowed) = req.allowed() {
        match allowed {
            false => {
                // The session cannot be used anymore after denying.
                let cond = SessionQueryCond {
                    session_id: Some(req.session_id()),
                    ..Default::default()
                };
                if let Err(e) = state.model.login_session().del(&cond).await {
                    error!("[{}] authorize() remove session ID error: {}", FN_NAME, e);
                    return resp_temporary_unavailable(None);
                }
                if let Err(e) = pending.deny() {
                    match e {
                        AuthorizationError::Redirect(url) => {
                            let url: Url = url.into();
                            return resp_found(url.to_string());
                        }
                        _ => (),
                    }
                }
                return resp_server_error(Some("deny error".to_string()));
            }
            true => {
                let session_id = req.session_id();
                let session = match state.model.login_session().get(session_id).await {
                    Err(e) => {
                        error!("[{}] authorize() with primitive error: {}", FN_NAME, e);
                        return resp_temporary_unavailable(None);
                    }
                    Ok(session) => match session {
                        None => {
                            warn!("[{}] authorize() with invalid session ID", FN_NAME);
                            return resp_invalid_auth(None);
                        }
                        Some(session) => session,
                    },
                };
                let cond = SessionQueryCond {
                    session_id: Some(session_id),
                    ..Default::default()
                };
                if let Err(e) = state.model.login_session().del(&cond).await {
                    error!("[{}] authorize() remove session ID error: {}", FN_NAME, e);
                    return resp_temporary_unavailable(None);
                }
                // The session must be valid and created for this client.
                if session.expires_at < Timestamp::now() {
                    warn!("[{}] authorize() with expired session ID", FN_NAME);
                    return resp_invalid_auth(None);
                } else if req.client_id().as_deref() != Some(session.client_id.as_str())
                    || req.redirect_uri().as_deref() != Some(session.redirect_uri.as_str())
                {
                    warn!("[{}] authorize() with session of other client", FN_NAME);
                    return resp_invalid_auth(None);
                }
                match pending
                    .authorize(&mut endpoint, Cow::from(session.user_id))
                    .await
                {
                    Err(_) => {
                        error!("[{}] authorize error", FN_NAME);
                        return resp_temporary_unavailable(None);
                    }
                    Ok(url) => {
                        return resp_found(url.to_string());
                    }
                }
            }
        }
    }

    let client_id = req.client_id().unwrap();
    let client_cond = ClientQueryCond {
        user_id: None,
        client_id: Some(client_id.as_ref()),
    };
    let client_name = match state.model.client().get(&client_cond).await {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get client DB error: {}", FN_NAME, err_str.as_str());
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(client) => match client {
            None => {
                return resp_invalid_request(Some("invalid client"));
            }
            Some(client) => client.name,
        },
    };

    let mut context = Context::new();
    context.insert("scope_path", &state.scope_path);
    context.insert("client_name", &client_name);
    context.insert("session_id", req.session_id());
    context.insert("client_id", client_id.as_ref());
    context.insert("response_type", req.response_type().unwrap().as_ref());
    context.insert("redirect_uri", req.redirect_uri().unwrap().as_ref());
    context.insert("allow_value", request::ALLOW_VALUE);
    let scope = req.scope();
    if let Some(ref scope) = scope {
        context.insert("scope", scope);
    }
    let state = req.state();
    if let Some(ref state) = state {
        context.insert("state", state);
    }
    for key in ["code_challenge", "code_challenge_method"] {
        context.insert(key, &req.extension(key));
    }
    let page = match tera.render(TMPL_GRANT, &context) {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get client DB error: {}", FN_NAME, err_str.as_str());
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(page) => page,
    };
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page).into_response()
}

/// `POST /{base}/oauth2/token`
///
/// To generate an access token with the authorization code or client credentials.
pub async fn post_token(
    State(state): State<AppState>,
    req: AccessTokenRequest,
) -> impl IntoResponse {
    let mut endpoint = Endpoint::new(state.model.clone(), None);

    if let Some(grant_type) = req.grant_type() {
        if grant_type.eq("client_credentials") {
            return client_credentials_token(&req, &state, &mut endpoint).await;
        }
    }

    let token = match code_grant::access_token::access_token(&mut endpoint, &req).await {
        Err(e) => match e {
            AccessTokenError::Invalid(desc) => {
                return (
                    StatusCode::BAD_REQUEST,
                    [(header::CONTENT_TYPE, ContentType::JSON)],
                    desc.to_json(),
                )
                    .into_response();
            }
            AccessTokenError::Unauthorized(desc, authtype) => {
                return (
                    StatusCode::UNAUTHORIZED,
                    [
                        (header::CONTENT_TYPE, ContentType::JSON),
                        (header::WWW_AUTHENTICATE, authtype.as_str()),
                    ],
                    desc.to_json(),
                )
                    .into_response();
            }
            // TODO: handle this
            AccessTokenError::Primitive(_e) => {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
        },
        Ok(token) => token,
    };
    ([(header::CONTENT_TYPE, ContentType::JSON)], token.to_json()).into_response()
}

/// `POST /{base}/oauth2/refresh`
///
/// To refresh an access token.
pub async fn post_refresh(
    State(state): State<AppState>,
    req: RefreshTokenRequest,
) -> impl IntoResponse {
    let mut endpoint = Endpoint::new(state.model.clone(), None);
    let token = match code_grant::refresh::refresh(&mut endpoint, &req).await {
        Err(e) => match e {
            RefreshTokenError::Invalid(desc) => {
                return (
                    StatusCode::BAD_REQUEST,
                    [(header::CONTENT_TYPE, ContentType::JSON)],
                    desc.to_json(),
                )
                    .into_response();
            }
            RefreshTokenError::Unauthorized(desc, authtype) => {
                return (
                    StatusCode::UNAUTHORIZED,
                    [
                        (header::CONTENT_TYPE, ContentType::JSON),
                        (header::WWW_AUTHENTICATE, authtype.as_str()),
                    ],
                    desc.to_json(),
                )
                    .into_response();
            }
            RefreshTokenError::Primitive => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
        Ok(token) => token,
    };
    ([(header::CONTENT_TYPE, ContentType::JSON)], token.to_json()).into_response()
}

async fn client_credentials_token(
    req: &AccessTokenRequest,
    state: &AppState,
    endpoint: &mut Endpoint,
) -> Response {
    let pending = match code_grant::client_credentials::client_credentials(endpoint, req).await {
        Err(e) => return resp_client_credentials_error(e),
        Ok(pending) => pending,
    };

    // The resource owner of the client credentials grant is the owner of the client.
    let client_id = pending.as_solicitation().pre_grant().client_id.clone();
    let cond = ClientQueryCond {
        client_id: Some(client_id.as_str()),
        ..Default::default()
    };
    let owner_id = match state.model.client().get(&cond).await {
        Err(e) => return resp_temporary_unavailable(Some(format!("{}", e))),
        Ok(client) => match client {
            None => return resp_invalid_client(None),
            Some(client) => client.user_id,
        },
    };

    // Do not issue refresh tokens for the client credentials grant (RFC 6749 section 4.4.3).
    let token = match pending.issue(endpoint, owner_id, false).await {
        Err(e) => return resp_client_credentials_error(e),
        Ok(token) => token,
    };
    ([(header::CONTENT_TYPE, ContentType::JSON)], token.to_json()).into_response()
}

/// To respond errors of the client credentials grant.
fn resp_client_credentials_error(e: ClientCredentialsError) -> Response {
    match e {
        ClientCredentialsError::Ignore => resp_invalid_client(None),
        ClientCredentialsError::Invalid(desc) => (
            StatusCode::BAD_REQUEST,
            [(header::CONTENT_TYPE, ContentType::JSON)],
            desc.to_json(),
        )
            .into_response(),
        ClientCredentialsError::Unauthorized(desc, authtype) => (
            StatusCode::UNAUTHORIZED,
            [
                (header::CONTENT_TYPE, ContentType::JSON),
                (header::WWW_AUTHENTICATE, authtype.as_str()),
            ],
            desc.to_json(),
        )
            .into_response(),
        ClientCredentialsError::Primitive(_) => resp_temporary_unavailable(None),
    }
}

/// To parse and check the login state. Returns the parsed content and the state re-serialized from
/// it, so that unknown parameters in the raw state are dropped.
async fn check_login_state(
    fn_name: &str,
    login_state: &str,
    model: &Arc<dyn Model>,
) -> Result<(GetAuthRequest, String), Response> {
    if login_state.len() == 0 {
        warn!("[{}] empty state content", fn_name);
        return Err(resp_invalid_request(Some("invalid state content")));
    }
    let inner_req = match serde_urlencoded::from_str::<GetAuthRequest>(login_state) {
        Err(e) => {
            warn!(
                "[{}] parse state error: {}, content: {}",
                fn_name, e, login_state
            );
            return Err(resp_invalid_request(Some("invalid state content")));
        }
        Ok(inner_req) => inner_req,
    };
    check_auth_params(fn_name, &inner_req, model).await?;
    match serde_urlencoded::to_string(&inner_req) {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] encode state error: {}", fn_name, err_str.as_str());
            Err(resp_server_error(Some(err_str)))
        }
        Ok(login_state) => Ok((inner_req, login_state)),
    }
}

/// To check the authorization grant flow parameters.
async fn check_auth_params(
    fn_name: &str,
    req: &GetAuthRequest,
    model: &Arc<dyn Model>,
) -> Result<(), Response> {
    if req.response_type != "code" {
        return Err(resp_invalid_request(Some("unsupport response_type")));
    }

    let client_cond = ClientQueryCond {
        user_id: None,
        client_id: Some(req.client_id.as_str()),
    };
    match model.client().get(&client_cond).await {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get client DB error: {}", fn_name, err_str.as_str());
            return Err(resp_temporary_unavailable(Some(err_str)));
        }
        Ok(client) => match client {
            None => {
                return Err(resp_invalid_request(Some("invalid client")));
            }
            Some(client) => {
                if !client.redirect_uris.contains(&req.redirect_uri) {
                    return Err(resp_invalid_request(Some("invalid redirect_uri")));
                } else if client.scopes.len() > 0 {
                    if req.scope.is_none() {
                        return Err(redirect_invalid_scope(&req.redirect_uri));
                    }
                    let req_scopes = match req.scope.as_ref().unwrap().parse::<Scope>() {
                        Err(_e) => {
                            // TODO: handle this with the error reason.
                            return Err(redirect_invalid_scope(&req.redirect_uri));
                        }
                        Ok(scopes) => scopes,
                    };
                    let client_scopes = match client.scopes.join(" ").parse::<Scope>() {
                        Err(e) => {
                            error!("[{}] parse client scopes error: {}", fn_name, e);
                            return Err(redirect_server_error(fn_name, &req.redirect_uri, None));
                        }
                        Ok(scopes) => scopes,
                    };
                    if !req_scopes.allow_access(&client_scopes) {
                        return Err(redirect_invalid_scope(&req.redirect_uri));
                    }
                }
            }
        },
    }

    // PKCE with the S256 method is required for all clients.
    match (
        req.code_challenge.as_ref(),
        req.code_challenge_method.as_deref(),
    ) {
        (None, _) => Err(redirect_invalid_request(
            &req.redirect_uri,
            "code_challenge required",
        )),
        (Some(_), Some("S256")) => Ok(()),
        (Some(_), _) => Err(redirect_invalid_request(
            &req.redirect_uri,
            "code_challenge_method must be S256",
        )),
    }
}

fn redirect_invalid_scope(redirect_uri: &str) -> Response {
    resp_found(format!("{}?error=invalid_scope", redirect_uri))
}

fn redirect_invalid_request(redirect_uri: &str, description: &str) -> Response {
    let description: String = form_urlencoded::byte_serialize(description.as_bytes()).collect();
    resp_found(format!(
        "{}?error=invalid_request&error_description={}",
        redirect_uri, description
    ))
}

fn redirect_server_error(fn_name: &str, redirect_uri: &str, description: Option<&str>) -> Response {
    let location = match description {
        None => format!("{}?error=server_error", redirect_uri),
        Some(desc) => {
            let err_desc = [("error_description", desc)];
            match serde_urlencoded::to_string(&err_desc) {
                Err(e) => {
                    error!("[{}] redirect server_error encode error: {}", fn_name, e);
                    format!("{}?error=server_error", redirect_uri)
                }
                Ok(qs) => format!("{}?error=server_error&{}", redirect_uri, qs),
            }
        }
    };
    resp_found(location)
}

fn resp_found(location: String) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, location)]).into_response()
}

fn resp_invalid_auth<'a>(description: Option<&'a str>) -> Response {
    let description = match description {
        None => None,
        Some(description) => Some(description.to_string()),
    };
    (
        StatusCode::BAD_REQUEST,
        Json(OAuth2Error::new("invalid_auth", description)),
    )
        .into_response()
}

fn resp_invalid_client<'a>(description: Option<&'a str>) -> Response {
    let description = match description {
        None => None,
        Some(description) => Some(description.to_string()),
    };
    (
        StatusCode::UNAUTHORIZED,
        Json(OAuth2Error::new("invalid_client", description)),
    )
        .into_response()
}

fn resp_invalid_request<'a>(description: Option<&'a str>) -> Response {
    let description = match description {
        None => None,
        Some(description) => Some(description.to_string()),
    };
    (
        StatusCode::BAD_REQUEST,
        Json(OAuth2Error::new("invalid_request", description)),
    )
        .into_response()
}

fn resp_server_error(description: Option<String>) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(OAuth2Error::new("server_error", description)),
    )
        .into_response()
}

fn resp_temporary_unavailable(description: Option<String>) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(OAuth2Error::new("temporarily_unavailable", description)),
    )
        .into_response()
}
