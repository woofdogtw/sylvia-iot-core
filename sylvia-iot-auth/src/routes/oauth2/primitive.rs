use std::{borrow::Cow, sync::Arc};

use async_trait::async_trait;
use jiff::{SignedDuration, Timestamp};
use oxide_auth::primitives::{
    grant::{Extensions, Grant, Value},
    issuer::{IssuedToken, RefreshedToken, TokenType},
    registrar::{BoundClient, ClientUrl, ExactUrl, PreGrant, RegisteredUrl, RegistrarError},
    scope::Scope,
};
use oxide_auth_async::primitives::{Authorizer, Issuer, Registrar};
use tracing::error;

use sylvia_iot_corelib::strings;

use super::endpoint;
use crate::{
    libs::client as libs_client,
    models::{
        Model,
        access_token::{self, AccessToken, QueryCond as AccessTokenQuery},
        authorization_code::{self, AuthorizationCode, QueryCond as AuthorizationCodeQuery},
        client::QueryCond,
        refresh_token::{self, QueryCond as RefreshTokenQuery, RefreshToken},
        user::QueryCond as UserQueryCond,
    },
};

#[derive(Clone)]
pub struct Primitive {
    model: Arc<dyn Model>,
}

/// The registrar of the client credentials grant. It uses all scopes of the client when the request
/// has no scope.
#[derive(Clone)]
pub struct ClientCredentialsRegistrar {
    primitive: Primitive,
}

/// The length of authorization codes and tokens.
pub(crate) const SECRET_LEN: usize = 64;

impl Primitive {
    pub fn new(model: Arc<dyn Model>) -> Self {
        Primitive {
            model: model.clone(),
        }
    }

    /// To create the registrar of the client credentials grant.
    pub fn client_credentials_registrar(&self) -> ClientCredentialsRegistrar {
        ClientCredentialsRegistrar {
            primitive: self.clone(),
        }
    }

    /// To negotiate the scope. Use all scopes of the client for an empty scope if `default_all` is
    /// `true`.
    async fn negotiate_scope<'a>(
        &self,
        bound: BoundClient<'a>,
        scope: Option<Scope>,
        default_all: bool,
    ) -> Result<PreGrant, RegistrarError> {
        const FN_NAME: &'static str = "negotiate";

        let cond = QueryCond {
            client_id: Some(&bound.client_id),
            ..Default::default()
        };
        let client = match self.model.client().get(&cond).await {
            Err(e) => {
                return {
                    error!("[{}] get client error: {}", FN_NAME, e);
                    Err(RegistrarError::PrimitiveError)
                };
            }
            Ok(client) => match client {
                None => return Err(RegistrarError::Unspecified),
                Some(client) => client,
            },
        };

        if client.scopes.len() > 0 {
            match scope {
                None if default_all => (),
                None => return Err(RegistrarError::Unspecified),
                Some(scope) => {
                    let client_scopes = match client.scopes.join(" ").parse::<Scope>() {
                        Err(e) => {
                            error!("[{}] parse client scope error: {}", FN_NAME, e);
                            return Err(RegistrarError::PrimitiveError);
                        }
                        Ok(scopes) => scopes,
                    };
                    if !scope.allow_access(&client_scopes) {
                        return Err(RegistrarError::Unspecified);
                    }
                }
            }
        }

        Ok(PreGrant {
            client_id: bound.client_id.into_owned(),
            redirect_uri: bound.redirect_uri.into_owned(),
            scope: match client.scopes.join(" ").parse() {
                Err(e) => {
                    error!("[{}] parse client scope error: {}", FN_NAME, e);
                    // The client credentials grant responds `invalid_client` for this client.
                    return Err(match default_all {
                        false => RegistrarError::PrimitiveError,
                        true => RegistrarError::Unspecified,
                    });
                }
                Ok(scopes) => scopes,
            },
        })
    }
}

