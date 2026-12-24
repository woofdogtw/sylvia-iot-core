# Changelog

## Unreleased

### Added

- **Windows ARM64 binaries**: Release ARM64 Windows binaries of `sylvia-iot-auth`, `sylvia-iot-broker`, `sylvia-iot-coremgr`, `sylvia-iot-coremgr-cli`, `sylvia-iot-data` and `sylvia-iot-core` as `{name}-arm64-windows.zip`.
  - Binaries target `aarch64-pc-windows-gnullvm`, are cross-compiled with llvm-mingw and depend only on system DLLs.
  - CI checks that all packages except `sylvia-router` build for Windows ARM64.
- **Microsoft accounts**: Users can log in with Microsoft Entra ID accounts, including multi-tenant applications.
  - **sylvia-iot-auth**: OIDC issuers with the `{tenantid}` template such as `https://login.microsoftonline.com/organizations/v2.0` are accepted. The `iss` claim must be the template with the `tid` claim.
  - **sylvia-iot-auth**: Emails are also verified by the `xms_edov` claim. Boolean claims accept `1` and `"1"` such as `"xms_edov": "1"` of Entra ID.
  - **sylvia-iot-auth**: Client credentials that need URL encoding are sent in the request body when the provider supports `client_secret_post`.

## 0.6.1 - 2026-12-18

### Added

- **Self-service developers**: Users can add or remove the `dev` role of themselves.
  - **sylvia-iot-auth**: `PATCH /user` accepts the complete `roles` like `PATCH /user/{userId}` and takes only the `dev` role when the new configuration `auth.selfDev` is true (default false). Other roles are ignored and kept, and removing the `dev` role keeps the clients of the user.
- **Sign-up**: Users can create accounts by themselves.
  - **sylvia-iot-auth**: Add `GET /oauth2/signup` and `POST /oauth2/signup`, the `signup` template and the "Sign up" link of the login page when the new configuration `auth.signUp.enabled` is true (default false).
  - **sylvia-iot-auth**: `auth.signUp.autoVerify` creates verified users. Otherwise users are unverified and expire after `auth.signUp.expires` seconds until administrators, managers or services verify them.
  - **sylvia-iot-auth**: Sign-ups are rejected with 429 when unverified users reach `auth.signUp.maxPending`, or when one IP address or all IP addresses exceed the limits per minute. The limiter keeps at most 10000 IP addresses.
  - **sylvia-iot-auth**: `POST /oauth2/signup` responds JSON with `Accept: application/json` for programs.
  - **sylvia-iot-coremgr-cli**: Add the `signup` command.
- **External accounts**: Users can log in with OpenID Connect providers such as Google.
  - **sylvia-iot-auth**: Add the configuration `auth.oidc` of providers, `GET /oauth2/oidc/{provider}`, `GET /oauth2/oidc/{provider}/callback` and the provider buttons of the login page (the `oidc` template variable).
  - **sylvia-iot-auth**: The first login of an external account creates a verified user without a password, with the verified email as the account, when `autoCreate` of the provider is true (default true). Existing accounts are never bound by emails. `allowedDomains` limits the email domains.
  - **sylvia-iot-auth**: Add `GET /user/identity` and `GET /user/{userId}/identity` to list the bound external accounts. Deleting a user deletes the bindings.
  - **sylvia-iot-auth**: Users bound with external accounts cannot set passwords of themselves with `PATCH /user` (403). Administrators can set them with `PATCH /user/{userId}`, for example after removing the provider.
  - **sylvia-iot-auth**: Add the `oidc_state` and `user_identity` models. The `Model` trait has default methods for them, so other implementations still build.
  - **sylvia-iot-coremgr**: Add `GET /user/identity` and `GET /user/{userId}/identity` that forward to auth.
  - **sylvia-iot-coremgr-cli**: Add the `user identity` command.

### Changed

- Update dependencies.
- **Account input**: The login and sign-up pages ignore spaces around the account that users may type by mistake.
  - **sylvia-iot-auth**: `POST /oauth2/login` and `POST /oauth2/signup` trim the account. Passwords are not trimmed.
- **Login timing**: Users without passwords take the same time to fail password logins as nonexistent users.
  - **sylvia-iot-auth**: Empty password hashes are verified with the dummy hash.

### Fixed

- **API document**: The example of `PATCH /user/{userId}` of **sylvia-iot-auth** uses the `dev` role instead of the nonexistent `developer` role.

## 0.6.0 - 2026-12-15

### Changed

- **Client secrets**: Client secrets are shown only once and stored as hashes.
  - **sylvia-iot-corelib**: Add `strings::secret_hash()`, `strings::secret_verify()` and `strings::secret_need_rehash()` for client secrets in `$sha256$[hex]` format.
  - **sylvia-iot-auth**:
    - `POST /client` responds the secret of private clients, and `PATCH /client/{clientId}` with `regenSecret` responds 200 with the new secret instead of 204. The secret cannot be read afterwards.
    - `GET /client/{clientId}` and `GET /client/list` respond `credentials` (whether the client has a secret) instead of `clientSecret`.
    - Store hashes of client secrets. Existing plaintext secrets are hashed in batches by a background task after startup, and plaintext secrets are also hashed after verified.
  - **sylvia-iot-coremgr**: The CSV list of clients has the `credentials` column instead of `clientSecret`.
  - **sylvia-iot-coremgr-cli**: `client add` and `client update --regen` print the secret, and `client get` and `client list` print `credentials`.

### Fixed

- **Cache sizes**: Remove `unsafe` code of cache sizes.
  - **sylvia-iot-broker**: Memory caches use the default size for zero sizes instead of creating `NonZeroUsize` with zero (undefined behavior) through public `models::new_cache()`.
- **Unverified user cleanup**: Bound the memory usage of deleting expired unverified users.
  - **sylvia-iot-auth**: Add `expired_before` to the list condition of users, and the cleanup task deletes matching users in batches of 100 instead of collecting all user IDs first.

