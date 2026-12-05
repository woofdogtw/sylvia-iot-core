use std::{error::Error as StdError, fs};

use clap::{Arg, ArgMatches, Command, builder::RangedU64ValueParser};
use reqwest::{Client, Method, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use serde_urlencoded;

use sylvia_iot_corelib::err::ErrResp;

use super::{API_RETRY, Config, config, get_csv_filename, refresh, validate_json};

#[derive(Serialize)]
struct PostReq<'a> {
    data: PostReqData<'a>,
}

#[derive(Serialize)]
struct PostReqData<'a> {
    code: &'a str,
    #[serde(rename = "ownerId", skip_serializing_if = "Option::is_none")]
    owner_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    info: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct PostRes {
    data: PostResData,
}

#[derive(Deserialize, Serialize)]
struct PostResData {
    #[serde(rename = "unitId")]
    unit_id: String,
}

#[derive(Serialize)]
struct GetCountReq<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    member: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contains: Option<&'a str>,
}

#[derive(Deserialize)]
struct GetCountRes {
    data: GetCountResData,
}

#[derive(Deserialize, Serialize)]
struct GetCountResData {
    count: usize,
}

#[derive(Serialize)]
struct GetListReq<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    member: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contains: Option<&'a str>,
}

#[derive(Deserialize)]
struct GetListRes {
    data: Vec<GetResData>,
}

#[derive(Deserialize)]
struct GetRes {
    data: GetResData,
}

#[derive(Serialize)]
struct PatchReq<'a> {
    data: PatchReqData<'a>,
}

#[derive(Serialize)]
struct PatchReqData<'a> {
    #[serde(rename = "ownerId", skip_serializing_if = "Option::is_none")]
    owner_id: Option<&'a str>,
    #[serde(rename = "memberIds", skip_serializing_if = "Option::is_none")]
    member_ids: Option<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    info: Option<Map<String, Value>>,
}

#[derive(Deserialize, Serialize)]
struct GetResData {
    #[serde(rename = "unitId")]
    unit_id: String,
    code: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "modifiedAt")]
    modified_at: String,
    #[serde(rename = "ownerId")]
    owner_id: String,
    #[serde(rename = "memberIds")]
    member_ids: Vec<String>,
    name: String,
    info: Map<String, Value>,
    /// Only for getting one unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    members: Option<Vec<GetResMember>>,
}

#[derive(Deserialize, Serialize)]
struct GetResMember {
    #[serde(rename = "userId")]
    user_id: String,
    account: Option<String>,
    name: Option<String>,
}

#[derive(Serialize)]
struct PostInviteReq {
    data: PostInviteReqData,
}

#[derive(Serialize)]
struct PostInviteReqData {
    #[serde(rename = "expiresIn", skip_serializing_if = "Option::is_none")]
    expires_in: Option<u64>,
    #[serde(rename = "maxUses", skip_serializing_if = "Option::is_none")]
    max_uses: Option<u64>,
}

#[derive(Deserialize)]
struct PostInviteRes {
    data: PostInviteResData,
}

#[derive(Deserialize, Serialize)]
struct PostInviteResData {
    #[serde(rename = "inviteId")]
    invite_id: String,
    code: String,
    #[serde(rename = "expiredAt")]
    expired_at: String,
}

#[derive(Deserialize)]
struct GetInviteListRes {
    data: Vec<GetInviteResData>,
}

#[derive(Deserialize, Serialize)]
struct GetInviteResData {
    #[serde(rename = "inviteId")]
    invite_id: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "expiredAt")]
    expired_at: String,
    #[serde(rename = "createdBy")]
    created_by: String,
    #[serde(rename = "maxUses")]
    max_uses: u64,
    #[serde(rename = "remainingUses")]
    remaining_uses: u64,
}

#[derive(Serialize)]
struct PostJoinReq<'a> {
    data: PostJoinReqData<'a>,
}

#[derive(Serialize)]
struct PostJoinReqData<'a> {
    code: &'a str,
}

#[derive(Deserialize)]
struct PostJoinRes {
    data: PostResData,
}