#[async_trait]
impl Authorizer for Primitive {
    async fn authorize(&mut self, mut grant: Grant) -> Result<String, ()> {
        const FN_NAME: &'static str = "authorize";

        let pkce = grant
            .extensions
            .remove(&endpoint::pkce())
            .and_then(|value| value.into_private_value().ok().flatten());
        let scope = grant.scope.to_string();
        let code = AuthorizationCode {
            code: strings::randomstring(SECRET_LEN),
            expires_at: Timestamp::now() + SignedDuration::from_secs(authorization_code::EXPIRES),
            redirect_uri: grant.redirect_uri.to_string(),
            scope: match scope.len() {
                0 => None,
                _ => Some(scope),
            },
            client_id: grant.client_id,
            user_id: grant.owner_id,
            pkce,
        };

        match self.model.authorization_code().add(&code).await {
            Err(e) => {
                error!("[{}] add authorization code error: {}", FN_NAME, e);
                Err(())
            }
            Ok(()) => Ok(code.code),
        }
    }

    async fn extract(&mut self, code: &str) -> Result<Option<Grant>, ()> {
        const FN_NAME: &'static str = "extract";

        let auth_code = match self.model.authorization_code().get(code).await {
            Err(_) => return Err(()),
            Ok(code) => match code {
                None => return Ok(None),
                Some(code) => code,
            },
        };
        {
            let query = AuthorizationCodeQuery {
                code: Some(code),
                ..Default::default()
            };
            if let Err(e) = self.model.authorization_code().del(&query).await {
                error!("[{}] delete authorization code error: {}", FN_NAME, e);
                return Err(());
            }
        }
        if auth_code.expires_at < Timestamp::now() {
            return Ok(None);
        }

        let mut extensions = Extensions::new();
        if let Some(pkce) = auth_code.pkce {
            extensions.set(&endpoint::pkce(), Value::private(Some(pkce)));
        }
        Ok(Some(Grant {
            owner_id: auth_code.user_id,
            client_id: auth_code.client_id,
            scope: match auth_code.scope {
                None => "".parse().unwrap(),
                Some(scope) => match scope.as_str().parse() {
                    Err(e) => {
                        error!("[{}] parse authorization code scope error: {}", FN_NAME, e);
                        return Err(());
                    }
                    Ok(scope) => scope,
                },
            },
            redirect_uri: match auth_code.redirect_uri.parse() {
                Err(e) => {
                    error!(
                        "[{}] parse authorization code redirect_uri error: {}",
                        FN_NAME, e
                    );
                    return Err(());
                }
                Ok(uri) => uri,
            },
            until: to_chrono(&auth_code.expires_at),
            extensions,
        }))
    }
}

#[async_trait]
impl Issuer for Primitive {
    async fn issue(&mut self, grant: Grant) -> Result<IssuedToken, ()> {
        const FN_NAME: &'static str = "issue";

        let now = Timestamp::now();
        let refresh_token = strings::randomstring(SECRET_LEN);
        let access = AccessToken {
            access_token: strings::randomstring(SECRET_LEN),
            refresh_token: Some(refresh_token.clone()),
            expires_at: now + SignedDuration::from_secs(access_token::EXPIRES),
            scope: Some(grant.scope.to_string()),
            client_id: grant.client_id.clone(),
            redirect_uri: grant.redirect_uri.to_string(),
            user_id: grant.owner_id.clone(),
        };
        let refresh = RefreshToken {
            refresh_token,
            expires_at: now + SignedDuration::from_secs(refresh_token::EXPIRES),
            scope: Some(grant.scope.to_string()),
            client_id: grant.client_id,
            redirect_uri: grant.redirect_uri.to_string(),
            user_id: grant.owner_id,
        };

        if let Err(e) = self.model.access_token().add(&access).await {
            error!("[{}] add access token error: {}", FN_NAME, e);
            return Err(());
        }
        if let Err(e) = self.model.refresh_token().add(&refresh).await {
            error!("[{}] add refresh token error: {}", FN_NAME, e);
            return Err(());
        }
        Ok(IssuedToken {
            token: access.access_token,
            refresh: Some(refresh.refresh_token),
            until: to_chrono(&access.expires_at),
            token_type: TokenType::Bearer,
        })
    }

