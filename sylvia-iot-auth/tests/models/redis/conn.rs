use laboratory::{SpecContext, expect};

use sylvia_iot_auth::models::redis::{
    access_token, authorization_code,
    conn::{self, Options},
    refresh_token,
};

use super::{STATE, TestState, get_test_db_path};

/// Generate spec for models::conn::connect().
pub fn conn(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let result = runtime.block_on(async {
        conn::connect(&Options {
            url: get_test_db_path().to_string(),
        })
        .await
    });
    expect(result.is_ok()).to_equal(true)?;

    // The models and their initialization.
    let opts = Options {
        url: get_test_db_path().to_string(),
    };
    runtime.block_on(async {
        let conn = conn::connect(&opts).await.map_err(|e| e.to_string())?;
        access_token::Model::new(&opts)
            .await
            .map_err(|e| e.to_string())?;
        access_token::init(&conn).await.map_err(|e| e.to_string())?;
        authorization_code::Model::new(&opts)
            .await
            .map_err(|e| e.to_string())?;
        authorization_code::init(&conn)
            .await
            .map_err(|e| e.to_string())?;
        refresh_token::Model::new(&opts)
            .await
            .map_err(|e| e.to_string())?;
        refresh_token::init(&conn).await.map_err(|e| e.to_string())
    })
}