pub fn reg_args(cmd: Command) -> Command {
    cmd.about("Unit management")
        .subcommand(
            Command::new("add")
                .about("Add unit")
                .arg(
                    Arg::new("code")
                        .short('c')
                        .long("code")
                        .help("Unit code")
                        .num_args(1)
                        .required(true),
                )
                .arg(
                    Arg::new("ownerid")
                        .short('o')
                        .long("ownerid")
                        .help("Owner ID (only available for administrators and managers)")
                        .num_args(1),
                )
                .arg(
                    Arg::new("name")
                        .short('n')
                        .long("name")
                        .help("Display name")
                        .num_args(1),
                )
                .arg(
                    Arg::new("info")
                        .short('i')
                        .long("info")
                        .help("Information in JSON object format")
                        .num_args(1)
                        .value_parser(validate_json),
                ),
        )
        .subcommand(
            Command::new("count")
                .about("Get unit count")
                .arg(
                    Arg::new("ownerid")
                        .long("ownerid")
                        .help("The specified owner ID (only available for administrators and managers)")
                        .num_args(1),
                )
                .arg(
                    Arg::new("memberid")
                        .long("memberid")
                        .help("The specified member ID (only available for administrators and managers)")
                        .num_args(1),
                )
                .arg(
                    Arg::new("contains")
                        .long("contains")
                        .help("The partial word of unit code (case insensitive)")
                        .num_args(1),
                ),
        )
        .subcommand(
            Command::new("list")
                .about("Get unit list")
                .arg(
                    Arg::new("offset")
                        .short('o')
                        .long("offset")
                        .help("Item offset")
                        .num_args(1)
                        .value_parser(RangedU64ValueParser::<u64>::new().range(0..)),
                )
                .arg(
                    Arg::new("limit")
                        .short('l')
                        .long("limit")
                        .help("Items of a page")
                        .num_args(1)
                        .value_parser(RangedU64ValueParser::<u64>::new().range(0..)),
                )
                .arg(
                    Arg::new("sort")
                        .short('s')
                        .long("sort")
                        .help("Sort conditions")
                        .num_args(1..)
                        .value_parser([
                            "code:asc",
                            "code:desc",
                            "created:asc",
                            "created:desc",
                            "modified:asc",
                            "modified:desc",
                            "name:asc",
                            "name:desc",
                        ]),
                )
                .arg(
                    Arg::new("format")
                        .long("format")
                        .help("List format (default is array in `data` field)")
                        .num_args(1)
                        .value_parser(["array", "csv"]),
                )
                .arg(
                    Arg::new("ownerid")
                        .long("ownerid")
                        .help("The specified owner ID (only available for administrators and managers)")
                        .num_args(1),
                )
                .arg(
                    Arg::new("memberid")
                        .long("memberid")
                        .help("The specified member ID (only available for administrators and managers)")
                        .num_args(1),
                )
                .arg(
                    Arg::new("contains")
                        .long("contains")
                        .help("The partial word of unit code (case insensitive)")
                        .num_args(1),
                ),
        )
        .subcommand(
            Command::new("get")
                .about("Get unit detail information")
                .arg(
                    Arg::new("unitid")
                        .short('i')
                        .long("unitid")
                        .help("Unit ID (only useful for administrators and managers)")
                        .num_args(1)
                        .required(true),
                ),
        )
        .subcommand(
            Command::new("update")
                .about("Update unit information (only useful for administrators, managers and owner)")
                .arg(
                    Arg::new("unitid")
                        .short('i')
                        .long("unitid")
                        .help("Unit ID")
                        .num_args(1)
                        .required(true),
                )
                .arg(
                    Arg::new("ownerid")
                        .short('o')
                        .long("ownerid")
                        .help("Owner ID (only available for administrators and managers)")
                        .num_args(1),
                )
                .arg(
                    Arg::new("memberids")
                        .short('m')
                        .long("memberids")
                        .help("Member IDs (only available for administrators and managers)")
                        .num_args(0..),
                )
                .arg(
                    Arg::new("name")
                        .short('n')
                        .long("name")
                        .help("Display name")
                        .num_args(1),
                )
                .arg(
                    Arg::new("info")
                        .long("info")
                        .help("Information in JSON object format")
                        .num_args(1)
                        .value_parser(validate_json),
                ),
        )
        .subcommand(
            Command::new("delete")
                .about("Delete a unit (only useful for administrators, managers and owner)")
                .arg(
                    Arg::new("unitid")
                        .short('i')
                        .long("unitid")
                        .help("Unit ID")
                        .num_args(1)
                        .required(true),
                ),
        )
        .subcommand(
            Command::new("invite")
                .about("Invitation management (only useful for administrators, managers and owner)")
                .subcommand_required(true)
                .subcommand(
                    Command::new("add")
                        .about("Add an invitation. The code is only shown here")
                        .arg(unit_id_arg())
                        .arg(
                            Arg::new("expiresin")
                                .short('e')
                                .long("expiresin")
                                .help("Seconds until the invitation expires (default 7 days)")
                                .num_args(1)
                                .value_parser(RangedU64ValueParser::<u64>::new().range(1..)),
                        )
                        .arg(
                            Arg::new("maxuses")
                                .short('m')
                                .long("maxuses")
                                .help("Users who can join with the invitation (default 1)")
                                .num_args(1)
                                .value_parser(RangedU64ValueParser::<u64>::new().range(1..)),
                        ),
                )
                .subcommand(
                    Command::new("list")
                        .about("Get invitation list")
                        .arg(unit_id_arg()),
                )
                .subcommand(
                    Command::new("delete")
                        .about("Delete an invitation")
                        .arg(unit_id_arg())
                        .arg(
                            Arg::new("inviteid")
                                .short('v')
                                .long("inviteid")
                                .help("Invitation ID")
                                .num_args(1)
                                .required(true),
                        ),
                ),
        )
        .subcommand(
            Command::new("join")
                .about("Join a unit with an invitation code")
                .arg(
                    Arg::new("code")
                        .short('c')
                        .long("code")
                        .help("Invitation code")
                        .num_args(1)
                        .required(true),
                ),
        )
        .subcommand(
            Command::new("member")
                .about("Member management")
                .subcommand_required(true)
                .subcommand(
                    Command::new("delete")
                        .about("Remove a member, or leave the unit with your own user ID")
                        .arg(unit_id_arg())
                        .arg(user_id_arg()),
                )
                .subcommand(
                    Command::new("delete-all")
                        .about("Remove the user from all units (administrators and managers only)")
                        .arg(user_id_arg()),
                ),
        )
}

