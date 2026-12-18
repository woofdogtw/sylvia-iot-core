use std::{borrow::Cow, collections::HashMap, net::SocketAddr, sync::Arc};

use axum::{
    Extension,
    extract::{ConnectInfo, Path, State},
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
use serde::Serialize;
use serde_json::Map;
use serde_urlencoded;
use tera::{Context, Tera};
use tracing::{error, warn};
use url::{Url, form_urlencoded};

use sylvia_iot_corelib::{constants::ContentType, http::Json, strings};

use super::{
    super::{OidcOptions, State as AppState},
    endpoint::Endpoint,
    primitive::SECRET_LEN,
    request::{
        self, AccessTokenRequest, AuthorizationRequest, GetAuthRequest, GetLoginRequest,
        GetOidcCallbackRequest, PostLoginRequest, PostSignUpRequest, RefreshTokenRequest,
    },
    response::{OAuth2Error, PostSignUp, PostSignUpData},
};
use crate::{
    libs::{
        oidc::{Error as OidcError, Identity, Provider},
        password,
    },
    models::{
        Model,
        client::QueryCond as ClientQueryCond,
        login_session::{self, LoginSession, QueryCond as SessionQueryCond},
        oidc_state::{self, OidcState},
        user::{
            ListQueryCond as UserListQueryCond, QueryCond as UserQueryCond, Updates as UserUpdates,
            User,
        },
        user_identity::UserIdentity,
    },
};

/// Errors of [`add_oidc_user()`].
enum AddOidcUserError {
    /// Renders the login page with the status code and the error message.
    Page(StatusCode, &'static str),
    Response(Response),
}

/// The variables of the sign-up page.
#[derive(Default)]
struct SignUpPage<'a> {
    account: &'a str,
    name: &'a str,
    error: Option<&'a str>,
    message: Option<&'a str>,
}

/// The provider button of the login page.
#[derive(Serialize)]
struct OidcButton<'a> {
    id: &'a str,
    name: &'a str,
}

pub const TMPL_LOGIN: &'static str = "login.html";
pub const TMPL_GRANT: &'static str = "grant.html";
pub const TMPL_SIGNUP: &'static str = "signup.html";
const ERR_TOO_MANY_ATTEMPTS: &'static str = "Too many attempts. Please try again later.";
const ERR_TOO_MANY_PENDING: &'static str =
    "Too many accounts are waiting for verification. Please try again later.";
const ERR_ACCOUNT_FORMAT: &'static str = "The account must be an email or start with a letter or a digit followed by letters, digits, - or _.";
const ERR_PASSWORD_EMPTY: &'static str = "The password must not be empty.";
const ERR_PASSWORD_CONFIRM: &'static str = "The passwords do not match.";
const ERR_ACCOUNT_EXIST: &'static str = "The account already exists.";
const MSG_SIGNED_UP: &'static str = "The account is created. Please log in.";
const MSG_SIGNED_UP_PENDING: &'static str =
    "The account is created. Please wait for an administrator to verify it.";
const ERR_OIDC_UNAVAILABLE: &'static str =
    "Failed to connect to the external account provider. Please try again later.";
const ERR_OIDC_FAILED: &'static str = "Failed to log in with the external account.";
const ERR_OIDC_NOT_ALLOWED: &'static str = "The domain of the external account is not allowed.";
const ERR_OIDC_NOT_REGISTERED: &'static str = "The external account is not registered.";
const ERR_OIDC_NO_EMAIL: &'static str = "The external account has no verified email.";
const ERR_OIDC_ACCOUNT_EXIST: &'static str =
    "The account already exists. Please use another account.";
