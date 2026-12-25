# 設定檔

本章節描述 Sylvia-IoT 的設定格式和用途。

Sylvia-IoT 的設定支援四種來源，優先權依序為（高到低）：

- JSON5 設定檔
- 命令列參數
- 環境變數
- 內部預設值（不一定存在，如為必填且不提供則會有錯誤訊息）

JSON5 可以參考範例檔案，該檔案提供了完整的設定項目。
本章節將會提供對應的說明。以下為設定的慣例：

- JSON5 的巢狀形式會以 `.` 來表示。
- 命令列參數遇到 JSON5 的巢狀會以 `.` 來表示。
- 命令列參數遇到 JSON5 為駝峰的情形，會以全小寫或是 `-` 尾隨小寫來表示。以下為例子：
    - JSON5 的 `server.httpPort` 對應 `--server.httpport`。
    - JSON5 的 `broker.mqChannels` 對應 `--broker.mq-channels`。
- 環境變數全大寫。
- 環境變數遇到 JSON5 的巢狀會以 `_` 來表示。
- 環境變數遇到 JSON5 為駝峰的情形，會以全大寫或是 `_` 分開來表示。以下為例子：
    - JSON5 的 `server.httpPort` 對應 `SERVER_HTTP_PORT`
    - JSON5 的 `broker.mqChannels` 對應 `BROKER_MQCHANNELS`

接下來是完整的表格說明。

> 如有標示 **參照範例** 表示範例的 JSON5 有提供，或是可以使用 CLI **help** 指令查看支援的選項。

## 共同設定

| JSON5                    | 命令列參數               | 環境變數                   | 預設值 | 說明 |
| -                        | -                        | -                          | -      | - |
| log.level                | log.level                | LOG_LEVEL                  | info   | Log 等級。參照範例 |
| log.style                | log.style                | LOG_STYLE                  | json   | Log 樣式。參照範例 |
| log.filter               | log.filter               | LOG_FILTER                 |        | Log 過濾規則，取代 `log.level` |
| server.httpPort          | log.httpport             | SERVER_HTTP_PORT           | 1080   | HTTP 監聽連接埠 |
| server.httpsPort         | log.httpsport            | SERVER_HTTPS_PORT          | 1443   | HTTPS 監聽連接埠 |
| server.cacertFile        | log.cacertfile           | SERVER_CACERT_FILE         |        | HTTPS 根憑證擋位置 |
| server.certFile          | log.certfile             | SERVER_CERT_FILE           |        | HTTPS 憑證擋位置 |
| server.keyFile           | log.keyfile              | SERVER_KEY_FILE            |        | HTTPS 私鑰位置 |
| server.staticPath        | log.static               | SERVER_STATIC_PATH         |        | 靜態檔案目錄位置 |
| client.connectTimeout    | client.connecttimeout    | CLIENT_CONNECT_TIMEOUT     | 10000  | HTTP 和訊息佇列用戶端的連線逾時（毫秒） |
| client.readTimeout       | client.readtimeout       | CLIENT_READ_TIMEOUT        | 30000  | HTTP 用戶端兩次讀取之間的閒置逾時（毫秒） |
| client.cacertFile        | client.cacertfile        | CLIENT_CACERT_FILE         |        | HTTP 和訊息佇列用戶端信任的 CA 憑證檔位置 |
| client.insecure          | client.insecure          | CLIENT_INSECURE            | false  | HTTP 和訊息佇列用戶端跳過伺服器憑證驗證 |
| telemetry.endpoint       | telemetry.endpoint       | TELEMETRY_ENDPOINT         |        | 匯出 span 的 OTLP HTTP endpoint |
| telemetry.apiSampleRatio | telemetry.apisampleratio | TELEMETRY_API_SAMPLE_RATIO | 1.0    | HTTP 請求 span 的取樣率 |
| telemetry.mqSampleRatio  | telemetry.mqsampleratio  | TELEMETRY_MQ_SAMPLE_RATIO  | 0.01   | 訊息佇列 span 的取樣率 |
| telemetry.mqPropagation  | telemetry.mqpropagation  | TELEMETRY_MQ_PROPAGATION   | true   | 透過訊息佇列的 header 傳遞 trace context |

### 詳細說明

- 目前還未使用根憑證。
- 必須同時使用憑證和私鑰才能啟用 HTTPS 服務。
- `client` 套用在所有服務的 HTTP 用戶端（例如呼叫 auth、broker 的 API）和訊息佇列連線（`amqps`、`mqtts`）。
    - `client.cacertFile` 是 PEM 檔，除了系統的 CA 憑證之外，也信任檔案裡的憑證。用於自簽憑證。
    - `client.insecure` 會跳過所有伺服器憑證的驗證，**只用於開發和測試**。
    - 沒有設定 `client.cacertFile` 和 `client.insecure` 時，用戶端使用預設的憑證驗證方式。
