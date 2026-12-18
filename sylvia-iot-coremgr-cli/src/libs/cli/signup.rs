use std::error::Error as StdError;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use clap::{Arg, ArgMatches, Command};
use reqwest::{ClientBuilder, Method, StatusCode, header, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json;
use sha2::{Digest, Sha256};

use sylvia_iot_corelib::{constants::ContentType, err::ErrResp, strings};

use super::{Config, login};

#[derive(Serialize)]
struct PostSignUpRequest<'a> {
    account: &'a str,
    password: &'a str,
    confirm: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    state: &'a str,
}

#[derive(Deserialize, Serialize)]
struct PostSignUpResponse {
    data: PostSignUpResponseData,
}

#[derive(Deserialize, Serialize)]
struct PostSignUpResponseData {
    #[serde(rename = "userId")]
    user_id: String,
    verified: bool,
}

#[derive(Deserialize)]
struct ErrorResponse {
    error: String,
    error_description: Option<String>,
}

/// The length of the PKCE code verifier.
const CODE_VERIFIER_LEN: usize = 43;

pub fn reg_args(cmd: Command) -> Command {
    cmd.about("Sign up an account")
        .arg(
            Arg::new("account")
                .short('a')
                .long("account")
                .help("Account name")
                .num_args(1)
                .required(true),
        )
        .arg(
            Arg::new("password")
                .short('p')
                .long("password")
                .help("Password. Input interactively twice without echo if not specified")
                .num_args(1),
        )
        .arg(
            Arg::new("name")
                .short('n')
                .long("name")
                .help("Display name")
                .num_args(1),
        )
}

pub async fn run(conf: &Config, args: &ArgMatches) -> Result<Option<()>, Box<dyn StdError>> {
    // Prompt for the password to avoid leaving it in the shell history and process list.
    let (password, confirm) = match args.get_one::<String>("password") {
        None => (
            rpassword::prompt_password("Password: ")?,
            rpassword::prompt_password("Confirm password: ")?,
        ),
        Some(password) => (password.clone(), password.clone()),
    };
    let body = PostSignUpRequest {
        account: args.get_one::<String>("account").unwrap().as_str(),
        password: password.as_str(),
        confirm: confirm.as_str(),
        name: args.get_one::<String>("name").map(|v| v.as_str()),
        state: "",
    };
    let data = signup(body, conf).await?;
    println!("{}", serde_json::to_string_pretty(&data)?);
    Ok(Some(()))
}

/// Signs up an account and returns the user ID and whether the user is verified.
async fn signup(
    mut body: PostSignUpRequest<'_>,
    config: &Config,
) -> Result<PostSignUpResponseData, ErrResp> {
    let client = match ClientBuilder::new().redirect(Policy::none()).build() {
        Err(e) => {
            let msg = format!("[auth] create client error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(client) => client,
    };
    let code_verifier = strings::randomstring(CODE_VERIFIER_LEN);
    let code_challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
    let state = login::get_login_state(&client, config, code_challenge.as_str()).await?;
    body.state = state.as_str();

    let uri = format!("{}/oauth2/signup", config.auth);
    let req = match client
        .request(Method::POST, uri.as_str())
        .header(header::ACCEPT, ContentType::JSON)
        .form(&body)
        .build()
    {
        Err(e) => {
            let msg = format!("[signup] create request error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(req) => req,
    };
    let resp = match client.execute(req).await {
        Err(e) => {
            let msg = format!("[signup] execute request error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(resp) => resp,
    };
    let status_code = resp.status();
    let body = match resp.bytes().await {
        Err(e) => format!("(wrong body: {})", e),
        Ok(bytes) => match String::from_utf8(bytes.to_vec()) {
            Err(e) => format!("(body not UTF-8: {})", e),
            Ok(body) => body,
        },
    };
    if status_code != StatusCode::OK {
        let msg = match serde_json::from_str::<ErrorResponse>(body.as_str()) {
            Err(_) => format!(
                "[signup] unexpected status: {}, body: {}",
                status_code, body
            ),
            Ok(err) => format!(
                "[signup] {}: {} {}",
                status_code,
                err.error,
                err.error_description.unwrap_or_default()
            ),
        };
        return Err(ErrResp::ErrIntMsg(Some(msg)));
    }
    match serde_json::from_str::<PostSignUpResponse>(body.as_str()) {
        Err(e) => {
            let msg = format!("[signup] unexpected response: {}, body: {}", e, body);
            Err(ErrResp::ErrIntMsg(Some(msg)))
        }
        Ok(resp) => Ok(resp.data),
    }
}