## 0.5.6 - 2026-12-11

### Fixed

- **Cleanup of deleted resources**: Deleting units, users and clients removes all related resources.
  - **sylvia-iot-auth**: `DELETE /client/{clientId}` and `DELETE /client/user/{userId}` revoke the tokens issued by the deleted clients.
  - **sylvia-iot-coremgr**: `DELETE /unit/{unitId}` and `DELETE /user/{userId}` remove the RabbitMQ vhosts and the EMQX ACLs and topic metrics of the applications and networks in the units, not only their accounts.

## 0.5.5 - 2026-12-11

### Added

- **Windows binaries**: Release x86_64 Windows binaries of `sylvia-iot-auth`, `sylvia-iot-broker`, `sylvia-iot-coremgr`, `sylvia-iot-coremgr-cli`, `sylvia-iot-data` and `sylvia-iot-core` as `{name}-x86_64-windows.zip`. `sylvia-router` is not included because it depends on Linux network management.
  - Binaries are cross-compiled with MinGW-w64 and depend only on system DLLs.
  - CI checks that all packages except `sylvia-router` build for Windows.

### Changed

- Update dependencies.
- **Build profiles**: Move build profiles to the workspace root because profiles of member packages were ignored in workspace builds.
  - Release builds enable fat LTO with one codegen unit and strip symbols.
  - Debug builds keep only line tables of workspace packages and no debug information of dependencies to reduce linker memory and build time.

### Fixed

- **Consumers of MQTT queues**: Statistics of MQTT queues count shared subscriptions.
  - **sylvia-iot-coremgr**: `consumers` of `GET /application/{applicationId}/stats` and `GET /network/{networkId}/stats` with EMQX include `$share/{group}/` subscriptions, which were always 0 because the broker and general-mq receive with shared subscriptions.

## 0.5.4 - 2026-12-09

### Changed

- Update dependencies.
- Use mimalloc as the global allocator of musl builds to reduce CPU usage and latency.

## 0.5.3 - 2026-12-08

### Changed

- Update dependencies and fix vulnerabilities.
- Update Rust to 1.100.1 with GitHub Actions runner image 20261129.15.1.
- Replace mongodb feature `rustls-tls` with `rustls-tls-aws-lc` for supporting PQC.

## 0.5.2 - 2026-12-05

### Added

- **Accounts of unit members**: Unit owners and members can see accounts and names of members, which are recorded when members create, join or view units.
  - **sylvia-iot-broker**: Add `members` (user IDs, accounts and names) to `GET /unit/{unitId}`. Snapshots are stored in the new `member` table/collection, and `DELETE /unit/member/{userId}` deletes them.
  - **sylvia-iot-coremgr-cli**: `unit get` shows `members`.

### Fixed

- **Documents**: Add unit invitations to the schema document of **sylvia-iot-broker**.

## 0.5.1 - 2026-12-05

### Added

- **Telemetry configuration in the SDK**: Applications that only depend on the SDK can call `logger::init()`, which takes the telemetry configuration.
  - **sylvia-iot-sdk**: Re-export `telemetry` of **sylvia-iot-corelib** in `util`.

### Changed

- **CI**: Coverage jobs no longer install cargo-binutils, because grcov reads `.profraw` files with the `llvm-tools` component directly.

### Fixed

- **Telemetry shutdown**: Binaries flush the remaining spans on every exit path, including HTTPS servers and startup errors, instead of only when the HTTP server stops normally.

## 0.5.0 - 2026-12-04

### Added

- **Client timeouts and certificates**: HTTP and message queue clients have timeouts, and HTTPS, `amqps` and `mqtts` connections support self-signed certificates and skipping certificate verification with the top level `client` configuration.
  - HTTP clients of **sylvia-iot-broker**, **sylvia-iot-coremgr**, **sylvia-iot-data**, **sylvia-router** and **sylvia-iot-sdk** time out after 10 seconds of connecting and 30 seconds of idle.
  - **general-mq**: Add `tls_config` to `AmqpConnectionOptions` and `MqttConnectionOptions`.
  - **sylvia-iot-corelib**: Add the `client_config` module for timeouts, CA certificates and skipping certificate verification.
  - **sylvia-iot-coremgr**: Add `apiScheme` and `apiPort` of RabbitMQ and EMQX management APIs.
  - **sylvia-iot-sdk**: Re-export `client_config` of **sylvia-iot-corelib** in `util`.
- **OpenTelemetry**: Export spans of HTTP requests and message queue messages with OTLP over HTTP (the `telemetry` configuration), and propagate the W3C trace context with HTTP headers and message queue headers. Logs in spans contain the trace ID.
  - Add `log.filter` (the `EnvFilter` syntax) and `GET/PATCH /telemetry` for administrators to change the log filter, the sampling ratios and the propagation of a running process.
  - **general-mq**: Add `MsgProps` (the content type and headers of messages to send) and `Message::headers()`. Headers are AMQP message headers or MQTT 5 user properties.
  - **sylvia-iot-corelib**: Add the `telemetry` module (the configuration, trace context propagation and the telemetry settings service) and `logger::fmt_layer()`.