- `log.filter` 使用 [`EnvFilter` 語法](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html)，例如 `info,sylvia_iot_broker::libs::mq=debug`。只有設定 `log.filter` 時才會印出第三方套件的 log。
- 在 span 裡的 log 會帶 `traceId`、`spanId`（`json`）或 ` trace=...`（`log4j`），讓 Grafana 可以在 Loki 的 log 與 Tempo 的 trace 之間互相跳轉。
- `telemetry` 以 OTLP over HTTP 匯出 span（例如 Grafana Alloy 或 Tempo 的 4318 port）。沒有設定 `telemetry.endpoint` 就不會匯出。
    - HTTP 請求與訊息佇列的訊息使用不同的取樣率（0.0 到 1.0）。延續其他服務傳來的 trace 時，沿用原本的取樣決定。
    - `telemetry.mqPropagation` 會在訊息加上 W3C `traceparent` header（AMQP headers 或 MQTT 5 user properties），讓 trace 跨服務延續。
- 管理員可以用 `GET/PATCH /telemetry` 讀取與修改執行中行程的 `logFilter`、`apiSampleRatio`、`mqSampleRatio`、`mqPropagation`。每個行程一個，和 `/metrics` 一樣，合併版（`sylvia-iot-core`、router）的所有服務共用同一份設定。只影響收到請求的行程，重啟後恢復設定值。

## API Scopes

所有的 API 都需要透過在系統註冊的客戶端（client）以及訪問令牌（access token）才能存取。每一個令牌會記錄所屬的客戶端，只有經過授權的客戶端才能存取 API。

當某個 API 對應的 `apiScopes` 的設定被開啟時，除非客戶端在註冊的時候有啟用這些 scope 並被使用者授權，取得的令牌才能存取該 API。

命令列參數和環境變數都要是 JSON string，舉例：
```
--auth.api-scopes='{"auth.tokeninfo.get":[]}'
```

您可以自行定義 scope 名稱，並套用到各個 API scope 中。可以參考下面**認證服務**的範例。

## 認證服務（auth）

| JSON5                         | 命令列參數                      | 環境變數                        | 預設值                    | 說明 |
| -                             | -                               | -                               | -                         | - |
| auth.db.engine                | auth.db.engine                  | AUTH_DB_ENGINE                  | sqlite                    | 使用的資料庫種類 |
| auth.db.mongodb.url           | auth.db.mongodb.url             | AUTH_DB_MONGODB_URL             | mongodb://localhost:27017 | MongoDB 連線的 URL |
| auth.db.mongodb.database      | auth.db.mongodb.database        | AUTH_DB_MONGODB_DATABASE        | auth                      | MongoDB 資料庫名稱 |
| auth.db.mongodb.poolSize      | auth.db.mongodb.poolsize        | AUTH_DB_MONGODB_POOLSIZE        |                           | MongoDB 最大連線數量 |
| auth.db.sqlite.path           | auth.db.sqlite.path             | AUTH_DB_SQLITE_PATH             | auth.db                   | SQLite 檔案位置 |
| auth.templates.login          | auth.templates                  | AUTH_TEMPLATES                  |                           | 登入頁面樣板位址 |
| auth.templates.grant          | auth.templates                  | AUTH_TEMPLATES                  |                           | 授權頁面樣板位址 |
| auth.templates.signup         | auth.templates                  | AUTH_TEMPLATES                  |                           | 註冊頁面樣板位址 |
| auth.apiScopes                | auth.api-scopes                 | AUTH_API_SCOPES                 |                           | API 權限設定 |
| auth.unverifiedUser.retention | auth.unverified-user.retention  | AUTH_UNVERIFIED_USER_RETENTION  | 2592000                   | 過期的未驗證使用者保留多少秒後刪除 |
| auth.unverifiedUser.interval  | auth.unverified-user.interval   | AUTH_UNVERIFIED_USER_INTERVAL   | 3600                      | 檢查過期未驗證使用者的間隔秒數 |
| auth.login.trustedProxies     | auth.login.trusted-proxies      | AUTH_LOGIN_TRUSTED_PROXIES      |                           | 可信任的 reverse proxy |
| auth.login.accountMaxFailures | auth.login.account-max-failures | AUTH_LOGIN_ACCOUNT_MAX_FAILURES | 5                         | 帳號連續失敗幾次後鎖定，0 表示關閉 |
| auth.login.ipMaxAttempts      | auth.login.ip-max-attempts      | AUTH_LOGIN_IP_MAX_ATTEMPTS      | 20                        | 同一 IP 每分鐘最多嘗試次數，0 表示關閉 |
| auth.selfDev                  | auth.self-dev                   | AUTH_SELF_DEV                   | false                     | 使用者可以自行加上或取消 `dev` 角色 |
| auth.signUp.enabled           | auth.sign-up.enabled            | AUTH_SIGN_UP_ENABLED            | false                     | 使用者可以在註冊頁面自行建立帳號 |
| auth.signUp.autoVerify        | auth.sign-up.auto-verify        | AUTH_SIGN_UP_AUTO_VERIFY        | false                     | 註冊時直接建立已驗證的使用者 |
| auth.signUp.expires           | auth.sign-up.expires            | AUTH_SIGN_UP_EXPIRES            | 3600                      | 未驗證使用者多少秒後過期 |
| auth.signUp.maxPending        | auth.sign-up.max-pending        | AUTH_SIGN_UP_MAX_PENDING        | 1000                      | 未驗證使用者達到此數量後拒絕註冊，0 表示關閉 |
| auth.signUp.ipMaxAttempts     | auth.sign-up.ip-max-attempts    | AUTH_SIGN_UP_IP_MAX_ATTEMPTS    | 5                         | 同一 IP 每分鐘最多註冊次數，0 表示關閉 |
| auth.signUp.maxAttempts       | auth.sign-up.max-attempts       | AUTH_SIGN_UP_MAX_ATTEMPTS       | 60                        | 所有 IP 每分鐘最多註冊次數，0 表示關閉 |
| auth.oidc.{id}.name           | auth.oidc                       | AUTH_OIDC                       | provider ID               | 登入頁面上的 provider 名稱 |
| auth.oidc.{id}.issuer         | auth.oidc                       | AUTH_OIDC                       |                           | 用來 discovery 端點的 issuer URL |
| auth.oidc.{id}.clientId       | auth.oidc                       | AUTH_OIDC                       |                           | 在 provider 註冊的 client ID |
| auth.oidc.{id}.clientSecret   | auth.oidc                       | AUTH_OIDC                       |                           | 在 provider 註冊的 client secret |
| auth.oidc.{id}.redirectUri    | auth.oidc                       | AUTH_OIDC                       |                           | 在 provider 註冊的 callback URL |
| auth.oidc.{id}.autoCreate     | auth.oidc                       | AUTH_OIDC                       | true                      | 為新的外部帳號建立使用者 |
| auth.oidc.{id}.allowedDomains | auth.oidc                       | AUTH_OIDC                       |                           | 接受的已驗證 email 網域 |