pub async fn run(conf: &Config, args: &ArgMatches) -> Result<Option<()>, Box<dyn StdError>> {
    match args.subcommand() {
        Some(("add", args)) => {
            let data = add(conf, args).await?;
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(Some(()))
        }
        Some(("count", args)) => {
            let data = count(conf, args).await?;
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(Some(()))
        }
        Some(("list", args)) => {
            let data = list(conf, args).await?;
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(Some(()))
        }
        Some(("get", args)) => {
            let data = get(conf, args).await?;
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(Some(()))
        }
        Some(("update", args)) => {
            update(conf, args).await?;
            Ok(Some(()))
        }
        Some(("delete", args)) => {
            delete(conf, args).await?;
            Ok(Some(()))
        }
        Some(("invite", args)) => match args.subcommand() {
            Some(("add", args)) => {
                let data = invite_add(conf, args).await?;
                println!("{}", serde_json::to_string_pretty(&data)?);
                Ok(Some(()))
            }
            Some(("list", args)) => {
                let data = invite_list(conf, args).await?;
                println!("{}", serde_json::to_string_pretty(&data)?);
                Ok(Some(()))
            }
            Some(("delete", args)) => {
                invite_delete(conf, args).await?;
                Ok(Some(()))
            }
            _ => Ok(None),
        },
        Some(("join", args)) => {
            let data = join(conf, args).await?;
            println!("{}", serde_json::to_string_pretty(&data)?);
            Ok(Some(()))
        }
        Some(("member", args)) => match args.subcommand() {
            Some(("delete", args)) => {
                member_delete(conf, args).await?;
                Ok(Some(()))
            }
            Some(("delete-all", args)) => {
                member_delete_all(conf, args).await?;
                Ok(Some(()))
            }
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

async fn add(config: &Config, args: &ArgMatches) -> Result<PostResData, ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };

    let body = PostReq {
        data: PostReqData {
            code: args.get_one::<String>("code").unwrap().as_str(),
            owner_id: match args.get_one::<String>("ownerid") {
                None => None,
                Some(v) => Some(v.as_str()),
            },
            name: match args.get_one::<String>("name") {
                None => None,
                Some(v) => Some(v.as_str()),
            },
            info: match args.get_one::<String>("info") {
                None => None,
                Some(v) => Some(serde_json::from_str::<Map<String, Value>>(v.as_str()).unwrap()),
            },
        },
    };
    let client = Client::new();
    let uri = format!("{}/api/v1/unit", config.coremgr);
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let req = match client
            .request(Method::POST, uri.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .json(&body)
            .build()
        {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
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
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        match serde_json::from_str::<PostRes>(body.as_str()) {
            Err(e) => {
                let msg = format!("[API] unexpected token error: {}, body: {}", e, body);
                return Err(ErrResp::ErrIntMsg(Some(msg)));
            }
            Ok(res) => return Ok(res.data),
        }
    }
}

async fn count(config: &Config, args: &ArgMatches) -> Result<GetCountResData, ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };

    let query = GetCountReq {
        owner: match args.get_one::<String>("ownerid") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
        member: match args.get_one::<String>("memberid") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
        contains: match args.get_one::<String>("contains") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
    };
    let client = Client::new();
    let uri = match serde_urlencoded::to_string(&query) {
        Err(e) => {
            let msg = format!("[query] cannot encode query string: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(query) => format!("{}/api/v1/unit/count?{}", config.coremgr, query),
    };
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let req = match client
            .request(Method::GET, uri.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .build()
        {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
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
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        match serde_json::from_str::<GetCountRes>(body.as_str()) {
            Err(e) => {
                let msg = format!("[API] unexpected token error: {}, body: {}", e, body);
                return Err(ErrResp::ErrIntMsg(Some(msg)));
            }
            Ok(res) => return Ok(res.data),
        }
    }
}

async fn list(config: &Config, args: &ArgMatches) -> Result<Vec<GetResData>, ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };

    let query = GetListReq {
        offset: match args.get_one::<u64>("offset") {
            None => None,
            Some(v) => Some(*v),
        },
        limit: match args.get_one::<u64>("limit") {
            None => None,
            Some(v) => Some(*v),
        },
        sort: match args.get_many::<String>("sort") {
            None => None,
            Some(v) => {
                let values: Vec<String> = v.map(|x| x.clone()).collect();
                Some(values.join(","))
            }
        },
        format: match args.get_one::<String>("format") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
        owner: match args.get_one::<String>("ownerid") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
        member: match args.get_one::<String>("memberid") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
        contains: match args.get_one::<String>("contains") {
            None => None,
            Some(v) => Some(v.as_str()),
        },
    };
    let client = Client::new();
    let uri = match serde_urlencoded::to_string(&query) {
        Err(e) => {
            let msg = format!("[query] cannot encode query string: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(query) => format!("{}/api/v1/unit/list?{}", config.coremgr, query),
    };
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let req = match client
            .request(Method::GET, uri.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .build()
        {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(resp) => resp,
        };
        let status_code = resp.status();
        let csv_filename = get_csv_filename(&resp);
        let body = match resp.bytes().await {
            Err(e) => format!("(wrong body: {})", e),
            Ok(bytes) => match String::from_utf8(bytes.to_vec()) {
                Err(e) => format!("(body not UTF-8: {})", e),
                Ok(body) => body,
            },
        };
        if status_code != StatusCode::OK {
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        match query.format {
            Some("array") => match serde_json::from_str::<Vec<GetResData>>(body.as_str()) {
                Err(e) => {
                    let msg = format!("[API] unexpected token error: {}, body: {}", e, body);
                    return Err(ErrResp::ErrIntMsg(Some(msg)));
                }
                Ok(data) => return Ok(data),
            },
            Some("csv") => {
                if csv_filename.len() > 0 {
                    match fs::write(csv_filename.as_str(), body) {
                        Err(e) => {
                            let msg = format!("[fs] write CSV file error: {}", e);
                            return Err(ErrResp::ErrRsc(Some(msg)));
                        }
                        Ok(()) => return Ok(vec![]),
                    }
                }
                return Ok(vec![]);
            }
            _ => match serde_json::from_str::<GetListRes>(body.as_str()) {
                Err(e) => {
                    let msg = format!("[API] unexpected token error: {}, body: {}", e, body);
                    return Err(ErrResp::ErrIntMsg(Some(msg)));
                }
                Ok(res) => return Ok(res.data),
            },
        }
    }
}

async fn get(config: &Config, args: &ArgMatches) -> Result<GetResData, ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };

    let client = Client::new();
    let uri = format!(
        "{}/api/v1/unit/{}",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap()
    );
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let req = match client
            .request(Method::GET, uri.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .build()
        {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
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
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        match serde_json::from_str::<GetRes>(body.as_str()) {
            Err(e) => {
                let msg = format!("[API] unexpected token error: {}, body: {}", e, body);
                return Err(ErrResp::ErrIntMsg(Some(msg)));
            }
            Ok(res) => return Ok(res.data),
        }
    }
}

async fn update(config: &Config, args: &ArgMatches) -> Result<(), ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };

    let body = PatchReq {
        data: PatchReqData {
            owner_id: match args.get_one::<String>("ownerid") {
                None => None,
                Some(v) => Some(v.as_str()),
            },
            member_ids: match args.get_many::<String>("memberids") {
                None => None,
                Some(v) => Some(v.map(|x| x.as_str()).collect()),
            },
            name: match args.get_one::<String>("name") {
                None => None,
                Some(v) => Some(v.as_str()),
            },
            info: match args.get_one::<String>("info") {
                None => None,
                Some(v) => Some(serde_json::from_str::<Map<String, Value>>(v.as_str()).unwrap()),
            },
        },
    };
    let client = Client::new();
    let uri = format!(
        "{}/api/v1/unit/{}",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap()
    );
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let req = match client
            .request(Method::PATCH, uri.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .json(&body)
            .build()
        {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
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
        if status_code != StatusCode::NO_CONTENT {
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        return Ok(());
    }
}

async fn delete(config: &Config, args: &ArgMatches) -> Result<(), ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };

    let client = Client::new();
    let uri = format!(
        "{}/api/v1/unit/{}",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap()
    );
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let req = match client
            .request(Method::DELETE, uri.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .build()
        {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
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
        if status_code != StatusCode::NO_CONTENT {
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        return Ok(());
    }
}

async fn invite_add(config: &Config, args: &ArgMatches) -> Result<PostInviteResData, ErrResp> {
    let body = PostInviteReq {
        data: PostInviteReqData {
            expires_in: args.get_one::<u64>("expiresin").copied(),
            max_uses: args.get_one::<u64>("maxuses").copied(),
        },
    };
    let uri = format!(
        "{}/api/v1/unit/{}/invite",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap()
    );
    let body = send(
        config,
        Method::POST,
        uri.as_str(),
        Some(&body),
        StatusCode::OK,
    )
    .await?;
    parse_body::<PostInviteRes>(body.as_str()).map(|res| res.data)
}

async fn invite_list(config: &Config, args: &ArgMatches) -> Result<Vec<GetInviteResData>, ErrResp> {
    let uri = format!(
        "{}/api/v1/unit/{}/invite/list",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap()
    );
    let body = send::<()>(config, Method::GET, uri.as_str(), None, StatusCode::OK).await?;
    parse_body::<GetInviteListRes>(body.as_str()).map(|res| res.data)
}

async fn invite_delete(config: &Config, args: &ArgMatches) -> Result<(), ErrResp> {
    let uri = format!(
        "{}/api/v1/unit/{}/invite/{}",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap(),
        args.get_one::<String>("inviteid").unwrap()
    );
    send::<()>(
        config,
        Method::DELETE,
        uri.as_str(),
        None,
        StatusCode::NO_CONTENT,
    )
    .await?;
    Ok(())
}

async fn join(config: &Config, args: &ArgMatches) -> Result<PostResData, ErrResp> {
    let body = PostJoinReq {
        data: PostJoinReqData {
            code: args.get_one::<String>("code").unwrap().as_str(),
        },
    };
    let uri = format!("{}/api/v1/unit/join", config.coremgr);
    let body = send(
        config,
        Method::POST,
        uri.as_str(),
        Some(&body),
        StatusCode::OK,
    )
    .await?;
    parse_body::<PostJoinRes>(body.as_str()).map(|res| res.data)
}

async fn member_delete(config: &Config, args: &ArgMatches) -> Result<(), ErrResp> {
    let uri = format!(
        "{}/api/v1/unit/{}/member/{}",
        config.coremgr,
        args.get_one::<String>("unitid").unwrap(),
        args.get_one::<String>("userid").unwrap()
    );
    send::<()>(
        config,
        Method::DELETE,
        uri.as_str(),
        None,
        StatusCode::NO_CONTENT,
    )
    .await?;
    Ok(())
}

async fn member_delete_all(config: &Config, args: &ArgMatches) -> Result<(), ErrResp> {
    let uri = format!(
        "{}/api/v1/unit/member/{}",
        config.coremgr,
        args.get_one::<String>("userid").unwrap()
    );
    send::<()>(
        config,
        Method::DELETE,
        uri.as_str(),
        None,
        StatusCode::NO_CONTENT,
    )
    .await?;
    Ok(())
}

fn unit_id_arg() -> Arg {
    Arg::new("unitid")
        .short('i')
        .long("unitid")
        .help("Unit ID")
        .num_args(1)
        .required(true)
}

fn user_id_arg() -> Arg {
    Arg::new("userid")
        .short('u')
        .long("userid")
        .help("User ID")
        .num_args(1)
        .required(true)
}

/// To send the request with the stored token, and refresh the token for `401`. Returns the body
/// for the expected status code.
async fn send<T: Serialize>(
    config: &Config,
    method: Method,
    uri: &str,
    body: Option<&T>,
    expect_status: StatusCode,
) -> Result<String, ErrResp> {
    let storage = match config::read_storage() {
        Err(e) => {
            let msg = format!("[storage] read storage error: {}", e);
            return Err(ErrResp::ErrRsc(Some(msg)));
        }
        Ok(storage) => storage,
    };
    let client = Client::new();
    let mut token = storage.access_token;

    let mut retry = 0;
    loop {
        let mut builder = client
            .request(method.clone(), uri)
            .header(header::AUTHORIZATION, format!("Bearer {}", token));
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let req = match builder.build() {
            Err(e) => {
                let msg = format!("[API] create request error: {}", e);
                return Err(ErrResp::ErrRsc(Some(msg)));
            }
            Ok(req) => req,
        };
        let resp = match client.execute(req).await {
            Err(e) => {
                let msg = format!("[API] execute request error: {}", e);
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
        if status_code != expect_status {
            retry += 1;
            if retry <= API_RETRY && status_code == StatusCode::UNAUTHORIZED {
                token = refresh(config).await?.access_token;
                continue;
            }
            let msg = format!("[API] unexpected status: {}, body: {}", status_code, body);
            return Err(ErrResp::ErrIntMsg(Some(msg)));
        }
        return Ok(body);
    }
}

fn parse_body<T: for<'de> Deserialize<'de>>(body: &str) -> Result<T, ErrResp> {
    serde_json::from_str::<T>(body).map_err(|e| {
        let msg = format!("[API] unexpected response error: {}, body: {}", e, body);
        ErrResp::ErrIntMsg(Some(msg))
    })
}