const ERR_OIDC_UNAVAILABLE_USER: &'static str = "The account is not available.";
const ID_RAND_LEN: usize = 8;
const OIDC_RAND_LEN: usize = 32;
const PKCE_VERIFIER_LEN: usize = 64;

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
    render_login(
        FN_NAME,
        &tera,
        &state,
        login_state.as_str(),
        StatusCode::OK,
        None,
    )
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

    // Ignore spaces around the account that users may type by mistake.
    let account = req.account.trim();

    // Check limits before verifying the password. The response is the same whether the account
    // exists or not.
    let limiter = &state.login_limiter;
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr.ip());
    let ip = limiter.client_ip(peer, &headers);
    if !limiter.try_attempt(account, ip) {
        warn!("[{}] too many attempts of {:?}", FN_NAME, ip);
        return render_login(
            FN_NAME,
            &tera,
            &state,
            login_state.as_str(),
            StatusCode::TOO_MANY_REQUESTS,
            Some(ERR_TOO_MANY_ATTEMPTS),
        );
    }

    let user_cond = UserQueryCond {
        user_id: None,
        account: Some(account),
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
            limiter.fail(account);
            return resp_invalid_auth(None);
        }
        Ok((true, new_salt_hash)) => new_salt_hash,
    };
    let user = match user {
        Some(user) if user.is_active() => user,
        _ => {
            limiter.fail(account);
            return resp_invalid_auth(None);
        }
    };
    limiter.succeed(account);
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

    resp_login_session(
        FN_NAME,
        &state,
        user.user_id,
        inner_req,
        login_state.as_str(),
    )
    .await
}

/// `GET /{base}/oauth2/signup`
///
/// To render the sign-up page.
pub async fn get_signup(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    req: GetLoginRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_signup";

    let (_, login_state) = match check_login_state(FN_NAME, req.state.as_str(), &state.model).await
    {
        Err(resp) => return resp,
        Ok(result) => result,
    };
    render_signup(
        FN_NAME,
        &tera,
        &state,
        login_state.as_str(),
        StatusCode::OK,
        &SignUpPage::default(),
    )
}