- **Protocol Buffers**: Application and network queues support Protocol Buffers messages besides JSON. Receivers detect the format by the content type of each message (no content type for JSON, `application/x-protobuf` for Protocol Buffers).
  - The definitions are in `proto/` of **sylvia-iot-broker**, **sylvia-iot-coremgr** and **sylvia-iot-sdk**.
  - **general-mq**: Add `Message::content_type()` with the AMQP `content-type` property or the MQTT 5 `Content Type` property.
  - **sylvia-iot-corelib**: Add the `msg` module with `Format`, content type constants and time/JSON helpers for queue messages.
  - **sylvia-iot-broker**: Add `format` (`json` or `protobuf`, default `json`) of applications and networks for messages that the broker sends to them. `PATCH` changes the format without reconnecting, and `dldata-resp` uses the format of the `dldata`.
  - **sylvia-iot-coremgr**: Add `format` of applications and networks, including the `format` column of CSV lists.
  - **sylvia-iot-coremgr-cli**: Add `--format` to `application add` and `network add`.
  - **sylvia-iot-sdk**:
    - Add `format()` to `mq::Options` for messages that `ApplicationMgr` and `NetworkMgr` send to the broker. Managers receive both formats.
    - Add the `mq::msg` module of Protocol Buffers messages for using queues directly.
- **Connection status events**: Watch status changes and errors of message queue connections instead of polling them.
  - **general-mq**: Add `status_watch()`, `subscribe_errors()` and `connect_async()` to connections and queues. `connect_async()` waits for the connected status, the first error or the timeout.
  - **sylvia-iot-sdk**: Add `status_watch()` and `wait_ready()` to `mq::ApplicationMgr` and `mq::NetworkMgr`.
- **Unit invitations and members**: Unit owners invite users with invitation codes, and members can leave units.
  - **sylvia-iot-corelib**: Add `strings::sha256_hex()`.
  - **sylvia-iot-broker**:
    - Add `POST /unit/{unitId}/invite`, `GET /unit/{unitId}/invite/list`, `DELETE /unit/{unitId}/invite/{inviteId}` and `POST /unit/join`. Codes are stored as hashes.
    - Add `DELETE /unit/{unitId}/member/{userId}` to remove members or leave units, and `DELETE /unit/member/{userId}` to remove the user from all units.
  - **sylvia-iot-coremgr**: Add bridges of the unit invitation and member APIs.
  - **sylvia-iot-coremgr-cli**: Add `unit invite add/list/delete`, `unit join` and `unit member delete/delete-all`.
- **Users and login**: Clean up unverified users and limit login attempts.
  - **sylvia-iot-auth**:
    - Delete unverified users whose `expiredAt` is older than `unverifiedUser.retention` (default 30 days) every `unverifiedUser.interval` (default 1 hour), together with their clients, tokens, authorization codes and login sessions.
    - An account is locked for 1, 2, 4... minutes (up to 1 hour) after `login.accountMaxFailures` (default 5) consecutive failures, and one IP address can try `login.ipMaxAttempts` (default 20) times per minute. 0 disables the limit. The login page responds `429 Too Many Requests` with the `error` template variable.
    - Add `login.trustedProxies` to read client IP addresses from `X-Forwarded-For`.
    - Services can create unverified users with `POST /user` and verify them with `PATCH /user/{userId}`.
- **Operation error codes**: Record error codes of failed operations.
  - **sylvia-iot-coremgr**: Operation data records `errCode` and `errMessage` of error responses.
- **jiff**: Helpers for `jiff` timestamps.
  - **sylvia-iot-corelib**: Add the `timestamp` module with `now_ms()` (the current time with milliseconds precision), `from_millis()` (milliseconds to `jiff::Timestamp`) and `serialize()` (serde serializer with the format of `strings::time_str()`).
  - **sylvia-iot-sdk**: Re-export `timestamp` of **sylvia-iot-corelib** in `util`.
- **NUL characters**: Check NUL characters in requests and messages.
  - **sylvia-iot-corelib**: Add `strings::json_has_nul()` to check NUL characters in JSON.
- **WAN route metric**: Choose the preferred WAN with route metrics.
  - **sylvia-router**: Add `metric` (the route metric) of WAN configurations. The default metric follows the WAN order of the configuration, so the first WAN is preferred.

### Changed

- Update dependencies.
- **OpenTelemetry**: Logs are printed with `tracing` instead of `log4rs` in the same `json` and `log4j` formats. Logs of third-party crates that use `log` are forwarded to `tracing`.
  - **general-mq**: `send_msg()` and `check_msg_size()` take `MsgProps` of the message. The MQTT packet size includes the content type and user properties.
  - **sylvia-iot-corelib**: `logger::init()` takes the telemetry configuration and the HTTP client to export spans, and prints the error instead of panicking when a logger has been set.
- **Protocol Buffers**: Internal channels use Protocol Buffers. Receivers still accept JSON messages from previous versions.
  - **sylvia-iot-broker**: The control channel (`broker.ctrl.*`) and the data channel (`broker.data`) use Protocol Buffers.
  - **sylvia-iot-coremgr**: The data channel (`coremgr.data`) uses Protocol Buffers.
  - **sylvia-iot-data**: Receive Protocol Buffers and JSON messages from **sylvia-iot-broker** and **sylvia-iot-coremgr**.
- **MQTT 5**: MQTT connections use MQTT 5, so the MQTT broker must support MQTT 5.
  - `prefetch` of **sylvia-iot-broker**, **sylvia-iot-data** and **sylvia-iot-sdk** is also the MQTT receive maximum. MQTT queues with the same URL and `prefetch` share one connection.
  - **general-mq**:
    - Use `rumqttc-v5-next` instead of MQTT 3.1.1 with `rumqttc`.
    - Receivers acknowledge messages in `ack()` and `nack()` instead of before handling them, and the new `receive_maximum` limits unacknowledged messages.
    - `send_msg()` of reliable MQTT queues waits for PUBACK with `confirm_timeout_millis`, and receivers check SUBACK.
  - **sylvia-iot-coremgr**: The embedded rumqttd listens to MQTT 5 instead of MQTT 3.1.1.
- **Publisher confirms**: Reliable AMQP queues wait for the confirmation of the broker.
  - **general-mq**: `send_msg()` of reliable AMQP queues waits for publisher confirms (`confirm_timeout_millis`, default 10 seconds) and returns `Error::Nacked`, `Error::Unroutable`, `Error::ConfirmTimeout` or `Error::ConnectionLost`. Only unicast messages are mandatory.