    async fn refresh(&mut self, token: &str, grant: Grant) -> Result<RefreshedToken, ()> {
        const FN_NAME: &'static str = "refresh";

        let query = AccessTokenQuery {
            refresh_token: Some(token),
            ..Default::default()
        };
        if let Err(e) = self.model.access_token().del(&query).await {
            error!("[{}] delete access token error: {}", FN_NAME, e);
            return Err(());
        }
        let query = RefreshTokenQuery {
            refresh_token: Some(token),
            ..Default::default()
        };
        if let Err(e) = self.model.refresh_token().del(&query).await {
            error!("[{}] delete refresh token error: {}", FN_NAME, e);
            return Err(());
        }

        match self.issue(grant).await {
            Err(_) => Err(()),
            Ok(token) => Ok(RefreshedToken {
                token: token.token,
                refresh: token.refresh,
                until: token.until,
                token_type: token.token_type,
            }),
        }
    }

    async fn recover_token(&mut self, token: &str) -> Result<Option<Grant>, ()> {
        const FN_NAME: &'static str = "recover_token";

        let access = match self.model.access_token().get(token).await {
            Err(e) => {
                error!("[{}] get access token error: {}", FN_NAME, e);
                return Err(());
            }
            Ok(token) => match token {
                None => return Ok(None),
                Some(token) => token,
            },
        };
        if access.expires_at < Timestamp::now() {
            return Ok(None);
        }

        Ok(Some(Grant {
            owner_id: access.user_id,
            client_id: access.client_id,
            scope: match access.scope {
                None => "".parse().unwrap(),
                Some(scope) => match scope.as_str().parse() {
                    Err(e) => {
                        error!("[{}] parse access token scope error: {}", FN_NAME, e);
                        return Err(());
                    }
                    Ok(scope) => scope,
                },
            },
            redirect_uri: match access.redirect_uri.parse() {
                Err(e) => {
                    error!("[{}] parse access token redirect_uri error: {}", FN_NAME, e);
                    return Err(());
                }
                Ok(uri) => uri,
            },
            until: to_chrono(&access.expires_at),
            extensions: Extensions::new(),
        }))
    }

    async fn recover_refresh(&mut self, token: &str) -> Result<Option<Grant>, ()> {
        const FN_NAME: &'static str = "recover_refresh";

        let refresh = match self.model.refresh_token().get(token).await {
            Err(e) => {
                error!("[{}] get refresh token error: {}", FN_NAME, e);
                return Err(());
            }
            Ok(token) => match token {
                None => return Ok(None),
                Some(token) => token,
            },
        };
        if refresh.expires_at < Timestamp::now() {
            return Ok(None);
        }
        // Inactive users cannot refresh tokens.
        let cond = UserQueryCond {
            user_id: Some(refresh.user_id.as_str()),
            account: None,
        };
        match self.model.user().get(&cond).await {
            Err(e) => {
                error!("[{}] get user error: {}", FN_NAME, e);
                return Err(());
            }
            Ok(user) => match user {
                None => return Ok(None),
                Some(user) => {
                    if !user.is_active() {
                        return Ok(None);
                    }
                }
            },
        }

        Ok(Some(Grant {
            owner_id: refresh.user_id,
            client_id: refresh.client_id,
            scope: match refresh.scope {
                None => "".parse().unwrap(),
                Some(scope) => match scope.as_str().parse() {
                    Err(e) => {
                        error!("[{}] parse access token scope error: {}", FN_NAME, e);
                        return Err(());
                    }
                    Ok(scope) => scope,
                },
            },
            redirect_uri: match refresh.redirect_uri.parse() {
                Err(e) => {
                    error!("[{}] parse access token redirect_uri error: {}", FN_NAME, e);
                    return Err(());
                }
                Ok(uri) => uri,
            },
            until: to_chrono(&refresh.expires_at),
            extensions: Extensions::new(),
        }))
    }
}