/// `POST /{base}/oauth2/signup`
///
/// To create an account by the user.
pub async fn post_signup(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    req: PostSignUpRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_signup";

    let (_, login_state) = match check_login_state(FN_NAME, req.state.as_str(), &state.model).await
    {
        Err(resp) => return resp,
        Ok(result) => result,
    };
    let sign_up = match state.sign_up.as_ref() {
        None => return resp_invalid_request(Some("sign-up is disabled")),
        Some(sign_up) => sign_up,
    };
    let account = req.account.trim().to_lowercase();
    let name = req.name.as_deref().unwrap_or("");
    // Respond JSON instead of the page for programs.
    let json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains(ContentType::JSON));
    let render = |status: StatusCode, error: Option<&str>, message: Option<&str>| {
        if let (true, Some(error)) = (json, error) {
            let code = match status {
                StatusCode::TOO_MANY_REQUESTS => "temporarily_unavailable",
                _ => "invalid_request",
            };
            let body = OAuth2Error::new(code, Some(error.to_string()));
            return (status, Json(body)).into_response();
        }
        let page = SignUpPage {
            account: match message {
                None => account.as_str(),
                Some(_) => "",
            },
            name: match message {
                None => name,
                Some(_) => "",
            },
            error,
            message,
        };
        render_signup(FN_NAME, &tera, &state, login_state.as_str(), status, &page)
    };

    // Check limits before any database operation and hashing.
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr.ip());
    let ip = state.login_limiter.client_ip(peer, &headers);
    if !sign_up.limiter.try_attempt(ip) {
        warn!("[{}] too many sign-ups of {:?}", FN_NAME, ip);
        return render(
            StatusCode::TOO_MANY_REQUESTS,
            Some(ERR_TOO_MANY_ATTEMPTS),
            None,
        );
    }

    if !strings::is_account(account.as_str()) {
        return render(StatusCode::BAD_REQUEST, Some(ERR_ACCOUNT_FORMAT), None);
    } else if req.password.len() == 0 {
        return render(StatusCode::BAD_REQUEST, Some(ERR_PASSWORD_EMPTY), None);
    } else if req.password != req.confirm {
        return render(StatusCode::BAD_REQUEST, Some(ERR_PASSWORD_CONFIRM), None);
    }

    if !sign_up.auto_verify && sign_up.max_pending > 0 {
        let cond = UserListQueryCond {
            verified_at: Some(false),
            ..Default::default()
        };
        match state.model.user().count(&cond).await {
            Err(e) => {
                let err_str = e.to_string();
                error!("[{}] count user DB error: {}", FN_NAME, err_str.as_str());
                return resp_temporary_unavailable(Some(err_str));
            }
            Ok(count) => {
                if count >= sign_up.max_pending {
                    warn!("[{}] too many unverified users: {}", FN_NAME, count);
                    return render(
                        StatusCode::TOO_MANY_REQUESTS,
                        Some(ERR_TOO_MANY_PENDING),
                        None,
                    );
                }
            }
        }
    }

    let cond = UserQueryCond {
        user_id: None,
        account: Some(account.as_str()),
    };
    match state.model.user().get(&cond).await {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get user DB error: {}", FN_NAME, err_str.as_str());
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(Some(_)) => {
            return render(StatusCode::BAD_REQUEST, Some(ERR_ACCOUNT_EXIST), None);
        }
        Ok(None) => (),
    }

    let now = Timestamp::now();
    let salt = strings::randomstring(password::SALT_LEN);
    let password = match password::hash(req.password.as_str(), salt.as_str()).await {
        Err(e) => {
            error!("[{}] {}", FN_NAME, e);
            return resp_server_error(Some(e));
        }
        Ok(password) => password,
    };
    let (verified_at, expired_at) = match sign_up.auto_verify {
        false => match SignedDuration::try_from(sign_up.expires)
            .ok()
            .and_then(|expires| now.checked_add(expires).ok())
        {
            None => {
                error!("[{}] invalid expiration time", FN_NAME);
                return resp_server_error(Some("invalid expiration time".to_string()));
            }
            Some(expired_at) => (None, Some(expired_at)),
        },
        true => (Some(now), None),
    };
    let user_id = strings::random_id(&now, ID_RAND_LEN);
    let user = User {
        user_id: user_id.clone(),
        account: account.clone(),
        created_at: now,
        modified_at: now,
        verified_at,
        expired_at,
        disabled_at: None,
        roles: HashMap::new(),
        password,
        salt,
        name: name.to_string(),
        info: Map::new(),
    };
    if let Err(e) = state.model.user().add(&user).await {
        let err_str = e.to_string();
        error!("[{}] add user DB error: {}", FN_NAME, err_str.as_str());
        return resp_temporary_unavailable(Some(err_str));
    }
    if json {
        let data = PostSignUpData {
            user_id,
            verified: sign_up.auto_verify,
        };
        return Json(PostSignUp { data }).into_response();
    }
    let message = match sign_up.auto_verify {
        false => MSG_SIGNED_UP_PENDING,
        true => MSG_SIGNED_UP,
    };
    render(StatusCode::OK, None, Some(message))
}

/// `GET /{base}/oauth2/oidc/{provider}`
///
/// To redirect to the OpenID Connect provider.
pub async fn get_oidc(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    Path(provider_id): Path<String>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    req: GetLoginRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_oidc";

    let (_, login_state) = match check_login_state(FN_NAME, req.state.as_str(), &state.model).await
    {
        Err(resp) => return resp,
        Ok(result) => result,
    };
    let (oidc, provider) = match find_provider(&state, provider_id.as_str()) {
        None => return resp_invalid_request(Some("unknown provider")),
        Some(result) => result,
    };
    let render = |status: StatusCode, error: &str| {
        render_login(
            FN_NAME,
            &tera,
            &state,
            login_state.as_str(),
            status,
            Some(error),
        )
    };

    // Check limits before any database operation and connection to the provider.
    let peer = connect_info.map(|Extension(ConnectInfo(addr))| addr.ip());
    let ip = state.login_limiter.client_ip(peer, &headers);
    if !oidc.limiter.try_attempt(ip) {
        warn!("[{}] too many attempts of {:?}", FN_NAME, ip);
        return render(StatusCode::TOO_MANY_REQUESTS, ERR_TOO_MANY_ATTEMPTS);
    }

    let item = OidcState {
        state_id: strings::randomstring(OIDC_RAND_LEN),
        expires_at: Timestamp::now() + SignedDuration::from_secs(oidc_state::EXPIRES),
        provider: provider_id.clone(),
        nonce: strings::randomstring(OIDC_RAND_LEN),
        code_verifier: strings::randomstring(PKCE_VERIFIER_LEN),
        login_state: login_state.clone(),
    };
    let url = match provider
        .auth_url(
            item.state_id.as_str(),
            item.nonce.as_str(),
            item.code_verifier.as_str(),
        )
        .await
    {
        Err(e) => {
            error!("[{}] provider {} error: {}", FN_NAME, provider_id, e);
            return render(StatusCode::SERVICE_UNAVAILABLE, ERR_OIDC_UNAVAILABLE);
        }
        Ok(url) => url,
    };
    if let Err(e) = state.model.oidc_state().add(&item).await {
        let err_str = e.to_string();
        error!("[{}] add OIDC state error: {}", FN_NAME, err_str.as_str());
        return resp_temporary_unavailable(Some(err_str));
    }
    resp_found(url)
}

