use laboratory::{LabResult, describe};

mod libs;

use libs::{
    client_config, err, http, logger, msg, role, server_config, strings, telemetry, timestamp,
    version,
};

pub struct TestState;

#[test]
pub fn integration_test() -> LabResult {
    describe("full test", |context| {
        context.describe("client_config", |context| {
            context.it("apply_default", client_config::apply_default);
            context.it("reg_args", client_config::reg_args);
            context.it("read_args", client_config::read_args);
            context.it("tls_config", client_config::tls_config);
            context.it("http_client with TLS", client_config::http_client_tls);
            context.it(
                "http_client with read timeout",
                client_config::http_client_timeout,
            );
        });

        context.describe("err", |context| {
            context.it("to_json", err::to_json);
            context.it("ErrResp::fmt", err::fmt);
            context.it("ErrResp::into_response", err::into_response);
        });

        context.describe("http", |context| {
            context.it("parse_header_auth", http::parse_header_auth);
            context.it("Json extractor", http::test_json);
            context.it("Path extractor", http::test_path);
            context.it("Query extractor", http::test_query);
        });

        context.describe("logger", |context| {
            context.it("apply_default", logger::apply_default);
            context.it("reg_args", logger::reg_args);
            context.it("read_args", logger::read_args);
            context.it("logger_layer", logger::logger_layer);
            context.it("logger_layer with remote", logger::logger_layer_remote);
            context.it("formats", logger::formats);
            context.it("trace IDs", logger::trace_ids);
            context.it("telemetry before init", telemetry::before_init);
            context.it("init", logger::init);
        });

        context.describe("telemetry", |context| {
            context.it("apply_default", telemetry::apply_default);
            context.it("reg_args", telemetry::reg_args);
            context.it("read_args", telemetry::read_args);
            context.it("settings", telemetry::settings);
            context.it("propagation", telemetry::propagation);
            context.it("sampling", telemetry::sampling);
            context.it("new_service", telemetry::service);
            context.it("shutdown", telemetry::shutdown);
        });

        context.describe("msg", |context| {
            context.it("Format", msg::format);
            context.it("Format serde", msg::format_serde);
            context.it("time conversions", msg::time);
            context.it("JSON conversions", msg::json);
        });

        context.describe("role", |context| {
            context.it("is_role", role::is_role);
        });

        context.describe("server_config", |context| {
            context.it("apply_default", server_config::apply_default);
            context.it("reg_args", server_config::reg_args);
            context.it("read_args", server_config::read_args);
        });

        context.describe("strings", |context| {
            context.it("hex_addr_to_u128", strings::hex_addr_to_u128);
            context.it("is_account", strings::is_account);
            context.it("is_code", strings::is_code);
            context.it("is_scope", strings::is_scope);
            context.it("is_uri", strings::is_uri);
            context.it("json_has_nul", strings::json_has_nul);
            context.it("password_hash", strings::password_hash);
            context.it("password_verify", strings::password_verify);
            context.it("password_need_rehash", strings::password_need_rehash);
            context.it("secret_hash", strings::secret_hash);
            context.it("secret_verify", strings::secret_verify);
            context.it("secret_need_rehash", strings::secret_need_rehash);
            context.it("random_id", strings::random_id);
            context.it("random_id_sha", strings::random_id_sha);
            context.it("randomstring", strings::randomstring);
            context.it("sha256_hex", strings::sha256_hex);
            context.it("time_str", strings::time_str);
            context.it("escape_regex_str", strings::escape_regex_str);
            context.it("u128_to_addr", strings::u128_to_addr);
        });

        context.describe("timestamp", |context| {
            context.it("now_ms", timestamp::now_ms);
            context.it("from_millis", timestamp::from_millis);
            context.it("serialize", timestamp::serialize);
        });

        context.describe("version", |context| {
            context.it("gen_get_version", version::gen_get_version);
        });
    })
    .run()
}