#[async_trait]
impl Registrar for Primitive {
    async fn bound_redirect<'a>(
        &self,
        bound: ClientUrl<'a>,
    ) -> Result<BoundClient<'a>, RegistrarError> {
        const FN_NAME: &'static str = "bound_redirect";

        let cond = QueryCond {
            client_id: Some(&bound.client_id),
            ..Default::default()
        };
        let redirect_uris = match self.model.client().get(&cond).await {
            Err(e) => {
                error!("[{}] get client error: {}", FN_NAME, e);
                return Err(RegistrarError::PrimitiveError);
            }
            Ok(client) => match client {
                None => return Err(RegistrarError::Unspecified),
                Some(client) => client.redirect_uris,
            },
        };

        let redirect_uri = match bound.redirect_uri {
            None => match redirect_uris.len() {
                0 => return Err(RegistrarError::Unspecified),
                _ => redirect_uris.get(0).unwrap(),
            },
            Some(url) => match redirect_uris
                .iter()
                .find(|uri| uri.as_str() == url.as_str())
            {
                None => return Err(RegistrarError::Unspecified),
                Some(uri) => uri,
            },
        };
        let redirect_uri = match ExactUrl::new(redirect_uri.clone()) {
            Err(_) => return Err(RegistrarError::Unspecified),
            Ok(url) => url,
        };

        Ok(BoundClient {
            client_id: bound.client_id,
            redirect_uri: Cow::Owned(RegisteredUrl::Exact(redirect_uri)),
        })
    }

    async fn negotiate<'a>(
        &self,
        bound: BoundClient<'a>,
        scope: Option<Scope>,
    ) -> Result<PreGrant, RegistrarError> {
        self.negotiate_scope(bound, scope, false).await
    }

    async fn check(
        &self,
        client_id: &str,
        passphrase: Option<&[u8]>,
    ) -> Result<(), RegistrarError> {
        const FN_NAME: &'static str = "check";

        let cond = QueryCond {
            client_id: Some(client_id),
            ..Default::default()
        };
        let client = match self.model.client().get(&cond).await {
            Err(e) => {
                error!("[{}] get client error: {}", FN_NAME, e);
                return Err(RegistrarError::PrimitiveError);
            }
            Ok(client) => match client {
                None => return Err(RegistrarError::Unspecified),
                Some(client) => client,
            },
        };

        match (passphrase, client.client_secret.as_ref()) {
            (None, None) => Ok(()),
            (Some(passphrase), Some(client_secret)) => {
                let passphrase = match std::str::from_utf8(passphrase) {
                    Err(_) => return Err(RegistrarError::Unspecified),
                    Ok(passphrase) => passphrase,
                };
                if !strings::secret_verify(passphrase, client_secret.as_str()) {
                    return Err(RegistrarError::Unspecified);
                }
                if strings::secret_need_rehash(client_secret.as_str()) {
                    if let Err(e) = libs_client::rehash_secret(
                        &self.model,
                        client.user_id.as_str(),
                        client_id,
                        passphrase,
                    )
                    .await
                    {
                        error!("[{}] {}", FN_NAME, e);
                    }
                }
                Ok(())
            }
            _ => Err(RegistrarError::Unspecified),
        }
    }
}

#[async_trait]
impl Registrar for ClientCredentialsRegistrar {
    async fn bound_redirect<'a>(
        &self,
        bound: ClientUrl<'a>,
    ) -> Result<BoundClient<'a>, RegistrarError> {
        self.primitive.bound_redirect(bound).await
    }

    async fn negotiate<'a>(
        &self,
        bound: BoundClient<'a>,
        scope: Option<Scope>,
    ) -> Result<PreGrant, RegistrarError> {
        self.primitive.negotiate_scope(bound, scope, true).await
    }

    async fn check(
        &self,
        client_id: &str,
        passphrase: Option<&[u8]>,
    ) -> Result<(), RegistrarError> {
        self.primitive.check(client_id, passphrase).await
    }
}

/// To convert the time to chrono's time for oxide-auth, which uses chrono in its interfaces.
pub(crate) fn to_chrono(time: &Timestamp) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp_millis(time.as_millisecond()).unwrap_or_default()
}