/// `GET /{base}/oauth2/oidc/{provider}/callback`
///
/// To log in with the identity from the OpenID Connect provider.
pub async fn get_oidc_callback(
    State(state): State<AppState>,
    Extension(tera): Extension<Tera>,
    Path(provider_id): Path<String>,
    req: GetOidcCallbackRequest,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_oidc_callback";

    let state_id = match req.state.as_deref() {
        None | Some("") => return resp_invalid_request(Some("invalid state")),
        Some(state_id) => state_id,
    };
    let item = match state.model.oidc_state().get(state_id).await {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get OIDC state error: {}", FN_NAME, err_str.as_str());
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(None) => return resp_invalid_request(Some("invalid state")),
        Ok(Some(item)) => item,
    };
    // The state is used only once.
    if let Err(e) = state.model.oidc_state().del(state_id).await {
        let err_str = e.to_string();
        error!(
            "[{}] delete OIDC state error: {}",
            FN_NAME,
            err_str.as_str()
        );
        return resp_temporary_unavailable(Some(err_str));
    }
    if item.provider != provider_id || item.expires_at < Timestamp::now() {
        return resp_invalid_request(Some("invalid state"));
    }
    let (inner_req, login_state) =
        match check_login_state(FN_NAME, item.login_state.as_str(), &state.model).await {
            Err(resp) => return resp,
            Ok(result) => result,
        };
    let provider = match find_provider(&state, provider_id.as_str()) {
        None => return resp_invalid_request(Some("unknown provider")),
        Some((_, provider)) => provider,
    };
    let render = |status: StatusCode, error: &str| {
        render_login(
            FN_NAME,
            &tera,
            &state,
            login_state.as_str(),
            status,
            Some(error),
        )
    };

    if let Some(error) = req.error.as_ref() {
        warn!(
            "[{}] provider {} error: {} {}",
            FN_NAME,
            provider_id,
            error,
            req.error_description.as_deref().unwrap_or("")
        );
        return render(StatusCode::UNAUTHORIZED, ERR_OIDC_FAILED);
    }
    let code = match req.code.as_deref() {
        None | Some("") => return render(StatusCode::BAD_REQUEST, ERR_OIDC_FAILED),
        Some(code) => code,
    };
    let identity = match provider
        .identity(code, item.code_verifier.as_str(), item.nonce.as_str())
        .await
    {
        Err(OidcError::Unavailable(e)) => {
            error!("[{}] provider {} error: {}", FN_NAME, provider_id, e);
            return render(StatusCode::SERVICE_UNAVAILABLE, ERR_OIDC_UNAVAILABLE);
        }
        Err(OidcError::Invalid(e)) => {
            warn!("[{}] provider {} invalid: {}", FN_NAME, provider_id, e);
            return render(StatusCode::UNAUTHORIZED, ERR_OIDC_FAILED);
        }
        Ok(identity) => identity,
    };
    if !provider.allows(identity.email.as_deref()) {
        return render(StatusCode::FORBIDDEN, ERR_OIDC_NOT_ALLOWED);
    }

    let binding = match state
        .model
        .user_identity()
        .get(provider_id.as_str(), identity.subject.as_str())
        .await
    {
        Err(e) => {
            let err_str = e.to_string();
            error!(
                "[{}] get user identity error: {}",
                FN_NAME,
                err_str.as_str()
            );
            return resp_temporary_unavailable(Some(err_str));
        }
        Ok(binding) => binding,
    };
    let user_id = match binding {
        None => match add_oidc_user(FN_NAME, &state.model, provider.as_ref(), &identity).await {
            Err(AddOidcUserError::Page(status, error)) => return render(status, error),
            Err(AddOidcUserError::Response(resp)) => return resp,
            Ok(user_id) => user_id,
        },
        Some(binding) => {
            let cond = UserQueryCond {
                user_id: Some(binding.user_id.as_str()),
                account: None,
            };
            match state.model.user().get(&cond).await {
                Err(e) => {
                    let err_str = e.to_string();
                    error!("[{}] get user DB error: {}", FN_NAME, err_str.as_str());
                    return resp_temporary_unavailable(Some(err_str));
                }
                Ok(Some(user)) if user.is_active() => user.user_id,
                Ok(_) => return render(StatusCode::FORBIDDEN, ERR_OIDC_UNAVAILABLE_USER),
            }
        }
    };
    resp_login_session(FN_NAME, &state, user_id, inner_req, login_state.as_str()).await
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

/// To render the login page with the status code.
fn render_login(
    fn_name: &str,
    tera: &Tera,
    state: &AppState,
    login_state: &str,
    status: StatusCode,
    error: Option<&str>,
) -> Response {
    let oidc: Vec<OidcButton> = match state.oidc.as_ref() {
        None => vec![],
        Some(oidc) => oidc
            .providers
            .iter()
            .map(|p| OidcButton {
                id: p.id(),
                name: p.name(),
            })
            .collect(),
    };
    let mut context = Context::new();
    context.insert("scope_path", &state.scope_path);
    context.insert("state", login_state);
    context.insert("signup", &state.sign_up.is_some());
    context.insert("state_query", &state_query(login_state));
    context.insert("oidc", &oidc);
    if let Some(error) = error {
        context.insert("error", error);
    }
    match tera.render(TMPL_LOGIN, &context) {
        Err(e) => {
            let err_str = e.to_string();
            error!(
                "[{}] render login template error: {}",
                fn_name,
                err_str.as_str()
            );
            resp_temporary_unavailable(Some(err_str))
        }
        Ok(page) => (
            status,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            page,
        )
            .into_response(),
    }
}

/// To create the login session of the user and to redirect to the grant page.
async fn resp_login_session(
    fn_name: &str,
    state: &AppState,
    user_id: String,
    inner_req: GetAuthRequest,
    login_state: &str,
) -> Response {
    let session = LoginSession {
        session_id: strings::randomstring(SECRET_LEN),
        expires_at: Timestamp::now() + SignedDuration::from_secs(login_session::EXPIRES),
        user_id,
        client_id: inner_req.client_id,
        redirect_uri: inner_req.redirect_uri,
    };
    if let Err(e) = state.model.login_session().add(&session).await {
        let err_str = e.to_string();
        error!("[{}] add login session error: {}", fn_name, e);
        return resp_temporary_unavailable(Some(err_str));
    }
    resp_found(format!(
        "{}/oauth2/authorize?{}&session_id={}",
        state.scope_path, login_state, session.session_id
    ))
}

/// To find the OpenID Connect options and the provider.
fn find_provider<'a>(
    state: &'a AppState,
    provider_id: &str,
) -> Option<(&'a OidcOptions, &'a Arc<Provider>)> {
    let oidc = state.oidc.as_ref()?;
    let provider = oidc.providers.iter().find(|p| p.id() == provider_id)?;
    Some((oidc, provider))
}

