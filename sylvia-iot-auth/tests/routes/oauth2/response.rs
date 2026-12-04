use serde::Deserialize;

#[derive(Deserialize)]
pub struct OAuth2Error {
    pub error: String,
    #[serde(rename = "error_description")]
    pub _error_description: Option<String>,
}

#[derive(Deserialize)]
pub struct PostAuthorizeLocation {
    pub code: String,
    pub state: Option<String>,
}

#[derive(Deserialize)]
pub struct AccessToken {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    pub expires_in: u64,
}

#[derive(Deserialize)]
pub struct ClientAccessToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
    pub expires_in: u64,
}
