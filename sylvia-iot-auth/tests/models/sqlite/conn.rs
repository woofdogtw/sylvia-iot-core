use std::error::Error as StdError;

use async_trait::async_trait;
use laboratory::{SpecContext, expect};

use sylvia_iot_auth::models::{
    self, ConnOptions, Model, SqliteModel, SqliteOptions, access_token, authorization_code, client,
    login_session, refresh_token, sqlite_conn, user, user_identity,
};

use super::{
    super::common::{oidc_state as oidc_state_test, user_identity as user_identity_test},
    STATE, TestState,
};

/// The model that only implements required methods.
struct RequiredModel(SqliteModel);

/// Generate spec for models::conn::connect().
pub fn conn(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let result = runtime.block_on(async {
        let mut path = std::env::temp_dir();
        path.push(crate::TEST_SQLITE_PATH);
        sqlite_conn::connect(&SqliteOptions {
            path: path.to_str().unwrap().to_string(),
        })
        .await
    });
    expect(result.is_ok()).to_equal(true)?;
    runtime.block_on(async { result.unwrap().close().await });
    Ok(())
}

/// Generate spec for models::new().
pub fn models_new(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let model = match runtime.block_on(async {
        let mut path = std::env::temp_dir();
        path.push(crate::TEST_SQLITE_PATH);
        models::new(&ConnOptions::Sqlite(SqliteOptions {
            path: path.to_str().unwrap().to_string(),
        }))
        .await
    }) {
        Err(e) => return Err(format!("new model error: {}", e)),
        Ok(model) => model,
    };
    match runtime.block_on(async { model.close().await }) {
        Err(e) => return Err(format!("close model error: {}", e)),
        Ok(_) => return Ok(()),
    }
}

/// Test default methods of models without OpenID Connect support.
pub fn models_default(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let model = match runtime.block_on(async {
        let mut path = std::env::temp_dir();
        path.push(crate::TEST_SQLITE_PATH);
        SqliteModel::new(&SqliteOptions {
            path: path.to_str().unwrap().to_string(),
        })
        .await
    }) {
        Err(e) => return Err(format!("new model error: {}", e)),
        Ok(model) => RequiredModel(model),
    };
    let result = runtime.block_on(async {
        let oidc_state = model.oidc_state();
        let user_identity = model.user_identity();
        let item = oidc_state_test::new_item("state_id");
        let identity = user_identity_test::new_item("google", "subject", "user_id");
        let cond = user_identity::QueryCond::default();
        Ok::<_, Box<dyn StdError>>((
            oidc_state.init().await.is_ok(),
            oidc_state.get("state_id").await?.is_none(),
            oidc_state.add(&item).await.is_err(),
            oidc_state.del("state_id").await.is_ok(),
            user_identity.init().await.is_ok(),
            user_identity.list(&cond).await?.is_empty(),
            user_identity.get("google", "subject").await?.is_none(),
            user_identity.add(&identity).await.is_err(),
            user_identity.del(&cond).await.is_ok(),
        ))
    });
    let _ = runtime.block_on(async { model.close().await });
    match result {
        Err(e) => Err(format!("default model error: {}", e)),
        Ok(result) => {
            expect(result).to_equal((true, true, true, true, true, true, true, true, true))
        }
    }
}

#[async_trait]
impl Model for RequiredModel {
    async fn close(&self) -> Result<(), Box<dyn StdError>> {
        self.0.close().await
    }

    fn user(&self) -> &dyn user::UserModel {
        self.0.user()
    }

    fn client(&self) -> &dyn client::ClientModel {
        self.0.client()
    }

    fn login_session(&self) -> &dyn login_session::LoginSessionModel {
        self.0.login_session()
    }

    fn authorization_code(&self) -> &dyn authorization_code::AuthorizationCodeModel {
        self.0.authorization_code()
    }

    fn access_token(&self) -> &dyn access_token::AccessTokenModel {
        self.0.access_token()
    }

    fn refresh_token(&self) -> &dyn refresh_token::RefreshTokenModel {
        self.0.refresh_token()
    }
}