- **Connection status events**: Detect status changes by events.
  - **general-mq**: Connections and queues detect status changes by events instead of checking every `reconnect_millis`. Errors of queue event handlers wrap the original errors as `source()`.
- **Extensible options**: Options are `#[non_exhaustive]` with `new()` and setters.
  - **general-mq**: Options and `Error` are `#[non_exhaustive]`.
  - **sylvia-iot-sdk**: `mq::Options`, `api::http::ClientOptions`, `api::http::Error` and `mq::DataMqStatus` are `#[non_exhaustive]`. `api::http::Client::new()` returns `Result`.
- **Unit invitations and members**: Members can read the resources of units, and only owners can change them.
  - **sylvia-iot-broker**: Write APIs respond `err_broker_not_unit_owner` to unit members who are not the owner instead of `*_not_exist` or `404`, and `DELETE` APIs respond `404` instead of `204` for nonexistent resources and non-members.
  - **sylvia-iot-coremgr**: Respond `err_broker_not_unit_owner` instead of `err_param` to unit members who are not the owner. `DELETE /user/{userId}` also removes the user from members of other units.
- **Users and login**: Unverified users cannot log in, and deleting users also deletes their data.
  - **sylvia-iot-auth**:
    - Unverified users cannot log in, use tokens or refresh tokens.
    - The client credentials grant uses the flow of `oxide-auth`. Client secrets are compared in constant time, and refresh tokens are not issued (RFC 6749 section 4.4.3).
    - `DELETE /user/{userId}` also deletes clients, tokens (including tokens issued to the user's clients), authorization codes and login sessions of the user.
  - **sylvia-iot-coremgr**: `DELETE /user/{userId}` also deletes units owned by the user, including their resources in the broker and message brokers.
- **PKCE**: All clients must use PKCE (RFC 7636) with the `S256` method in the authorization code flow, including clients with secrets.
  - **sylvia-iot-auth**: `GET /oauth2/auth` takes `code_challenge` and `code_challenge_method`, and `POST /oauth2/token` takes `code_verifier`. Custom grant page templates must post `code_challenge` and `code_challenge_method`.
  - **sylvia-iot-coremgr-cli**: `login` uses PKCE.
- **WAN settings**: WAN settings keep the Ethernet profile with a higher autoconnect priority than other profiles of the same interface (such as profiles generated by netplan).
  - **sylvia-router**: Modify the Ethernet profile instead of deleting and adding it. PPPoE uses another profile with `pppoe.parent`, and the WAN interface itself has no IP address.
- **jiff**: Replace `chrono` with `jiff` 1.0. **sylvia-iot-auth** keeps `chrono` only for the interfaces of `oxide-auth`.
- **Fewer data copies**: Reduce data copies of message queue paths in **general-mq**, **sylvia-iot-broker**, **sylvia-iot-coremgr** and **sylvia-iot-sdk**.
- **SQLite parameters**: SQLite models of **sylvia-iot-auth**, **sylvia-iot-broker** and **sylvia-iot-data** bind values as parameters with `sqlx::QueryBuilder` instead of quoting them into SQL statements. Remove the `sql-builder` dependency.
- **Tests**: Add tests to improve the coverage, and run doc tests in CI.

### Fixed

- **NUL characters**: Reject or drop NUL characters. SQLite statements were truncated at NUL characters.
  - **sylvia-iot-corelib**: `http::Json`, `http::Path` and `http::Query` reject NUL characters with `err_param` instead of responding 503.
  - **sylvia-iot-auth**: OAuth2 APIs reject NUL characters in queries, forms and Basic authentication users.
  - **sylvia-iot-broker**: Drop network messages with NUL characters, and respond `err_param` to application downlink data with NUL characters. Database errors of these messages caused NACK and redelivery endlessly.
  - **sylvia-iot-data**: Drop messages with NUL characters. Database errors of these messages caused NACK and redelivery endlessly.
- **SQLite parameters**: Values containing `);` were changed.
  - **sylvia-iot-broker**: SQLite `add_bulk()` of devices and device routes changed values containing `);`.
- **Client certificates**: Managers use the TLS configuration.
  - **sylvia-iot-broker**: Managers created by control messages of other brokers use the TLS configuration.
- **Downlink data results**: Results were lost.
  - **sylvia-iot-data**: Downlink data results processed before the downlink data were lost. Results are written without waiting for 1 second.
- **CSV lists**: A header was missing.
  - **sylvia-iot-coremgr**: The CSV list of networks has the missing `unitCode` header.
- **WAN settings**: PPPoE did not connect or was replaced when other profiles of the same interface took over the interface.
  - **sylvia-router**:
    - PPPoE user names keep their letter cases. Only leading and trailing spaces are removed.
    - Read values with `:` (such as passwords and SSIDs) from nmcli correctly.
- **Wireless LAN**: The AP started without security.
  - **sylvia-router**: The AP starts once with security instead of starting without security and restarting.
- **Documents**: Fix documents and doc tests.
  - Fix doc tests of **sylvia-iot-corelib**, **sylvia-iot-auth** and **sylvia-iot-sdk**.
  - **sylvia-iot-auth**: Fix configuration names of templates and API scopes in the configuration document.
  - **sylvia-iot-broker**:
    - Fix the path of `DELETE /broker/api/v1/unit/user/{userId}` in the API document.
    - Fix operation names and parameters of device, device route and network route control messages in the message document.

## 0.4.8 - 2026-11-22

### Changed

- Update dependencies.
- Update Rust to 1.100.0 with GitHub Actions runner image 20261116.202.
- **general-mq**: Limit MQTT packet sizes to avoid oversized messages disconnecting the shared connection.
    - Add `max_packet_size` (default 1 MiB) to `MqttConnectionOptions`. The default limit of `rumqttc` (10 KiB) was exceeded easily.
    - Add `Queue::check_msg_size()` to check the message size before sending.
    - MQTT `send_msg()` returns `Error::PacketTooLarge` instead of disconnecting.
    - The new field and the new variant of `Error` may break code without `..Default::default()` or with exhaustive matching.
- **sylvia-iot-corelib**: Strengthen password hashing.
    - `strings::password_hash()` uses 600000 PBKDF2 rounds with the `$pbkdf2-sha256$i=[rounds]$[hex]` format.
    - Add `strings::password_verify()` and `strings::password_need_rehash()` to verify and upgrade legacy hashes.
- **sylvia-iot-auth**: Hash passwords in blocking threads, and re-hash legacy hashes with new salts after the user logs in.
    - Limit concurrent password hashing to the number of CPUs.
- **sylvia-iot-auth**: Bind login sessions to the client. Login sessions record the client ID and the redirect URI, and the authorization checks them.
- **sylvia-iot-broker**: Limit the uplink/downlink data message size to 1 MiB - 16 KiB.
    - Oversized downlink data is responded with `err_param`.
    - Oversized uplink data is dropped with a warning log.
- **sylvia-iot-broker**: Add the missing profile sort test of the device list API.
- **sylvia-iot-coremgr**: Support the message broker hosts that units can use (`coremgr.mq.rabbitmq.hosts` and `coremgr.mq.emqx.hosts`).
    - Add `GET /coremgr/api/v1/mq/hosts` to list the hosts for `hostUri`.
    - The `hostUri` of applications/networks uses the external hosts, and coremgr transforms them to the internal hosts for the broker.
    - Invalid hosts (including invalid JSON) stop the service from starting.
- **sylvia-iot-coremgr**: Recommend EMQX 6.3.0 or above in documents. Earlier versions allow all topics by default.
- **sylvia-iot-coremgr-cli**: `login` reads the password interactively without echo when `--password` is not specified.
- **sylvia-iot-sdk**: `send_uldata()`, `send_dldata()` and `send_dldata_result()` return an error for MQTT messages exceeding the maximum packet size.

### Fixed

- **general-mq**: Fix MQTT/AMQP IPv6 hosts being replaced with `localhost` (`mqtts` does not support IPv6 hosts).
- **general-mq**: Fix URI errors exposing passwords.
- **general-mq**: Fix MQTT/AMQP connection timeout.
- **general-mq**: Fix doc tests.
- **sylvia-iot-corelib**: Fix logs exposing secrets.
    - Only keep the query keys of OAuth2 APIs.
    - Escape control and invisible characters in the log4j style.
- **sylvia-iot-auth**: Fix low-entropy authorization codes, tokens and login session IDs.
- **sylvia-iot-auth**: Fix XSS in the login and grant pages by enabling HTML escaping of templates.
- **sylvia-iot-auth**: Fix skipping the grant page by adding `allow` to the login state.
    - Only `POST /oauth2/authorize` accepts `allow`.
    - The login pages use the validated state instead of the raw string.
- **sylvia-iot-auth**: Fix disabled or expired users using and refreshing tokens.
    - Revoke tokens when disabling users.
- **sylvia-iot-auth**: Fix login sessions never expiring with SQLite and not being removed after denying.
- **sylvia-iot-auth**: Fix the login response time revealing whether the user exists.
- **sylvia-iot-broker**: Fix the application/network APIs exposing the message queue management credentials in `hostUri` to unit members.
    - Updating `hostUri` without credentials keeps the current credentials if the other parts of the URI are not changed.
- **sylvia-iot-broker**: Fix the address range APIs accepting huge ranges because of integer truncation.
- **sylvia-iot-broker**: Fix networks reporting results of downlink data sent to other networks.
- **sylvia-iot-coremgr**: Fix sending the message broker management account to hosts specified by units when the hosts are configured.
- **sylvia-iot-coremgr**: Fix unit members managing message broker resources of applications and networks. Only the unit owner, admin and manager can create, update and delete them, including deleting units.
- **sylvia-iot-coremgr**: Fix unlimited request bodies exhausting memory. Bodies are limited to 2 MiB.
- **sylvia-iot-coremgr**: Fix sending oversized data with the dldata/uldata APIs.
- **sylvia-iot-coremgr**: Fix not clearing message broker resources after errors.
- **sylvia-iot-coremgr-cli**: Fix the token storage file readable by other local users. The file is written with the `0600` permission on Unix.
- **sylvia-iot-coremgr-cli**: Fix the `coremgr-cli.*` command-line arguments not being registered. Debug builds panicked without `-f`.
- **sylvia-iot-data**: Fix normal users getting data of all units with an empty `unit` query.

## 0.4.7 - 2026-10-16

### Changed

- Update dependencies and fix vulnerabilities.
- Update Rust to 1.98.1 with GitHub Actions runner image 20260927.149.1.

## 0.4.6 - 2026-07-11

### Changed

- Update Rust to 1.96.1 with GitHub Actions runner image 20260705.232.1.

### Fixed

- **general-mq**: Fix MQTT disconnection flow.

## 0.4.5 - 2026-03-15

### Added

- **sylvia-iot-sdk**: Add `on_error` to `EventHandler` for forwarding MQ errors.

### Changed

- Update dependencies.

### Fixed

- Fix for AI code review.
    - **general-mq**: Fix MQTT subscribe failure not removing packet handler.
    - **sylvia-iot-corelib**: Use `LazyLock` for regex compilation.
    - **sylvia-iot-auth**: Fix login not checking `disabled_at`/`expired_at`.
    - **sylvia-iot-auth**: Fix logout not clearing refresh token.
    - **sylvia-iot-broker**: Fix `is_public` flag inverted in network uplink data.
    - **sylvia-iot-coremgr**: Fix `QueueType` hardcoded and missing cleanup on failure.

## 0.4.4 - 2026-03-13

### Added

- **sylvia-iot-corelib**: add `strings::escape_regex_str()`.

### Changed

- Update dependencies.

### Fixed

- Fix for AI code review.
    - **sylvia-iot-auth**, **sylvia-iot-broker**: Fix MongoDB injection.
    - **sylvia-iot-broker**: Fix cache size configuration for `network_routes`.
    - **sylvia-iot-coremgr**: Fix rumqttd HTTPS listen port configuration.
    - **sylvia-iot-coremgr**: Fix RabbitMQ queue length checking.
    - **sylvia-iot-sdk**: Fix non-persistence for `dldata`, `dldata_resp`, `dldata_result`, `ctrl` queues.
    - **sylvia-router**: Fix PPPoE shell escape bug.

## 0.4.3 - 2026-02-28

### Changed

- **sylvia-iot-corelib**: Introduce `gen_get_version` to replace per-service `get_version` implementations, accepting name and version from the caller.
- **sdk**: Add `util::version`.
- Update dependencies.
- Update Rust to 1.93.1 with GitHub Actions runner image 20260224.36.1.

### Fixed

- **sylvia-iot-coremgr**, **sylvia-iot-data**: The `GET /version` endpoint of the composite binary (`sylvia-iot-core`) now returns the correct binary name instead of `sylvia-iot-coremgr`.

## 0.4.2 - 2026-02-06

### Changed

- Update dependencies and fix vulnerabilities.
- Update Rust to 1.93.0 with GitHub Actions runner image 20260126.10.1.

## 0.4.1 - 2026-01-17

### Fix

- Add **ca-certificates.crt** to scratch Docker images.

## 0.4.0 - 2026-01-16

### Changed

- **breaking**: Modify `sylvia-iot-sdk` auth middleware by adding `reqwest::Client` for internal HTTP requests.
- Update dependencies and fix vulnerabilities.
- Update Rust to 1.92.0 with GitHub Actions runner image 20260105.202.1.

## 0.3.12 - 2025-10-03

### Changed

- Update dependencies and fix vulnerabilities.

## 0.3.11 - 2025-09-26

### Changed

- Update dependencies.
- Add `alpine` tag for the latest alpine Docker images.

## 0.3.10 - 2025-09-19

### Changed

- Update dependencies.

### Fixed

- Fix CI bugs.

## 0.3.9 - 2025-09-19

### Fixed

- Fix CI bugs.

## 0.3.8 - 2025-09-19

### Changed

- Update dependencies.
- Use Docker buildx for multi-arch Docker images.

## 0.3.7 - 2025-08-15

### Changed

- Update dependencies and fix vulnerabilities.
- Update Rust to 1.89.0 with GitHub Actions runner image 20250810.1.0.

## 0.3.6 - 2025-07-25

### Changed

- Update dependencies and fix vulnerabilities.
- Update Rust to 1.88.0 with GitHub Actions runner image 20250720.1.0.

### Fixed

- **sylvia-iot-core-cli**: Fix client ID validation.

## 0.3.5 - 2025-06-30

### Fixed

- Fix CI bugs.

## 0.3.4 - 2025-06-30

### Fixed

- Fix CI bugs.

## 0.3.3 - 2025-06-30

### Fixed

- Fix CI bugs.

## 0.3.2 - 2025-06-29

### Fixed

- Fix CI bugs.

## 0.3.1 - 2025-06-29

### Changed

- Switched from GLIBC to MUSL for improved Linux distribution compatibility.
- Added pre-built binaries for the `arm64` architecture.
- Provided multi-architecture Docker images supporting both `amd64` and `arm64`.
- Update Rust to 1.87.0 with GitHub Actions runner image 20250622.1.0.

## 0.3.0 - 2025-06-20

### Changed

- **breaking**: Upgrade Rust to 2024 edition and modify MSRV to 1.85.1.
- Run rustfmt with 2024 edition.
- Update dependencies.
- Release using Ubuntu 24.04.

## 0.2.1 - 2025-01-10

### Fixed

- **sylvia-iot-auth**, **sylvia-iot-core**, **sylvia-router**: Replace `nest_service` with `fallback_service` for root path not support issue.

## 0.2.0 - 2025-01-10

### Changed

- **breaking**: Upgrade axum to 0.8, changing the path parameter syntax from `/:single` to `/{single}`.
- Update dependencies.

## 0.1.16 - 2024-12-20

### Changed

- Update Rust to 1.83.0 with GitHub Actions runner image 20241215.1.1.
- Update dependencies and fix vulnerabilities.

## 0.1.15 - 2024-09-28

### Changed

- Update dependencies for fixing crate bugs.

## 0.1.14 - 2024-09-20

### Changed

- Update dependencies for yanked crates.

## 0.1.13 - 2024-09-13

### Changed

- Update Rust to 1.81.0 with GitHub Actions runner image 20240908.1.1.
- Update dependencies for yanked crates.

## 0.1.12 - 2024-08-31

### Changed

- Update dependencies.

### Fixed

- **broker**: Fix cache cleaning when changing device's network or address.
- **broker**: Fix device profile information when sending network uplink data to the **data** module.

## 0.1.11 - 2024-08-30

### Changed

- Update Rust to 1.80.1 with GitHub Actions runner image 20240825.1.1.
- Update dependencies and fix vulnerabilities.

## 0.1.10 - 2024-08-16

### Changed

- Update dependencies.

## 0.1.9 - 2024-08-05

### Changed

- Separates publishing crates and releases into two GitHub Action jobs.

## 0.1.8 - 2024-08-04

### Changed

- Update Rust to 1.80.0 with GitHub Actions runner image 20240730.2.1.
- Update dependencies.

### Fixed

- Fix HTTPS error for upgrading `rustls` to v0.23.

## 0.1.7 - 2024-08-02

### Added

- Add SBOM (SPDX and CycloneDX JSON using `cargo-sbom`) for Releases. See `sbom.tar.xz` in Releases.

### Changed

- Update dependencies.

## 0.1.6 - 2024-07-30

### Fixed

- Publish `sylvia-iot-coremgr-cli` for building `sylvia-router`.

## 0.1.5 - 2024-07-30

### Changed

- Use release branches for tags to release crates instead of using `--allow-dirty`.
- Update dependencies.

## 0.1.4 - 2024-07-26

### Changed

- Update Rust to 1.79.0 with GitHub Actions runner image 20240721.1.1.
- Update dependencies.

### Fixed

- **broker**: Fix all device APIs by modify `profile` and `networkAddr` relative parameters to lowercase and case insensitive.
- **corelib**: Fix user account E-mail address validation.

## 0.1.3 - 2024-05-27

### Changed

- Update dependencies.

### Fixed

- **router**: Fix LAN leases start/end time.

## 0.1.2 - 2024-05-24

### Changed

- Update dependencies.

### Fixed

- **router**: Fix LAN leases API.

## 0.1.1 - 2024-05-18

### Changed

- Use `frolvlad/alpine-glibc:alpine-3.18_glibc-2.34` to solve segmentation fault from v0.0.36.
    - **Note**: This image has some CVE medium level issues and we will update when the segmentation fault is resolved.

### Fixed

- **coremgr**: Fix API bridge `Content-Length` header.
- **router**: Fix wireless LAN API.

## 0.1.0 - 2024-05-17

### Added

- **broker**: Add `code` query parameter for application/network `GET /count` and `GET /list` APIs.

### Changed

- Update Rust to 1.78.0 with GitHub Actions runner image 20240516.1.1.
- Replace Actix-Web with axum.
- Update CI tools.
- Update dependencies.
- Release using Ubuntu 22.04.

### Fixed

- Fix a bug that it cannot detect client disconnect when using `GET /list` APIs for long response.
    - This is solved by using axum.
- **general-mq**: Fix return `Err` with additional `Send + Sync`.
- **auth**: Remove tokens when modifying user passwords or client secrets.
- **auth**: Only remove the request access token when using `POST /logout`.
- **coremgr**: Check duplicate application/network before update (AMQP/MQTT) brokers' resources.

## 0.0.36 - 2024-02-16

### Changed

- Update Rust to 1.76.0 with GitHub Actions runner image 20240212.2.1.
- Update Docker images with alpine-3.19.1.
- Update dependencies.

## 0.0.35 - 2023-12-15

### Changed

- Update Rust to 1.74.1 with GitHub Actions runner image 20231204.1.1.
- Update Docker images with alpine-3.18.5.
- Update dependencies.

## 0.0.34 - 2023-10-20

### Changed

- Update Rust to 1.73.0 with GitHub Actions runner image 20231016.1.1.
- Update dependencies.

## 0.0.33 - 2023-09-08

### Changed

- Update Rust to 1.72.0 with GitHub Actions runner image 20230903.1.0.
- Update dependencies and fix vulnerabilities.

## 0.0.32 - 2023-09-01

### Changed

- Update dependencies and fix most of vulnerabilities.
- Add Node.js SDK GitHub repository in documentation.

## 0.0.31 - 2023-08-26

### Changed

- Update dependencies.

### Fixed

- Support listening both v4 and v6 addresses by binding `::` only instead of both `0.0.0.0` and `::`.

## 0.0.30 - 2023-08-26

### Changed

- Update dependencies.
- **sdk**: **INCOMPATIBLE** API modifications.
    - Modify the `roles` field type of user HTTP API.

## 0.0.29 - 2023-08-25

### Changed

- Update dependencies.
- Add more information in Cargo.toml for publishing crates.

### Fixed

- **sdk**: Fix middleware that the `token` field must be token, not Authorization header content.

## 0.0.28 - 2023-08-21

### Changed

- Update dependencies.
- **sdk**: **INCOMPATIBLE** API modifications.
    - Modify time-relative fields of user HTTP functions from `String` to `DateTime<Utc>` for convenience.

## 0.0.27 - 2023-08-20

### Changed

- **sdk**: **INCOMPATIBLE** API modifications.
    - Modify the `time` field of network control data from `String` to `DateTime<Utc>` for convenience.

## 0.0.26 - 2023-08-20

### Changed

- Update dependencies.
- **sdk**: **INCOMPATIBLE** API modifications.
    - Modify the `data` field from `String` to `Vec<u8>` for convenience.

## 0.0.25 - 2023-08-18

### Changed

- Update Rust to 1.71.1 with GitHub Actions runner image 20230814.1.0.
- Modify time format descriptions from ISO 8601 to RFC 3339.
- Update dependencies.
- **general-mq/broker/coremgr/data/sdk**: **INCOMPATIBLE** API modifications.
    - Separates errors, status, messages into three two handlers and three callback functions.

## 0.0.24 - 2023-08-12

### Changed

- Update dependencies.
- **general-mq/broker/coremgr/sdk**: Provides `persistent` options for AMQP.

## 0.0.23 - 2023-08-11

### Changed

- Update dependencies.
- **documentation**
    - Add the cross platform compilation chapter.
    - Add IDE configuration examples.
    - Add Go projects.

### Fixed

- Fix bugs that init flow does not apply default configurations for JSON5.
- **general-mq**: Use **persistent** delivery mode when sending data with reliable queues.
- **sdk**: Fix `mq` examples in docs.

## 0.0.22 - 2023-08-04

### Fixed

- **broker**: Fix the ApplicationMgr/NetworkMgr name from **code** instead of **name**.

## 0.0.21 - 2023-08-04

### Changed

- Update dependencies.
- **documentation**: Add `rustfmt` section.

### Fixed

- **broker**: Fix init flow for adding ApplicationMgr/NetworkMgr.
    - When adding a new instance, it causes other instances in the cluster to re-create ApplicationMgrs/NetworkMgrs.
    - The root cause is that it uses broadcast control channel to init ApplicationMgrs/NetworkMgrs.
- **broker**, **sdk**: Fix shared connection management for queues.
    - To lock the connection mutex after allocating `Connection`s.

## 0.0.20 - 2023-07-28

### Changed

- Update dependencies.
- **sdk**: Add example code in Rust doc for auth middleware.

## 0.0.19 - 2023-07-23

### Changed

- Update dependencies.

### Fixed

- **general-mq**: Fix bugs of establishing AMQP/MQTT connections after `connect()`.

## 0.0.18 - 2023-07-21

### Changed

- Update Rust to 1.71.0 with GitHub Actions runner image 20230716.1.1.
- Update action versions for GitHub CI.
- Update dependencies.
- **auth**: Update jquery and bootstrap version for default templates.

## 0.0.17 - 2023-07-14

### Changed

- Update dependencies.
- **coremgr-cli**: Print latency with stderr for using pipes to process JSON output more convinient.

### Fixed

- Fix bugs of the example JSON5 configuration file.

## 0.0.16 - 2023-07-07

### Changed

- Update dependencies.

### Fixed

- Update `sqlx` to 0.7.0 to solve CVE issues.
- Use Ubuntu-20.04 to release binary for GLIBC compatibility on older OS distributions.

## 0.0.15 - 2023-06-30

### Changed

- Update Rust to 1.70.0 with GitHub Actions runner image 20230619.1.0.
- Update Docker images with alpine-3.17.4.
- Update dependencies.
- **broker**: Force convert host name to lowercase when using `PATCH /appplication` or `PATCH /network`.
- **coremgr**: Modify test cases for RabbitMQ 3.12.

## 0.0.14 - 2023-06-04

### Added

- **broker**: Add network control messages for operating devices.
- **coremgr**: Add network control message queue support including permissions and stats.
- **sdk**: Add network control message support in `NetworkMgr`.
- **sdk**: Add HTTP client to handle request retrying when the access token is expired.
    - Currently we only provide user get/update API utility functions.

### Changed

- **simple-stress**: Add latency statistics for min, 50%, 80%, 90%, 95%, 98%, 99%, max.

### Fixed

- **coremgr**: To fix a bug that creating EMQX network queues with application permissions.

## 0.0.13 - 2023-05-26

### Changed

- Update dependencies.

### Fixed

- **general-mq**: Support **amqps**.

## 0.0.12 - 2023-05-21

### Changed

- **general-mq**: Rename Connection trait to `GmqConnection` and Queue trait to `GmqQueue`.
    - Let `Connection` and `Queue` to be the utility structures.
- Update dependencies.

### Fixed

- **general-mq**: Replace `lapin` by `amqprs`.
    - To avoid locking a connection when creating channels concurrently.
    - To fix memory leak when processing consumer messages.

## 0.0.11 - 2023-05-20

### Fixed

- **coremgr-cli**: Add device changing network or address that should be supported in v0.0.10.
- **coremgr-cli**: Fix login flow.

## 0.0.10 - 2023-05-19

### Added

- **broker**: Add profile for each device.
    - For application servers, they can quickly parse data by profiles instead of maintaining relationships of devices and data format themselves.
    - For the **data** module(s), it (they) can develop rule engines by refering to the profiles.
- **broker**: Support changing network and address for devices.
    - A device can be changed to another network or address like changing network module.

### Changed

- Update dependencies.

### Fixed

- **auth**: Fix authentication and authorization flow by replacing `user_id` with `session_id` to prevent force attack.

## 0.0.9 - 2023-05-12

### Added

- Add `GET /version` API for all services (auth, broker, coremgr, data, router).

### Changed

- Improve integration tests.
    - Merge common test cases of MongoDB/SQLite. This reduces more than 16,000 lines to compile integration tests faster.
    - Add test cases for configurations from command-line arguments (with clap) and environment variables.
- Remove more compiler warning messages.
- Update dependencies.
- **coremgr**: Modify CSV UTF-8 BOM generation.
- **coremgr**: Update `rumqttd` to 0.14.0.

### Fixed

- **broker**: Fix command-line argument that does not support `--broker.api-scopes`.
- **broker**: Fix environment variables prefix from `BROKER_MEMORY_` to `BROKER_CACHE_MEMORY_`
- **coremgr**: Fix integration test that middleware cases cannot be put before API cases.

## 0.0.8 - 2023-04-28

### Changed

- Update Rust to 1.69.0 with GitHub Actions runner image 20230426.1.
- Update dependencies.

## 0.0.7 - 2023-04-21

### Changed

- Update Rust to 1.68.2 with GitHub Actions runner image 20230417.1.
- Replace `async-lock` with `tokio::sync`.
- Update dependencies.

## 0.0.6 - 2023-03-31

### Changed

- Update Rust to 1.68.1 (v0.0.4 uses the old action runner with 1.68.0).
    - With GitHub Actions runner image 20230326.1.
- Update dependencies.

### Fixed

- Update Docker images with alpine-3.17.3.

## 0.0.5 - 2023-03-27

### Changed

- Update dependencies.

### Fixed

- Fix a bug that configurations cannot be modified by environment variables. This is caused by using clap `default_value()`.

## 0.0.4 - 2023-03-24

### Changed

- Update Rust to 1.68.1.
- Update dependencies.

## 0.0.3 - 2023-03-17

### Added

- Add `pull-request` event in the build-test workflow for Pull Requests.

### Changed

- Update dependencies.

## 0.0.2 - 2023-03-10

### Changed

- Rename `sylvia-*` to `sylvia-iot-*`.
- Update dependencies.

## 0.0.1 - 2023-03-05

### Added

- The first release.
