# Configuration

This chapter describes the configuration format and usage of Sylvia-IoT.

Sylvia-IoT supports four sources of configuration, prioritized as follows (from highest to lowest):

- JSON5 configuration file
- Command-line parameters
- Environment variables
- Internal default values (may not exist; if required but not provided, an error message will be
  displayed)

You can refer to
[**the sample JSON5 file**](https://github.com/woofdogtw/sylvia-iot-core/blob/main/files/config.json5.example)
for a complete list of configuration options. This chapter will provide corresponding explanations.
The following conventions apply to the configuration:

- The nested structure in JSON5 is represented using `.` (dot).
- For command-line parameters that encounter nested JSON5, the dot notation is also used.
- For command-line parameters corresponding to camelCase JSON5 properties, they will be written in
  all lowercase or with `-` followed by lowercase. For example:
    - JSON5 property `server.httpPort` corresponds to `--server.httpport`.
    - JSON5 property `broker.mqChannels` corresponds to `--broker.mq-channels`.
- Environment variables are written in all uppercase.
- For environment variables that encounter nested JSON5, `_` (underscore) is used.
- For environment variables corresponding to camelCase JSON5 properties, they will be written in all
  uppercase or with `_` (underscore) separating words. For example:
    - JSON5 property `server.httpPort` corresponds to `SERVER_HTTP_PORT`.
    - JSON5 property `broker.mqChannels` corresponds to `BROKER_MQCHANNELS`.

Here are the complete table explanations:

> If marked with **Refer to example**, it means that the sample JSON5 is provided or you can use
  the CLI **help** command to view the supported options.

## Common Settings

| JSON5                    | CLI Parameters           | Environment Variables      | Default | Description |
| -                        | -                        | -                          | -       | - |
| log.level                | log.level                | LOG_LEVEL                  | info    | Log level. Refer to example |
| log.style                | log.style                | LOG_STYLE                  | json    | Log style. Refer to example |
| log.filter               | log.filter               | LOG_FILTER                 |         | Log filter. Replaces `log.level` |
| server.httpPort          | log.httpport             | SERVER_HTTP_PORT           | 1080    | HTTP listening port |
| server.httpsPort         | log.httpsport            | SERVER_HTTPS_PORT          | 1443    | HTTPS listening port |
| server.cacertFile        | log.cacertfile           | SERVER_CACERT_FILE         |         | HTTPS root certificate file location |
| server.certFile          | log.certfile             | SERVER_CERT_FILE           |         | HTTPS certificate file location |
| server.keyFile           | log.keyfile              | SERVER_KEY_FILE            |         | HTTPS private key file location |
| server.staticPath        | log.static               | SERVER_STATIC_PATH         |         | Static files directory location |
| client.connectTimeout    | client.connecttimeout    | CLIENT_CONNECT_TIMEOUT     | 10000   | Connection timeout (milliseconds) of HTTP and message queue clients |
| client.readTimeout       | client.readtimeout       | CLIENT_READ_TIMEOUT        | 30000   | Idle timeout (milliseconds) between two reads of HTTP clients |
| client.cacertFile        | client.cacertfile        | CLIENT_CACERT_FILE         |         | CA certificate file location trusted by HTTP and message queue clients |
| client.insecure          | client.insecure          | CLIENT_INSECURE            | false   | Skip server certificate verification of HTTP and message queue clients |
| telemetry.endpoint       | telemetry.endpoint       | TELEMETRY_ENDPOINT         |         | OTLP HTTP endpoint to export spans |
| telemetry.apiSampleRatio | telemetry.apisampleratio | TELEMETRY_API_SAMPLE_RATIO | 1.0     | Sampling ratio of HTTP request spans |
| telemetry.mqSampleRatio  | telemetry.mqsampleratio  | TELEMETRY_MQ_SAMPLE_RATIO  | 0.01    | Sampling ratio of message queue spans |
| telemetry.mqPropagation  | telemetry.mqpropagation  | TELEMETRY_MQ_PROPAGATION   | true    | Propagate the trace context with message queue headers |

### Detailed Explanation

- Root certificate is not currently used.
- Both certificate and private key must be used simultaneously to enable HTTPS service.
- `client` applies to the HTTP clients (such as calling auth and broker APIs) and the message queue connections (`amqps` and `mqtts`) of all services.
    - `client.cacertFile` is a PEM file. The certificates are trusted in addition to the system CA certificates. Use this for self-signed certificates.
    - `client.insecure` skips all server certificate verification. **Use this for development and testing only**.
    - Without `client.cacertFile` and `client.insecure`, the clients use their default certificate verification.
- `log.filter` uses the [`EnvFilter` syntax](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html) such as `info,sylvia_iot_broker::libs::mq=debug`. Logs of third-party crates are printed only when `log.filter` is set.
- Logs contain `traceId` and `spanId` (`json`) or ` trace=...` (`log4j`) in spans, so Grafana can link Loki logs and Tempo traces.
- `telemetry` exports spans with OTLP over HTTP (such as Grafana Alloy or Tempo on port 4318). Spans are not exported without `telemetry.endpoint`.
    - HTTP requests and message queue messages use separate sampling ratios (0.0 to 1.0). Spans continue the sampling decisions of the traces from other services.
    - `telemetry.mqPropagation` adds the W3C `traceparent` header to messages (AMQP headers or MQTT 5 user properties) so traces continue across services.
- Administrators can read and change `logFilter`, `apiSampleRatio`, `mqSampleRatio` and `mqPropagation` of a running process with `GET/PATCH /telemetry`. Like `/metrics`, there is one per process, so all services of a composite binary (`sylvia-iot-core`, router) share the same settings. Changes apply only to the process that receives the request and are lost after restarting.

## API Scopes

All APIs require access through registered clients and access tokens. Each token is associated with
a specific client, and only authorized clients can access the APIs.

When a particular API is configured with `apiScopes` settings, the access token must include the
relevant scopes enabled by the client during registration and authorized by the user to access that
API.

Both command-line parameters and environment variables should be provided as JSON strings. For
example:
```
--auth.api-scopes='{"auth.tokeninfo.get":[]}'
```

You can define custom scope names and apply them to various API scopes. You can refer to the example
provided in the **Authentication Service** section for more details.

## Authentication Service (auth)

| JSON5                         | CLI Parameters                  | Environment Variables           | Default                   | Description |
| -                             | -                               | -                               | -                         | - |
| auth.db.engine                | auth.db.engine                  | AUTH_DB_ENGINE                  | sqlite                    | Database type |
| auth.db.mongodb.url           | auth.db.mongodb.url             | AUTH_DB_MONGODB_URL             | mongodb://localhost:27017 | MongoDB connection URL |
| auth.db.mongodb.database      | auth.db.mongodb.database        | AUTH_DB_MONGODB_DATABASE        | auth                      | MongoDB database name |
| auth.db.mongodb.poolSize      | auth.db.mongodb.poolsize        | AUTH_DB_MONGODB_POOLSIZE        |                           | Maximum number of MongoDB connections |
| auth.db.sqlite.path           | auth.db.sqlite.path             | AUTH_DB_SQLITE_PATH             | auth.db                   | SQLite file location |
| auth.templates.login          | auth.templates                  | AUTH_TEMPLATES                  |                           | Login page template file location |
| auth.templates.grant          | auth.templates                  | AUTH_TEMPLATES                  |                           | Authorization page template file location |
| auth.templates.signup         | auth.templates                  | AUTH_TEMPLATES                  |                           | Sign-up page template file location |
| auth.apiScopes                | auth.api-scopes                 | AUTH_API_SCOPES                 |                           | API scope settings |
| auth.unverifiedUser.retention | auth.unverified-user.retention  | AUTH_UNVERIFIED_USER_RETENTION  | 2592000                   | Seconds to keep expired unverified users before deleting them |
| auth.unverifiedUser.interval  | auth.unverified-user.interval   | AUTH_UNVERIFIED_USER_INTERVAL   | 3600                      | Seconds between checks of expired unverified users |
| auth.login.trustedProxies     | auth.login.trusted-proxies      | AUTH_LOGIN_TRUSTED_PROXIES      |                           | Trusted reverse proxies |
| auth.login.accountMaxFailures | auth.login.account-max-failures | AUTH_LOGIN_ACCOUNT_MAX_FAILURES | 5                         | Consecutive failures to lock an account, 0 to disable |
| auth.login.ipMaxAttempts      | auth.login.ip-max-attempts      | AUTH_LOGIN_IP_MAX_ATTEMPTS      | 20                        | Maximum attempts of one IP address per minute, 0 to disable |
| auth.selfDev                  | auth.self-dev                   | AUTH_SELF_DEV                   | false                     | Users can add or remove the `dev` role of themselves |
| auth.signUp.enabled           | auth.sign-up.enabled            | AUTH_SIGN_UP_ENABLED            | false                     | Users can create accounts on the sign-up page |
| auth.signUp.autoVerify        | auth.sign-up.auto-verify        | AUTH_SIGN_UP_AUTO_VERIFY        | false                     | Create verified users when signing up |
| auth.signUp.expires           | auth.sign-up.expires            | AUTH_SIGN_UP_EXPIRES            | 3600                      | Seconds before an unverified user expires |
| auth.signUp.maxPending        | auth.sign-up.max-pending        | AUTH_SIGN_UP_MAX_PENDING        | 1000                      | Maximum unverified users to accept sign-ups, 0 to disable |
| auth.signUp.ipMaxAttempts     | auth.sign-up.ip-max-attempts    | AUTH_SIGN_UP_IP_MAX_ATTEMPTS    | 5                         | Maximum sign-ups of one IP address per minute, 0 to disable |
| auth.signUp.maxAttempts       | auth.sign-up.max-attempts       | AUTH_SIGN_UP_MAX_ATTEMPTS       | 60                        | Maximum sign-ups of all IP addresses per minute, 0 to disable |
| auth.oidc.{id}.name           | auth.oidc                       | AUTH_OIDC                       | provider ID               | Provider name on the login page |
| auth.oidc.{id}.issuer         | auth.oidc                       | AUTH_OIDC                       |                           | Issuer URL to discover endpoints |
| auth.oidc.{id}.clientId       | auth.oidc                       | AUTH_OIDC                       |                           | Client ID registered at the provider |
| auth.oidc.{id}.clientSecret   | auth.oidc                       | AUTH_OIDC                       |                           | Client secret registered at the provider |
| auth.oidc.{id}.redirectUri    | auth.oidc                       | AUTH_OIDC                       |                           | Callback URL registered at the provider |
| auth.oidc.{id}.autoCreate     | auth.oidc                       | AUTH_OIDC                       | true                      | Create users for new external accounts |
| auth.oidc.{id}.allowedDomains | auth.oidc                       | AUTH_OIDC                       |                           | Domains of verified emails to accept |

### Detailed Explanation

- Templates:
    - These are the web pages required for the OAuth2 authorization code grant flow.
      **sylvia-iot-auth** provides default pages, but Sylvia-IoT allows you to customize web pages
      to match your own style.
    - The templates use the Jinja2 format (dependent on the [**tera**](https://tera.netlify.app/)
      package).
    - Both command-line parameters and environment variables should use JSON strings. For example:
        ```
        --auth.templates='{"login":"xxx"}'
        ```
    - For more details, please refer to [**OAuth2 Authentication**](../dev/oauth2.md).
- Unverified users:
    - Users created with `expiredAt` are unverified until they are verified. Unverified users cannot
      log in.
    - Unverified users whose `expiredAt` is older than `retention` seconds are deleted with their
      clients, tokens and login sessions. The check runs every `interval` seconds.
- Login limits:
    - An account is locked after `accountMaxFailures` (default 5) consecutive failures. The lock
      time starts from 1 minute and doubles for each further failure, up to 1 hour. A successful
      login clears the failures.
    - One IP address can try at most `ipMaxAttempts` (default 20) times per minute.
    - Set `accountMaxFailures` or `ipMaxAttempts` to 0 to disable the limit.
    - The login page shows "too many attempts" with **429 Too Many Requests** when the limit is
      reached, whether the account exists or not. Custom login templates can show the `error`
      variable.
    - The counters are kept in memory of each instance.
- Self-service `dev` role:
    - When `selfDev` is **true**, users can add or remove the `dev` role of themselves with
      `PATCH /api/v1/user`. The `dev` role lets users create and manage their own OAuth2 clients.
    - Enable it only when you accept the phishing risk: developers can create clients with any
      names, and the authorization page shows the client name.
    - Removing the `dev` role keeps the clients of the user, but the user cannot manage them.
- Sign-up:
    - When `signUp.enabled` is **true**, the login page shows a "Sign up" link and users can create
      accounts on the sign-up page. Users created by signing up have no roles.
    - When `signUp.autoVerify` is **true**, users can log in after signing up. Otherwise, users are
      unverified and expire after `signUp.expires` seconds. Administrators, managers or services
      verify them with `PATCH /api/v1/user/{userId}`, even after they expire, until the cleanup of
      unverified users deletes them.
    - Sign-ups are rejected with **429 Too Many Requests** when unverified users reach
      `signUp.maxPending` (only when `autoVerify` is **false**), or when one IP address or all IP
      addresses exceed the limits per minute. The limits are checked before hashing passwords.
    - `signUp.maxPending` counts all unverified users, including the expired ones that are not
      deleted yet, so it bounds the database growth. Delete them or shorten
      `unverifiedUser.retention` to accept sign-ups again sooner.
    - The client IP address follows `login.trustedProxies`. The counters are kept in memory of each
      instance.
- External accounts (OpenID Connect):
    - Each key of `oidc` is a provider ID with lowercase letters, digits or `-`, such as `google`.
      The login page shows a "Log in with {name}" button for each provider.
    - Register a web application client at the provider with the redirect URI
      `SCHEME://SERVER_HOST/auth/oauth2/oidc/{id}/callback`, and set the same `redirectUri`. For
      Google, the `issuer` is `https://accounts.google.com`, and the redirect URI must use HTTPS
      and a public domain name.
    - For Microsoft Entra ID, register a **Web** platform redirect URI and a client secret, and add
      the optional claims `email` and `xms_edov` to the ID token in **Token configuration**. The
      `issuer` is `https://login.microsoftonline.com/{tenant ID}/v2.0` for one organization, or
      `https://login.microsoftonline.com/organizations/v2.0` for all organizations (multi-tenant
      applications). The `tid` claim of the ID token must match its issuer. The email is verified
      when `xms_edov` is **true**, which means the tenant verified the email domain. Use
      `allowedDomains` to accept the domains of your organizations only.
    - Users are identified by the `sub` claim of the provider. When an external account logs in for
      the first time and `autoCreate` is **true**, a verified user is created with the verified email
      (in lowercase) as the account, the `name` claim as the name, no roles and no password.
    - The login is refused when the external account has no verified email, or when the account of
      the email exists. Users are never bound by emails, because the existing account may belong to
      someone else.
    - Set `autoCreate` to **false** to stop creating users. Users created before can still log in.
    - `allowedDomains` limits the domains of verified emails on every login. For example,
      `["gmail.com"]` accepts personal Gmail accounts only. Empty or not set accepts all domains.
    - Users without passwords cannot log in with passwords. Users can set their passwords with
      `PATCH /api/v1/user`, and administrators with `PATCH /api/v1/user/{userId}`.
    - The server connects to the provider to discover endpoints, get keys and exchange codes, with
      the system CA certificates. Redirections to providers of one IP address are limited by
      `login.ipMaxAttempts`.
    - The client ID and secret are sent with HTTP Basic authentication. When they need URL encoding,
      such as secrets with `~`, they are sent in the request body if the provider supports
      `client_secret_post`.
    - Both command-line parameters and environment variables should use JSON strings. For example:
```
        --auth.oidc='{"google":{"name":"Google","issuer":"https://accounts.google.com","clientId":"xxx","clientSecret":"xxx","redirectUri":"https://iot.example.com/auth/oauth2/oidc/google/callback","allowedDomains":["gmail.com"]},"microsoft":{"name":"Microsoft","issuer":"https://login.microsoftonline.com/organizations/v2.0","clientId":"xxx","clientSecret":"xxx","redirectUri":"https://iot.example.com/auth/oauth2/oidc/microsoft/callback","allowedDomains":["example.com"]}}'
```
- Trusted proxies:
    - IP addresses or CIDR networks of reverse proxies, such as `["10.0.0.0/8", "127.0.0.1"]`.
    - The client IP address is read from `X-Forwarded-For` only when the request comes from a
      trusted proxy. Otherwise, the peer address is used.
    - Both command-line parameters and environment variables should use JSON strings. For example:
        ```
        --auth.login.trusted-proxies='["10.0.0.0/8"]'
        ```
- API scopes
    - The **auth** module provides the following scopes that can be configured for corresponding
      APIs to limit the scope of access for clients:
        - `auth.tokeninfo.get`: Authorize clients to read token data.
            - `GET /api/v1/auth/tokeninfo`
        - `auth.logout.post`: Authorize clients to log out tokens.
            - `POST /auth/api/v1/auth/logout`
        - `user.get`: Authorize clients to access current user's profile data.
            - `GET /api/v1/user`
        - `user.path`: Authorize clients to modify current user's profile data.
            - `PATCH /api/v1/user`
        - `user.get.admin`: Authorize clients to access data of all system users.
            - `GET /api/v1/user/count`
            - `GET /api/v1/user/list`
            - `GET /api/v1/user/{userId}`
        - `user.post.admin`: Authorize clients to create new users in the system.
            - `POST /api/v1/user`
        - `user.patch.admin`: Authorize clients to modify data of any system user.
            - `PATCH /api/v1/user/{userId}`
        - `user.delete.admin`: Authorize clients to delete data of any system user.
            - `DELETE /api/v1/user/{userId}`
        - `client.get`: Authorize clients to access data of all system clients.
            - `GET /api/v1/client/count`
            - `GET /api/v1/client/list`
            - `GET /api/v1/client/{clientId}`
        - `client.post`: Authorize clients to create new clients in the system.
            - `POST /api/v1/client`
        - `client.patch`: Authorize clients to modify data of any system client.
            - `PATCH /api/v1/client/{clientId}`
        - `client.delete`: Authorize clients to delete data of any system client.
            - `DELETE /api/v1/client/{clientId}`
        - `client.delete.user`: Authorize clients to delete all clients of any system user.
            - `DELETE /api/v1/client/user/{userId}`
    - For example, in your service, you define the following scopes:
        - `api.admin`: Only authorize the removal of all clients of a user.
        - `api.rw`: Allow read and write access to all APIs except
          `DELETE /api/v1/client/user/{userId}`.
        - `api.readonly`： Only allow access to GET APIs.
        - Allow access to token data and log out actions for all clients.
        ```
        "auth": {
            ...
            "apiScopes": {
                "auth.tokeninfo.get": [],
                "auth.logout.post": [],
                "user.get": ["api.rw", "api.readonly"],
                "user.patch": ["api.rw"],
                "user.post.admin": ["api.rw"],
                "user.get.admin": ["api.rw", "api.readonly"],
                "user.patch.admin": ["api.rw"],
                "user.delete.admin": ["api.rw"],
                "client.post": ["api.rw"],
                "client.get": ["api.rw", "api.readonly"],
                "client.patch": ["api.rw"],
                "client.delete": ["api.rw"],
                "client.delete.user": ["api.admin"],
            },
            ...
        }
        ```
        - In this example, registered clients can freely select these three scopes. Subsequently,
          users will be informed of this information on the authorization page and decide whether to
          grant authorization to the client.

## Message Broker Service (broker)

| JSON5                                     | CLI Parameters                            | Environment Variables                     | Default                       | Description |
| -                                         | -                                         | -                                         | -                             | - |
| broker.auth                               | broker.auth                               | BROKER_AUTH                               | http://localhost:1080/auth    | Authentication service URL |
| broker.db.engine                          | broker.db.engine                          | BROKER_DB_ENGINE                          | sqlite                        | Database type |
| broker.db.mongodb.url                     | broker.db.mongodb.url                     | BROKER_DB_MONGODB_URL                     | mongodb://localhost:27017     | MongoDB connection URL |
| broker.db.mongodb.database                | broker.db.mongodb.database                | BROKER_DB_MONGODB_DATABASE                | auth                          | MongoDB database name |
| broker.db.mongodb.poolSize                | broker.db.mongodb.poolsize                | BROKER_DB_MONGODB_POOLSIZE                |                               | Maximum number of MongoDB connections |
| broker.db.sqlite.path                     | broker.db.sqlite.path                     | BROKER_DB_SQLITE_PATH                     | auth.db                       | SQLite file location |
| broker.cache.engine                       | broker.cache.engine                       | BROKER_CACHE_ENGINE                       | none                          | Cache type |
| broker.cache.memory.device                | broker.cache.memory.device                | BROKER_CACHE_MEMORY_DEVICE                | 1,000,000                     | Memory cache size for devices |
| broker.cache.memory.deviceRoute           | broker.cache.memory.device-route          | BROKER_CACHE_MEMORY_DEVICE_ROUTE          | 1,000,000                     | Memory cache size for device routes |
| broker.cache.memory.networkRoute          | broker.cache.memory.network-route         | BROKER_CACHE_MEMORY_NETWORK_ROUTE         | 1,000,000                     | Memory cache size for network routes |
| broker.mq.prefetch                        | broker.mq.prefetch                        | BROKER_MQ_PREFETCH                        | 100                           | Maximum number of AMQP/MQTT consumers |
| broker.mq.persistent                      | broker.mq.persistent                      | BROKER_MQ_PERSISTENT                      | false                         | Persistent message delivery for AMQP producers |
| broker.mq.sharedPrefix                    | broker.mq.sharedprefix                    | BROKER_MQ_SHAREDPREFIX                    | $share/sylvia-iot-broker/     | MQTT shared subscription prefix |
| broker.mqChannels.unit.url                | broker.mq-channels.unit.url               | BROKER_MQCHANNELS_UNIT_URL                | amqp://localhost              | Unit control message host |
| broker.mqChannels.unit.prefetch           | broker.mq-channels.unit.prefetch          | BROKER_MQCHANNELS_UNIT_PREFETCH           | 100                           | Maximum number of AMQP/MQTT consumers for unit control messages |
| broker.mqChannels.application.url         | broker.mq-channels.application.url        | BROKER_MQCHANNELS_APPLICATION_URL         | amqp://localhost              | Application control message host |
| broker.mqChannels.application.prefetch    | broker.mq-channels.application.prefetch   | BROKER_MQCHANNELS_APPLICATION_PREFETCH    | 100                           | Maximum number of AMQP/MQTT consumers for application control messages |
| broker.mqChannels.network.url             | broker.mq-channels.network.url            | BROKER_MQCHANNELS_NETWORK_URL             | amqp://localhost              | Network control message host |
| broker.mqChannels.network.prefetch        | broker.mq-channels.network.prefetch       | BROKER_MQCHANNELS_NETWORK_PREFETCH        | 100                           | Maximum number of AMQP/MQTT consumers for network control messages |
| broker.mqChannels.device.url              | broker.mq-channels.device.url             | BROKER_MQCHANNELS_DEVICE_URL              | amqp://localhost              | Device control message host |
| broker.mqChannels.device.prefetch         | broker.mq-channels.device.prefetch        | BROKER_MQCHANNELS_DEVICE_PREFETCH         | 100                           | Maximum number of AMQP/MQTT consumers for device control messages |
| broker.mqChannels.deviceRoute.url         | broker.mq-channels.device-route.url       | BROKER_MQCHANNELS_DEVICE_ROUTE_URL        | amqp://localhost              | Device route control message host |
| broker.mqChannels.deviceRoute.prefetch    | broker.mq-channels.device-route.prefetch  | BROKER_MQCHANNELS_DEVICE_ROUTE_PREFETCH   | 100                           | Maximum number of AMQP/MQTT consumers for device route control messages |
| broker.mqChannels.networkRoute.url        | broker.mq-channels.network-route.url      | BROKER_MQCHANNELS_NETWORK_ROUTE_URL       | amqp://localhost              | Network route control message host |
| broker.mqChannels.networkRoute.prefetch   | broker.mq-channels.network-route.prefetch | BROKER_MQCHANNELS_NETWORK_ROUTE_PREFETCH  | 100                           | Maximum number of AMQP/MQTT consumers for network route control messages |
| broker.mqChannels.data.url                | broker.mq-channels.data.url               | BROKER_MQCHANNELS_DATA_URL                |                               | Data message host |
| broker.mqChannels.data.persistent         | broker.mq-channels.data.persistent        | BROKER_MQCHANNELS_DATA_PERSISTENT         | false                         | Persistent delivery for data messages |
| broker.db.apiScopes                       | broker.api-scopes                         | BROKER_API_SCOPES                         |                               | API scope settings |

### Detailed Explanation

- The purpose of specifying the Authentication Service URL (`broker.auth`) is to verify the
  legitimacy of API calls, including user accounts and clients.

- MQ channels:
    - As the Sylvia-IoT Message Broker Service is a critical module that determines performance,
      many configurations are stored in memory. These configurations need to be propagated to
      various instances of the cluster through **Control Channel Messages** via message queues when
      API changes are made.
        - For relevant details, please refer to the [**Cache**](../arch/cache.md) chapter.
    - **data** represents the **Data Channel Message**, which records all data into the
      **sylvia-iot-data** module.
        - If no parameters are specified (or JSON5 is set to **null**), no data will be stored.
        - For relevant details, please refer to the [**Data Flow**](../arch/flow.md) chapter.
    - **prefetch** is the AMQP prefetch and the MQTT receive maximum, which is the maximum number
      of unacknowledged messages. The MQTT receive maximum is an option of a connection, so
      channels with the same URL and the same prefetch share one connection and the quota, and
      channels with different prefetch values use different connections. The message broker may
      also limit the value, such as `max_inflight` of EMQX.

- API scopes: Please refer to the explanation in the **Authentication Service** section.

## Core Manager Service (coremgr)

| JSON5                                 | CLI Parameters                        | Environment Variables                 | Default                       | Description |
| -                                     | -                                     | -                                     | -                             | - |
| coremgr.auth                          | coremgr.auth                          | COREMGR_AUTH                          | http://localhost:1080/auth    | Authentication service URL |
| coremgr.broker                        | coremgr.broker                        | COREMGR_BROKER                        | http://localhost:2080/broker  | Message broker service URL |
| coremgr.mq.engine.amqp                | coremgr.mq.engine.amqp                | COREMGR_MQ_ENGINE_AMQP                | rabbitmq                      | AMQP type |
| coremgr.mq.engine.mqtt                | coremgr.mq.engine.mqtt                | COREMGR_MQ_ENGINE_MQTT                | emqx                          | MQTT type |
| coremgr.mq.rabbitmq.username          | coremgr.mq.rabbitmq.username          | COREMGR_MQ_RABBITMQ_USERNAME          | guest                         | RabbitMQ administrator account |
| coremgr.mq.rabbitmq.password          | coremgr.mq.rabbitmq.password          | COREMGR_MQ_RABBITMQ_PASSWORD          | guest                         | RabbitMQ administrator password |
| coremgr.mq.rabbitmq.ttl               | coremgr.mq.rabbitmq.ttl               | COREMGR_MQ_RABBITMQ_TTL               |                               | RabbitMQ default message TTL (seconds) |
| coremgr.mq.rabbitmq.length            | coremgr.mq.rabbitmq.length            | COREMGR_MQ_RABBITMQ_LENGTH            |                               | RabbitMQ default maximum number of messages in queues |
| coremgr.mq.rabbitmq.hosts             | coremgr.mq.rabbitmq.hosts             | COREMGR_MQ_RABBITMQ_HOSTS             |                               | RabbitMQ hosts that units can use |
| coremgr.mq.rabbitmq.apiScheme         | coremgr.mq.rabbitmq.apischeme         | COREMGR_MQ_RABBITMQ_APISCHEME         | http                          | RabbitMQ management API scheme (`http` or `https`) |
| coremgr.mq.rabbitmq.apiPort           | coremgr.mq.rabbitmq.apiport           | COREMGR_MQ_RABBITMQ_APIPORT           | 15672                         | RabbitMQ management API port |
| coremgr.mq.emqx.apiKey                | coremgr.mq.emqx.apikey                | COREMGR_MQ_EMQX_APIKEY                |                               | EMQX management API key |
| coremgr.mq.emqx.apiSecret             | coremgr.mq.emqx.apisecret             | COREMGR_MQ_EMQX_APISECRET             |                               | EMQX management API secret |
| coremgr.mq.emqx.hosts                 | coremgr.mq.emqx.hosts                 | COREMGR_MQ_EMQX_HOSTS                 |                               | EMQX hosts that units can use |
| coremgr.mq.emqx.apiScheme             | coremgr.mq.emqx.apischeme             | COREMGR_MQ_EMQX_APISCHEME             | http                          | EMQX management API scheme (`http` or `https`) |
| coremgr.mq.emqx.apiPort               | coremgr.mq.emqx.apiport               | COREMGR_MQ_EMQX_APIPORT               | 18083                         | EMQX management API port |
| coremgr.mq.rumqttd.mqttPort           | coremgr.mq.rumqttd.mqtt-port          | COREMGR_MQ_RUMQTTD_MQTT_PORT          | 1883                          | rumqttd MQTT port |
| coremgr.mq.rumqttd.mqttsPort          | coremgr.mq.rumqttd.mqtts-port         | COREMGR_MQ_RUMQTTD_MQTTS_PORT         | 8883                          | rumqttd MQTTS port |
| coremgr.mq.rumqttd.consolePort        | coremgr.mq.rumqttd.console-port       | COREMGR_MQ_RUMQTTD_CONSOLE_PORT       | 18083                         | rumqttd management API port |
| coremgr.mqChannels.data.url           | coremgr.mq-channels.data.url          | COREMGR_MQCHANNELS_DATA_URL           |                               | Data message host |
| coremgr.mqChannels.data.persistent    | coremgr.mq-channels.data.persistent   | COREMGR_MQCHANNELS_DATA_PERSISTENT    | false                         | Persistent delivery for data messages |

### Detailed Explanation

- Message broker hosts (**hosts**):
    - An array of objects. CLI parameters and environment variables use JSON strings, for example
      `[{"name":"Region 1","host":"rabbitmq.internal","external":"mq.example.com","active":true}]`.
        - **name**: The display name.
        - **host**: The host name or IP address for Sylvia-IoT services to access the message
          broker.
        - **external**: The host name or IP address for developers of units to access the message
          broker. The `hostUri` of applications and networks in coremgr APIs uses this value, and
          `GET /coremgr/api/v1/mq/hosts` lists these values.
        - **active**: `false` means that the host is going to be stopped. New applications and
          networks cannot use this host, and the existing ones are not affected.
    - **host** and **external** must be host names or IP addresses without schemes, ports or paths,
      and each of them must be unique. The service will not start with invalid hosts or invalid
      JSON strings.
    - The scheme and the port of `hostUri` are used for both **host** and **external**, so the
      message broker must use the same scheme (TLS or not) and port internally and externally.
    - If no hosts are specified (or the array is empty), units can use any host, and coremgr sends
      the management account to the host that units specify. **Please specify hosts for public
      services.**
- EMQX:
    - We recommend EMQX 6.3.0 or above. Earlier versions use the `legacy` security profile by
      default, which allows all topics, so units can access topics of other units. For earlier
      versions or the `legacy` profile, set `authorization.no_match = deny` and change the last
      rule of `acl.conf` to `{deny, all}`.
    - `mqtt.max_packet_size` must be less than or equal to 1 MiB (the default).
- MQ channels:
    - **data** represents the **Data Channel Message**.
        - Currently, coremgr supports recording HTTP request content for all API requests except
          GET. Enabling the data channel will record the API usage history.
        - If no parameters are specified (or JSON5 is set to **null**), no data will be stored.

## Core Manager Command-Line Interface (coremgr-cli)

| JSON5                     | CLI Parameters            | Environment Variables     | Default                       | Description |
| -                         | -                         | -                         | -                             | - |
| coremgrCli.auth           | coremgr-cli.auth          | COREMGRCLI_AUTH           | http://localhost:1080/auth    | Authentication service URL |
| coremgrCli.coremgr        | coremgr-cli.coremgr       | COREMGRCLI_COREMGR        | http://localhost:3080/coremgr | Core manager service URL |
| coremgrCli.data           | coremgr-cli.data          | COREMGRCLI_DATA           | http://localhost:4080/data    | Data service URL |
| coremgrCli.clientId       | coremgr-cli.client-id     | COREMGRCLI_CLIENT_ID      |                               | CLI client ID |
| coremgrCli.redirectUri    | coremgr-cli.redirect-uri  | COREMGRCLI_REDIRECT_URI   |                               | CLI client redirect URI |

## Data Service (data)

| JSON5                                 | CLI Parameters                        | Environment Variables                 | Default                       | Description |
| -                                     | -                                     | -                                     | -                             | - |
| data.auth                             | data.auth                             | DATA_AUTH                             | http://localhost:1080/auth    | Authentication service URL |
| data.broker                           | data.broker                           | DATA_BROKER                           | http://localhost:2080/broker  | Message broker service URL |
| data.db.engine                        | data.db.engine                        | DATA_DB_ENGINE                        | sqlite                        | Database type |
| data.db.mongodb.url                   | data.db.mongodb.url                   | DATA_DB_MONGODB_URL                   | mongodb://localhost:27017     | MongoDB connection URL |
| data.db.mongodb.database              | data.db.mongodb.database              | DATA_DB_MONGODB_DATABASE              | data                          | MongoDB database name |
| data.db.mongodb.poolSize              | data.db.mongodb.poolsize              | DATA_DB_MONGODB_POOLSIZE              |                               | Maximum number of MongoDB connections |
| data.db.sqlite.path                   | data.db.sqlite.path                   | DATA_DB_SQLITE_PATH                   | data.db                       | SQLite file location |
| data.mqChannels.broker.url            | data.mq-channels.broker.url           | DATA_MQCHANNELS_BROKER_URL            | amqp://localhost              | Data message host |
| data.mqChannels.broker.prefetch       | data.mq-channels.broker.prefetch      | DATA_MQCHANNELS_BROKER_PREFETCH       | 100                           | Maximum number of AMQP/MQTT consumers for data messages |
| data.mqChannels.broker.sharedPrefix   | data.mq-channels.broker.sharedprefix  | DATA_MQCHANNELS_BROKER_SHAREDPREFIX   | $share/sylvia-iot-data/       | MQTT shared subscription prefix |
| data.mqChannels.coremgr.url           | data.mq-channels.coremgr.url          | DATA_MQCHANNELS_COREMGR_URL           | amqp://localhost              | Data message host |
| data.mqChannels.coremgr.prefetch      | data.mq-channels.coremgr.prefetch     | DATA_MQCHANNELS_COREMGR_PREFETCH      | 100                           | Maximum number of AMQP/MQTT consumers for data messages |
| data.mqChannels.coremgr.sharedPrefix  | data.mq-channels.coremgr.sharedprefix | DATA_MQCHANNELS_COREMGR_SHAREDPREFIX  | $share/sylvia-iot-data/       | MQTT shared subscription prefix |

### Detailed Explanation

- MQ channels:
    - **prefetch**: Please refer to the explanation in the **Message Broker Service** section.