/// To create a verified user without a password for the new external account and to bind the
/// identity. Returns the user ID.
async fn add_oidc_user(
    fn_name: &str,
    model: &Arc<dyn Model>,
    provider: &Provider,
    identity: &Identity,
) -> Result<String, AddOidcUserError> {
    if !provider.auto_create() {
        return Err(AddOidcUserError::Page(
            StatusCode::FORBIDDEN,
            ERR_OIDC_NOT_REGISTERED,
        ));
    }
    let account = match identity.email.as_deref() {
        Some(email) if strings::is_account(email) => email,
        _ => {
            return Err(AddOidcUserError::Page(
                StatusCode::FORBIDDEN,
                ERR_OIDC_NO_EMAIL,
            ));
        }
    };
    let cond = UserQueryCond {
        user_id: None,
        account: Some(account),
    };
    match model.user().get(&cond).await {
        Err(e) => {
            let err_str = e.to_string();
            error!("[{}] get user DB error: {}", fn_name, err_str.as_str());
            return Err(AddOidcUserError::Response(resp_temporary_unavailable(
                Some(err_str),
            )));
        }
        Ok(Some(_)) => {
            return Err(AddOidcUserError::Page(
                StatusCode::BAD_REQUEST,
                ERR_OIDC_ACCOUNT_EXIST,
            ));
        }
        Ok(None) => (),
    }

    let now = Timestamp::now();
    let user_id = strings::random_id(&now, ID_RAND_LEN);
    let user = User {
        user_id: user_id.clone(),
        account: account.to_string(),
        created_at: now,
        modified_at: now,
        verified_at: Some(now),
        expired_at: None,
        disabled_at: None,
        roles: HashMap::new(),
        // No password: an empty hash always fails to verify.
        password: "".to_string(),
        salt: "".to_string(),
        name: identity.name.clone().unwrap_or_default(),
        info: Map::new(),
    };
    if let Err(e) = model.user().add(&user).await {
        let err_str = e.to_string();
        error!("[{}] add user DB error: {}", fn_name, err_str.as_str());
        return Err(AddOidcUserError::Response(resp_temporary_unavailable(
            Some(err_str),
        )));
    }
    let item = UserIdentity {
        provider: provider.id().to_string(),
        subject: identity.subject.clone(),
        user_id: user_id.clone(),
        email: account.to_string(),
        created_at: now,
    };
    if let Err(err_str) = model
        .user_identity()
        .add(&item)
        .await
        .map_err(|e| e.to_string())
    {
        error!(
            "[{}] add user identity error: {}",
            fn_name,
            err_str.as_str()
        );
        // Remove the user so that the next login can create it again.
        if let Err(e) = model.user().del(user_id.as_str()).await {
            error!("[{}] delete user DB error: {}", fn_name, e);
        }
        return Err(AddOidcUserError::Response(resp_temporary_unavailable(
            Some(err_str),
        )));
    }
    Ok(user_id)
}

/// To render the sign-up page with the status code.
fn render_signup(
    fn_name: &str,
    tera: &Tera,
    state: &AppState,
    login_state: &str,
    status: StatusCode,
    page: &SignUpPage,
) -> Response {
    let mut context = Context::new();
    context.insert("scope_path", &state.scope_path);
    context.insert("state", login_state);
    context.insert("state_query", &state_query(login_state));
    context.insert("account", page.account);
    context.insert("name", page.name);
    if let Some(error) = page.error {
        context.insert("error", error);
    }
    if let Some(message) = page.message {
        context.insert("message", message);
    }
    match tera.render(TMPL_SIGNUP, &context) {
        Err(e) => {
            let err_str = e.to_string();
            error!(
                "[{}] render sign-up template error: {}",
                fn_name,
                err_str.as_str()
            );
            resp_temporary_unavailable(Some(err_str))
        }
        Ok(page) => (
            status,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            page,
        )
            .into_response(),
    }
}

/// Returns the query string `state=...` of the login state for page links.
fn state_query(login_state: &str) -> String {
    let state: String = form_urlencoded::byte_serialize(login_state.as_bytes()).collect();
    format!("state={}", state)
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
