use std::sync::Arc;

use oxide_auth::{
    frontends::simple::extensions::{AddonList, Pkce},
    primitives::scope::Scope,
};
use oxide_auth_async::{
    code_grant::{
        access_token::{Endpoint as AccessTokenEndpoint, Extension as AccessTokenExtension},
        authorization::{Endpoint as AuthorizationEndpoint, Extension as AuthorizationExtension},
        client_credentials::{
            Endpoint as ClientCredentialsEndpoint, Extension as ClientCredentialsExtension,
        },
        refresh::Endpoint as RefreshEndpoint,
        resource::Endpoint as ResourceEndpoint,
    },
    primitives::{Authorizer, Issuer, Registrar},
};

use super::primitive::{ClientCredentialsRegistrar, Primitive};
use crate::models::Model;

#[derive(Clone)]
pub struct Endpoint {
    primitive: Primitive,
    client_credentials_registrar: ClientCredentialsRegistrar,
    extensions: AddonList,
    scopes: Vec<Scope>,
}

impl Endpoint {
    pub fn new(model: Arc<dyn Model>, resource_scopes: Option<&str>) -> Self {
        let primitive = Primitive::new(model.clone());
        let mut extensions = AddonList::new();
        extensions.push_code(pkce());
        Endpoint {
            client_credentials_registrar: primitive.client_credentials_registrar(),
            primitive,
            extensions,
            scopes: match resource_scopes {
                None => vec![],
                Some(scopes) => vec![scopes.parse().unwrap()],
            },
        }
    }
}

/// The PKCE extension of the authorization code grant. All clients must use it with `S256`.
pub fn pkce() -> Pkce {
    Pkce::required()
}

impl AccessTokenEndpoint for Endpoint {
    fn registrar(&self) -> &(dyn Registrar + Sync) {
        &self.primitive
    }

    fn authorizer(&mut self) -> &mut (dyn Authorizer + Send) {
        &mut self.primitive
    }

    fn issuer(&mut self) -> &mut (dyn Issuer + Send) {
        &mut self.primitive
    }

    fn extension(&mut self) -> &mut (dyn AccessTokenExtension + Send) {
        &mut self.extensions
    }
}

impl AuthorizationEndpoint for Endpoint {
    fn registrar(&self) -> &(dyn Registrar + Sync) {
        &self.primitive
    }

    fn authorizer(&mut self) -> &mut (dyn Authorizer + Send) {
        &mut self.primitive
    }

    fn extension(&mut self) -> &mut (dyn AuthorizationExtension + Send) {
        &mut self.extensions
    }
}

impl ClientCredentialsEndpoint for Endpoint {
    fn registrar(&self) -> &(dyn Registrar + Sync) {
        &self.client_credentials_registrar
    }

    fn authorizer(&mut self) -> &mut (dyn Authorizer + Send) {
        &mut self.primitive
    }

    fn issuer(&mut self) -> &mut (dyn Issuer + Send) {
        &mut self.primitive
    }

    fn extension(&mut self) -> &mut (dyn ClientCredentialsExtension + Send) {
        &mut self.extensions
    }
}

impl RefreshEndpoint for Endpoint {
    fn registrar(&self) -> &(dyn Registrar + Sync) {
        &self.primitive
    }

    fn issuer(&mut self) -> &mut (dyn Issuer + Send) {
        &mut self.primitive
    }
}

impl ResourceEndpoint for Endpoint {
    fn scopes(&mut self) -> &[Scope] {
        self.scopes.as_slice()
    }

    fn issuer(&mut self) -> &mut (dyn Issuer + Send) {
        &mut self.primitive
    }
}