### 詳細說明

- templates（樣板）
    - 使用 OAuth2 authorization code 授權流程需要使用的網頁。**sylvia-iot-auth** 有提供預設的頁面，而 Sylvia-IoT 允許您自訂符合自己風格的網頁。
    - 樣板使用 Jinja2 格式（相依 [**tera**](https://tera.netlify.app/) 套件）。
    - 命令列參數和環境變數都要用 JSON string，比如
        ```
        --auth.templates='{"login":"xxx"}'
        ```
    - 詳細說明請參考 [**OAuth2 認證**](../dev/oauth2.md)。
- 未驗證的使用者
    - 帶 `expiredAt` 建立的使用者在驗證之前都是未驗證的，不能登入。
    - `expiredAt` 早於 `retention` 秒之前的未驗證使用者，會連同他的 client、令牌和登入 session 一起刪除。每 `interval` 秒檢查一次。
- 登入次數限制
    - 同一帳號連續失敗 `accountMaxFailures` 次（預設 5 次）會被鎖定。鎖定時間從 1 分鐘開始，之後每失敗一次加倍，最長 1 小時。登入成功後歸零。
    - 同一個 IP 每分鐘最多嘗試 `ipMaxAttempts` 次（預設 20 次）。
    - `accountMaxFailures` 或 `ipMaxAttempts` 設為 0 可以關閉該項限制。
    - 超過限制時，不論帳號是否存在，登入頁都會顯示「嘗試次數太多」，並回應 **429 Too Many Requests**。自訂的登入樣板可以顯示 `error` 變數。
    - 計數存放在各 instance 的記憶體。
- 自助 `dev` 角色
    - `selfDev` 為 **true** 時，使用者可以用 `PATCH /api/v1/user` 自行加上或取消 `dev` 角色。`dev` 角色可以建立和管理自己的 OAuth2 client。
    - 只有接受釣魚風險時才打開：開發者可以建立任意名稱的 client，而授權頁面會顯示 client 名稱。
    - 取消 `dev` 角色會保留使用者的 client，只是使用者不能再管理它們。
- 註冊
    - `signUp.enabled` 為 **true** 時，登入頁面會出現「Sign up」連結，使用者可以在註冊頁面自行建立帳號。自行註冊的使用者沒有任何角色。
    - `signUp.autoVerify` 為 **true** 時，註冊完就可以登入；否則使用者是未驗證的，`signUp.expires` 秒後過期，由管理員、manager 或 service 用 `PATCH /api/v1/user/{userId}` 驗證；過期之後、被未驗證使用者的清理刪除之前，仍然可以驗證。
    - 未驗證使用者達到 `signUp.maxPending`（只在 `autoVerify` 為 **false** 時檢查），或同一 IP、所有 IP 超過每分鐘的限制時，註冊會回應 **429 Too Many Requests**。限制在雜湊密碼之前檢查。
    - `signUp.maxPending` 計算所有未驗證使用者，包含已過期但還沒刪除的，所以能限制資料庫的成長。刪除它們或縮短 `unverifiedUser.retention` 可以更快恢復註冊。
    - client 的 IP 依照 `login.trustedProxies` 判斷。計數存放在各 instance 的記憶體。
- 外部帳號（OpenID Connect）
    - `oidc` 的每個 key 是 provider ID，由小寫字母、數字或 `-` 組成，例如 `google`。登入頁面會為每個 provider 顯示「Log in with {name}」按鈕。
    - 在 provider 註冊網頁應用程式的 client，redirect URI 為 `SCHEME://SERVER_HOST/auth/oauth2/oidc/{id}/callback`，`redirectUri` 也設定相同的值。Google 的 `issuer` 是 `https://accounts.google.com`，redirect URI 必須使用 HTTPS 和公開的網域名稱。
    - Microsoft Entra ID 要註冊 **Web** 平台的 redirect URI 和 client secret，並在 **Token configuration** 為 ID token 加上 optional claim `email` 和 `xms_edov`。單一組織的 `issuer` 是 `https://login.microsoftonline.com/{tenant ID}/v2.0`，所有組織（多租戶應用程式）則是 `https://login.microsoftonline.com/organizations/v2.0`，ID token 的 `tid` claim 必須符合它的 issuer。`xms_edov` 為 **true** 表示 tenant 驗證過 email 的網域，email 才視為已驗證。請用 `allowedDomains` 只接受自己組織的網域。
    - 使用者以 provider 的 `sub` claim 識別。外部帳號第一次登入且 `autoCreate` 為 **true** 時，會建立已驗證的使用者：帳號是已驗證的 email（小寫），名稱取 `name` claim，沒有角色也沒有密碼。
    - 外部帳號沒有已驗證的 email，或 email 對應的帳號已存在時，拒絕登入。絕不用 email 綁定使用者，因為現有的帳號可能屬於別人。
    - `autoCreate` 設為 **false** 會停止建立使用者，之前建立的使用者仍然可以登入。
    - `allowedDomains` 在每次登入時限制已驗證 email 的網域。例如 `["gmail.com"]` 只接受個人的 Gmail 帳號。沒有設定或空陣列表示接受所有網域。
    - 沒有密碼的使用者不能用密碼登入。使用者可以用 `PATCH /api/v1/user` 設定自己的密碼，管理員則用 `PATCH /api/v1/user/{userId}`。
    - 伺服器會連到 provider discovery 端點、取得金鑰和交換 code，使用系統的 CA 憑證。同一 IP 導向 provider 的次數依 `login.ipMaxAttempts` 限制。
    - client ID 和 secret 以 HTTP Basic 認證送出。需要 URL 編碼時（例如含有 `~` 的 secret），若 provider 支援 `client_secret_post`，改放在請求的 body。
    - 命令列參數和環境變數都要用 JSON string，比如
```
        --auth.oidc='{"google":{"name":"Google","issuer":"https://accounts.google.com","clientId":"xxx","clientSecret":"xxx","redirectUri":"https://iot.example.com/auth/oauth2/oidc/google/callback","allowedDomains":["gmail.com"]},"microsoft":{"name":"Microsoft","issuer":"https://login.microsoftonline.com/organizations/v2.0","clientId":"xxx","clientSecret":"xxx","redirectUri":"https://iot.example.com/auth/oauth2/oidc/microsoft/callback","allowedDomains":["example.com"]}}'
```
- 可信任的 proxy
    - reverse proxy 的 IP 位址或 CIDR 網段，例如 `["10.0.0.0/8", "127.0.0.1"]`。
    - 只有來自可信任 proxy 的請求，才會從 `X-Forwarded-For` 取得 client 的 IP，否則使用連線的來源位址。
    - 命令列參數和環境變數都要用 JSON string，比如
        ```
        --auth.login.trusted-proxies='["10.0.0.0/8"]'
        ```
- API scopes
    - **auth** 模組提供了以下幾個 scope 可供設定給對應的 API，限制 client 可以存取的範圍：
        - `auth.tokeninfo.get`: 授權 client 讀取令牌的資料。
            - `GET /api/v1/auth/tokeninfo`
        - `auth.logout.post`: 授權 client 將令牌登出。
            - `POST /auth/api/v1/auth/logout`
        - `user.get`: 授權 client 存取目前使用者的個人資料。
            - `GET /api/v1/user`
        - `user.path`: 授權 client 修改目前使用者的個人資料。
            - `PATCH /api/v1/user`
        - `user.get.admin`: 授權 client 取得系統所有使用者的資料。
            - `GET /api/v1/user/count`
            - `GET /api/v1/user/list`
            - `GET /api/v1/user/{userId}`
        - `user.post.admin`: 授權 client 在系統建立新的使用者。
            - `POST /api/v1/user`
        - `user.patch.admin`: 授權 client 修改系統任意使用者的資料。
            - `PATCH /api/v1/user/{userId}`
        - `user.delete.admin`: 授權 client 刪除系統任意使用者的資料。
            - `DELETE /api/v1/user/{userId}`
        - `client.get`: 授權 client 存取得系統所有客戶端資料。
            - `GET /api/v1/client/count`
            - `GET /api/v1/client/list`
            - `GET /api/v1/client/{clientId}`
        - `client.post`: 授權 client 在系統建立新的客戶端。
            - `POST /api/v1/client`
        - `client.patch`: 授權 client 修改系統任意客戶端的資料。
            - `PATCH /api/v1/client/{clientId}`
        - `client.delete`: 授權 client 刪除系統任意客戶端的資料。
            - `DELETE /api/v1/client/{clientId}`
        - `client.delete.user`: 授權 client 刪除系統任意使用者的所有客戶端。
            - `DELETE /api/v1/client/user/{userId}`
    - 舉例，在您的服務定義如下的 scope：
        - `api.admin`: 僅能授權移除使用者的所有客戶端。
        - `api.rw`: 可以讀寫除了 `DELETE /api/v1/client/user/{userId}` 的所有 API。
        - `api.readonly`： 只能存取 GET API。
        - 取得令牌資料和登出，這兩個動作開放所有客戶端可以使用。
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
        - 以這個例子，註冊的客戶端可以任意勾選這三種 scope。之後使用者會在授權頁面得知這些訊息，並且決定是否授權客戶端。

## 消息代理服務（broker）

| JSON5                                     | 命令列參數                                | 環境變數                                  | 預設值                        | 說明 |
| -                                         | -                                         | -                                         | -                             | - |
| broker.auth                               | broker.auth                               | BROKER_AUTH                               | http://localhost:1080/auth    | 認證服務位址 |
| broker.db.engine                          | broker.db.engine                          | BROKER_DB_ENGINE                          | sqlite                        | 使用的資料庫種類 |
| broker.db.mongodb.url                     | broker.db.mongodb.url                     | BROKER_DB_MONGODB_URL                     | mongodb://localhost:27017     | MongoDB 連線的 URL |
| broker.db.mongodb.database                | broker.db.mongodb.database                | BROKER_DB_MONGODB_DATABASE                | auth                          | MongoDB 資料庫名稱 |
| broker.db.mongodb.poolSize                | broker.db.mongodb.poolsize                | BROKER_DB_MONGODB_POOLSIZE                |                               | MongoDB 最大連線數量 |
| broker.db.sqlite.path                     | broker.db.sqlite.path                     | BROKER_DB_SQLITE_PATH                     | auth.db                       | SQLite 檔案位置 |
| broker.cache.engine                       | broker.cache.engine                       | BROKER_CACHE_ENGINE                       | none                          | 使用的快取種類 |
| broker.cache.memory.device                | broker.cache.memory.device                | BROKER_CACHE_MEMORY_DEVICE                | 1,000,000                     | Memory 對裝置的快取數量 |
| broker.cache.memory.deviceRoute           | broker.cache.memory.device-route          | BROKER_CACHE_MEMORY_DEVICE_ROUTE          | 1,000,000                     | Memory 對裝置路由的快取數量 |
| broker.cache.memory.networkRoute          | broker.cache.memory.network-route         | BROKER_CACHE_MEMORY_NETWORK_ROUTE         | 1,000,000                     | Memory 對網路路由的快取數量 |
| broker.mq.prefetch                        | broker.mq.prefetch                        | BROKER_MQ_PREFETCH                        | 100                           | AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mq.persistent                      | broker.mq.persistent                      | BROKER_MQ_PERSISTENT                      | false                         | AMQP 產生者使用持久性傳送 |
| broker.mq.sharedPrefix                    | broker.mq.sharedprefix                    | BROKER_MQ_SHAREDPREFIX                    | $share/sylvia-iot-broker/     | MQTT shared subscription 的前綴 |
| broker.mqChannels.unit.url                | broker.mq-channels.unit.url               | BROKER_MQCHANNELS_UNIT_URL                | amqp://localhost              | 單位的控制訊息位址 |
| broker.mqChannels.unit.prefetch           | broker.mq-channels.unit.prefetch          | BROKER_MQCHANNELS_UNIT_PREFETCH           | 100                           | 單位的控制訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mqChannels.application.url         | broker.mq-channels.application.url        | BROKER_MQCHANNELS_APPLICATION_URL         | amqp://localhost              | 應用的控制訊息位址 |
| broker.mqChannels.application.prefetch    | broker.mq-channels.application.prefetch   | BROKER_MQCHANNELS_APPLICATION_PREFETCH    | 100                           | 應用的控制訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mqChannels.network.url             | broker.mq-channels.network.url            | BROKER_MQCHANNELS_NETWORK_URL             | amqp://localhost              | 單位的控制訊息位址 |
| broker.mqChannels.network.prefetch        | broker.mq-channels.network.prefetch       | BROKER_MQCHANNELS_NETWORK_PREFETCH        | 100                           | 單位的控制訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mqChannels.device.url              | broker.mq-channels.device.url             | BROKER_MQCHANNELS_DEVICE_URL              | amqp://localhost              | 裝置的控制訊息位址 |
| broker.mqChannels.device.prefetch         | broker.mq-channels.device.prefetch        | BROKER_MQCHANNELS_DEVICE_PREFETCH         | 100                           | 裝置的控制訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mqChannels.deviceRoute.url         | broker.mq-channels.device-route.url       | BROKER_MQCHANNELS_DEVICE_ROUTE_URL        | amqp://localhost              | 裝置路由的控制訊息位址 |
| broker.mqChannels.deviceRoute.prefetch    | broker.mq-channels.device-route.prefetch  | BROKER_MQCHANNELS_DEVICE_ROUTE_PREFETCH   | 100                           | 裝置路由的控制訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mqChannels.networkRoute.url        | broker.mq-channels.network-route.url      | BROKER_MQCHANNELS_NETWORK_ROUTE_URL       | amqp://localhost              | 網路路由的控制訊息位址 |
| broker.mqChannels.networkRoute.prefetch   | broker.mq-channels.network-route.prefetch | BROKER_MQCHANNELS_NETWORK_ROUTE_PREFETCH  | 100                           | 網路路由的控制訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| broker.mqChannels.data.url                | broker.mq-channels.data.url               | BROKER_MQCHANNELS_DATA_URL                |                               | 資料訊息位址 |
| broker.mqChannels.data.persistent         | broker.mq-channels.data.persistent        | BROKER_MQCHANNELS_DATA_PERSISTENT         | false                         | 資料訊息使用持久性傳送 |
| broker.db.apiScopes                       | broker.api-scopes                         | BROKER_API_SCOPES                         |                               | API 權限設定 |

### 詳細說明

- 指定認證服務位址（`broker.auth`）的用意在檢查呼叫 API 的令牌的合法性，包含使用者帳號與客戶端。

- MQ channels:
    - 由於 Sylvia-IoT 訊息代理服務是決定效能的關鍵模組，會將許多設定放在記憶體中。這些設定需要透過 **控制訊息（control channel message）** 將 API 變更的內容透過訊息佇列傳遞到叢集的各個執行個體中。
        - 相關訊息請見 [**快取**](../arch/cache.md) 章節。
    - **data** 是 **資料訊息（data channel message）**，將所有資料記錄到 **sylvia-iot-data** 模組中。
        - 不指定參數（或是 JSON5 設定 **null**）就會不儲存任何資料。
        - 相關訊息請見 [**資料流**](../arch/flow.md) 章節。
    - **prefetch** 是 AMQP 的 prefetch，也是 MQTT 的 receive maximum，代表尚未確認（ack）的訊息數量上限。MQTT 的 receive maximum 是連線的設定，因此相同位址且相同 prefetch 的 channel 會共用同一條連線與額度，prefetch 不同則會使用不同的連線。實際的值也可能受到訊息佇列伺服器的限制，例如 EMQX 的 `max_inflight`。

- API scopes: 請參考**認證服務**的說明。

## 核心管理服務（coremgr）

| JSON5                                 | 命令列參數                            | 環境變數                              | 預設值                        | 說明 |
| -                                     | -                                     | -                                     | -                             | - |
| coremgr.auth                          | coremgr.auth                          | COREMGR_AUTH                          | http://localhost:1080/auth    | 認證服務位址 |
| coremgr.broker                        | coremgr.broker                        | COREMGR_BROKER                        | http://localhost:2080/broker  | 訊息代理服務位址 |
| coremgr.mq.engine.amqp                | coremgr.mq.engine.amqp                | COREMGR_MQ_ENGINE_AMQP                | rabbitmq                      | AMQP 種類 |
| coremgr.mq.engine.mqtt                | coremgr.mq.engine.mqtt                | COREMGR_MQ_ENGINE_MQTT                | emqx                          | MQTT 種類 |
| coremgr.mq.rabbitmq.username          | coremgr.mq.rabbitmq.username          | COREMGR_MQ_RABBITMQ_USERNAME          | guest                         | RabbitMQ 管理者帳號 |
| coremgr.mq.rabbitmq.password          | coremgr.mq.rabbitmq.password          | COREMGR_MQ_RABBITMQ_PASSWORD          | guest                         | RabbitMQ 管理者密碼 |
| coremgr.mq.rabbitmq.ttl               | coremgr.mq.rabbitmq.ttl               | COREMGR_MQ_RABBITMQ_TTL               |                               | RabbitMQ 預設佇列訊息存活長度（秒） |
| coremgr.mq.rabbitmq.length            | coremgr.mq.rabbitmq.length            | COREMGR_MQ_RABBITMQ_LENGTH            |                               | RabbitMQ 預設佇列訊息最多個數 |
| coremgr.mq.rabbitmq.hosts             | coremgr.mq.rabbitmq.hosts             | COREMGR_MQ_RABBITMQ_HOSTS             |                               | unit 可使用的 RabbitMQ 主機 |
| coremgr.mq.rabbitmq.apiScheme         | coremgr.mq.rabbitmq.apischeme         | COREMGR_MQ_RABBITMQ_APISCHEME         | http                          | RabbitMQ 管理 API 的 scheme（`http` 或 `https`） |
| coremgr.mq.rabbitmq.apiPort           | coremgr.mq.rabbitmq.apiport           | COREMGR_MQ_RABBITMQ_APIPORT           | 15672                         | RabbitMQ 管理 API 連接埠 |
| coremgr.mq.emqx.apiKey                | coremgr.mq.emqx.apikey                | COREMGR_MQ_EMQX_APIKEY                |                               | EMQX 管理 API key |
| coremgr.mq.emqx.apiSecret             | coremgr.mq.emqx.apisecret             | COREMGR_MQ_EMQX_APISECRET             |                               | EMQX 管理 API secret |
| coremgr.mq.emqx.hosts                 | coremgr.mq.emqx.hosts                 | COREMGR_MQ_EMQX_HOSTS                 |                               | unit 可使用的 EMQX 主機 |
| coremgr.mq.emqx.apiScheme             | coremgr.mq.emqx.apischeme             | COREMGR_MQ_EMQX_APISCHEME             | http                          | EMQX 管理 API 的 scheme（`http` 或 `https`） |
| coremgr.mq.emqx.apiPort               | coremgr.mq.emqx.apiport               | COREMGR_MQ_EMQX_APIPORT               | 18083                         | EMQX 管理 API 連接埠 |
| coremgr.mq.rumqttd.mqttPort           | coremgr.mq.rumqttd.mqtt-port          | COREMGR_MQ_RUMQTTD_MQTT_PORT          | 1883                          | rumqttd MQTT 連接埠 |
| coremgr.mq.rumqttd.mqttsPort          | coremgr.mq.rumqttd.mqtts-port         | COREMGR_MQ_RUMQTTD_MQTTS_PORT         | 8883                          | rumqttd MQTTS 連接埠 |
| coremgr.mq.rumqttd.consolePort        | coremgr.mq.rumqttd.console-port       | COREMGR_MQ_RUMQTTD_CONSOLE_PORT       | 18083                         | rumqttd 管理 API 連接埠 |
| coremgr.mqChannels.data.url           | coremgr.mq-channels.data.url          | COREMGR_MQCHANNELS_DATA_URL           |                               | 資料訊息位址 |
| coremgr.mqChannels.data.persistent    | coremgr.mq-channels.data.persistent   | COREMGR_MQCHANNELS_DATA_PERSISTENT    | false                         | 資料訊息使用持久性傳送 |

### 詳細說明

- 訊息代理主機（**hosts**）：
    - 物件陣列。CLI 參數和環境變數使用 JSON 字串，例如
      `[{"name":"Region 1","host":"rabbitmq.internal","external":"mq.example.com","active":true}]`。
        - **name**：顯示名稱。
        - **host**：Sylvia-IoT 服務存取訊息代理使用的主機名稱或 IP 位址。
        - **external**：unit 的開發者存取訊息代理使用的主機名稱或 IP 位址。coremgr API 中 application
          和 network 的 `hostUri` 使用這個值，`GET /coremgr/api/v1/mq/hosts` 也會列出這些值。
        - **active**：`false` 表示這台主機即將停用。新的 application 和 network 不能使用這台主機，已經存在的
          不受影響。
    - **host** 和 **external** 只能是主機名稱或 IP 位址，不能包含 scheme、port 或 path，而且各自不能重複。
      主機格式錯誤或 JSON 字串錯誤時，服務不會啟動。
    - `hostUri` 的 scheme 和 port 同時用於 **host** 和 **external**，所以訊息代理內外要使用相同的 scheme
      （是否使用 TLS）和 port。
    - 不指定（或是空陣列）時，unit 可以使用任何主機，coremgr 也會把管理帳號送到 unit 指定的主機。
      **公開的服務請務必設定。**
- EMQX：
    - 建議使用 EMQX 6.3.0 以上的版本。較低版本預設使用 `legacy` 安全設定，允許存取所有 topic，unit 會存取到
      其他 unit 的 topic。使用較低版本或 `legacy` 設定時，請設定 `authorization.no_match = deny`，並把
      `acl.conf` 的最後一條規則改成 `{deny, all}`。
    - `mqtt.max_packet_size` 必須小於或等於 1 MiB（預設值）。
- MQ channels:
    - **data** 是 **資料訊息（data channel message）**
        - 目前 coremgr 支援紀錄 GET API 以外的 HTTP 請求內容，開啟資料通道即可紀錄 API 使用歷程。
        - 不指定參數（或是 JSON5 設定 **null**）就會不儲存任何資料。

## 核心管理服務管理介面（coremgr-cli）

| JSON5                     | 命令列參數                | 環境變數                  | 預設值                        | 說明 |
| -                         | -                         | -                         | -                             | - |
| coremgrCli.auth           | coremgr-cli.auth          | COREMGRCLI_AUTH           | http://localhost:1080/auth    | 認證服務位址 |
| coremgrCli.coremgr        | coremgr-cli.coremgr       | COREMGRCLI_COREMGR        | http://localhost:3080/coremgr | 核心管理服務位址 |
| coremgrCli.data           | coremgr-cli.data          | COREMGRCLI_DATA           | http://localhost:4080/data    | 資料服務位址 |
| coremgrCli.clientId       | coremgr-cli.client-id     | COREMGRCLI_CLIENT_ID      |                               | 命令列客戶端 ID |
| coremgrCli.redirectUri    | coremgr-cli.redirect-uri  | COREMGRCLI_REDIRECT_URI   |                               | 命令列客戶端重轉向網址 |

## 資料服務（data）

| JSON5                                 | 命令列參數                            | 環境變數                              | 預設值                        | 說明 |
| -                                     | -                                     | -                                     | -                             | - |
| data.auth                             | data.auth                             | DATA_AUTH                             | http://localhost:1080/auth    | 認證服務位址 |
| data.broker                           | data.broker                           | DATA_BROKER                           | http://localhost:2080/broker  | 訊息代理服務位址 |
| data.db.engine                        | data.db.engine                        | DATA_DB_ENGINE                        | sqlite                        | 使用的資料庫種類 |
| data.db.mongodb.url                   | data.db.mongodb.url                   | DATA_DB_MONGODB_URL                   | mongodb://localhost:27017     | MongoDB 連線的 URL |
| data.db.mongodb.database              | data.db.mongodb.database              | DATA_DB_MONGODB_DATABASE              | data                          | MongoDB 資料庫名稱 |
| data.db.mongodb.poolSize              | data.db.mongodb.poolsize              | DATA_DB_MONGODB_POOLSIZE              |                               | MongoDB 最大連線數量 |
| data.db.sqlite.path                   | data.db.sqlite.path                   | DATA_DB_SQLITE_PATH                   | data.db                       | SQLite 檔案位置 |
| data.mqChannels.broker.url            | data.mq-channels.broker.url           | DATA_MQCHANNELS_BROKER_URL            | amqp://localhost              | 資料訊息位址 |
| data.mqChannels.broker.prefetch       | data.mq-channels.broker.prefetch      | DATA_MQCHANNELS_BROKER_PREFETCH       | 100                           | 資料訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| data.mqChannels.broker.sharedPrefix   | data.mq-channels.broker.sharedprefix  | DATA_MQCHANNELS_BROKER_SHAREDPREFIX   | $share/sylvia-iot-data/       | MQTT shared subscription 的前綴 |
| data.mqChannels.coremgr.url           | data.mq-channels.coremgr.url          | DATA_MQCHANNELS_COREMGR_URL           | amqp://localhost              | 資料訊息位址 |
| data.mqChannels.coremgr.prefetch      | data.mq-channels.coremgr.prefetch     | DATA_MQCHANNELS_COREMGR_PREFETCH      | 100                           | 資料訊息 AMQP/MQTT 消費者最大同時消費的數量 |
| data.mqChannels.coremgr.sharedPrefix  | data.mq-channels.coremgr.sharedprefix | DATA_MQCHANNELS_COREMGR_SHAREDPREFIX  | $share/sylvia-iot-data/       | MQTT shared subscription 的前綴 |

### 詳細說明

- MQ channels:
    - **prefetch**：請參考**消息代理服務**的說明。
