# OAuth2 Authentication

Sylvia-IoT HTTP APIs require obtaining an access token through OAuth2 for access. The following
scenarios require using OAuth2 authentication and obtaining access tokens:

- Accessing Sylvia-IoT HTTP API.
- Developing network and application services that need to integrate with **sylvia-iot-auth** for
  user account and token authentication.

**sylvia-iot-auth** provides basic login and authorization pages, and this chapter will also
describe how to develop custom pages as needed.

## Before Getting Started

Before proceeding, you need to create the first user account and client. In the
[**Quick Start**](../guide/quick.md) guide, we created the following resources:

- User account: name is **admin**, and the password is **admin**.
- Client: ID is **public**, and the redirect URI is **http://localhost:1080/auth/oauth2/redirect**.

You can use **coremgr-cli** to obtain the token using the above information. If you want to create
your own user account and client, you can do so using the CLI, or you can follow the details below.

- For user accounts, the password is hashed with the **salt** using
  [**PBKDF2**](https://en.wikipedia.org/wiki/PBKDF2)-HMAC-SHA256 with **600000** iterations, in
  `$pbkdf2-sha256$i=600000$[hex-hash]` format. Replace `salt` and `password` with your specified
  salt and hashed password, respectively. Other fields can also be replaced with your specified
  values.
    - Legacy hashes without the prefix (10000 iterations) are still accepted and upgraded after the
      user logs in.
    - The user can log in only when `verifiedAt` is set and the account is neither disabled
      (`disabledAt`) nor expired (`expiredAt`).
- For clients, replace `clientId` and `redirectUri`. The redirect URI should be set to the client's
  address.
  If your service needs to be accessed through **http://localhost** or
  **https://network.example.com**, and it receives the authorization code at the path
  **/network/redirect**, you can set the redirect URI as
  `["http://localhost/network/redirect","https://network.example.com/network/redirect"]`.

## PKCE

All clients must use [**PKCE**](https://www.rfc-editor.org/rfc/rfc7636) (Proof Key for Code
Exchange) with the `S256` method in the authorization code flow, including clients with secrets.
For each login, the client generates a random `code_verifier`, sends its hash `code_challenge` when
starting the flow, and sends the `code_verifier` when exchanging the authorization code for the
token. Someone who steals the authorization code cannot get the token without the `code_verifier`.

- `code_verifier`: 43 to 128 characters of `A-Z`, `a-z`, `0-9`, `-`, `.`, `_` and `~`, such as 32
  random bytes in base64url without padding.
- `code_challenge`: `BASE64URL(SHA256(code_verifier))` without padding.

You can generate them with openssl:

```shell
CODE_VERIFIER=$(openssl rand -base64 32 | tr '+/' '-_' | tr -d '=')
CODE_CHALLENGE=$(printf '%s' "$CODE_VERIFIER" | openssl dgst -sha256 -binary | openssl base64 | tr '+/' '-_' | tr -d '=')
```

The following examples use the values in RFC 7636: the `code_verifier`
`dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk` and the `code_challenge`
`E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM`. Use new values for each login in your applications.

## Using Browser and Curl

Here, we will explain how to log in with your account credentials and obtain a session ID to access
the authorization page and obtain the token. The following examples use the user account and client
created in the [**Quick Start**](../guide/quick.md) guide.

Open your browser and enter the URL `http://localhost:1080/auth/oauth2/auth?response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A1080%2Fauth%2Foauth2%2Fredirect&client_id=public&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256`

Enter your account credentials. If you are redirected to the authorization page, it means you have
successfully logged in. The page will display the API scopes required by this client. If you agree,
click the **Accept** button. After that, the URL in the browser will look like the following (your
content will be slightly different):

```
http://localhost:1080/auth/oauth2/redirect?code=62a801a7d6ceaf2d1018cbac60a6b3d1744295016214bfec6214397d73368278
```

The `code` in the URL is the authorization code. You need to use the curl command within 30 seconds
to obtain the token:

```shell
curl -X POST http://localhost:1080/auth/oauth2/token -d 'grant_type=authorization_code&code=62a801a7d6ceaf2d1018cbac60a6b3d1744295016214bfec6214397d73368278&redirect_uri=http%3A%2F%2Flocalhost%3A1080%2Fauth%2Foauth2%2Fredirect&client_id=public&code_verifier=dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk'
```

If you see the following message, it means you have obtained the token (your content will be
slightly different):

```
{"access_token":"fecc5af17e254e6c5a561b7acc900c8f0449a42e77f07a19261c2e6cff518ec8","refresh_token":"5905fc23f65ca7ed92bc7be74e33fc3e79cd8bce2c9ef2ef1bb368caaf6c07f0","token_type":"bearer","expires_in":3599,"scope":""}
```

## Using Curl

If you want to use the curl command to assist with your program development, you can follow these
steps. First, use the following command to log in and obtain the session ID:

```shell
curl -v -X POST http://localhost:1080/auth/oauth2/login -d 'state=response_type%3Dcode%26client_id%3Dpublic%26redirect_uri%3Dhttp%253A%252F%252Flocalhost%253A1080%252Fauth%252Foauth2%252Fredirect%26code_challenge%3DE9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM%26code_challenge_method%3DS256&account=admin&password=admin'
```

If you see the response like this (your content will be slightly different):

```
< HTTP/1.1 302 Found
< content-length: 0
< access-control-allow-credentials: true
< location: /auth/oauth2/authorize?response_type=code&client_id=public&redirect_uri=http%3A%2F%2Flocalhost%3A1080%2Fauth%2Foauth2%2Fredirect&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&session_id=6643a450b4d678f7d0223fde9e118a2733f1958aa3fc55d616ec278e83d7a06a
< vary: Origin, Access-Control-Request-Method, Access-Control-Request-Headers
< access-control-expose-headers: location
< date: Sat, 15 Jul 2023 04:25:21 GMT
```

Keep the content of `session_id` from the **location** field and use it in the next HTTP request
within 60 seconds:

```shell
curl -v -X POST http://localhost:1080/auth/oauth2/authorize -d 'allow=yes&session_id=6643a450b4d678f7d0223fde9e118a2733f1958aa3fc55d616ec278e83d7a06a&client_id=public&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A1080%2Fauth%2Foauth2%2Fredirect&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256'
```

If you see the response like this (your content will be slightly different):

```
< HTTP/1.1 302 Found
< content-length: 0
< access-control-allow-credentials: true
< location: http://localhost:1080/auth/oauth2/redirect?code=eee02ae34b6c93f955ebf244bccec2b7e6534e1a8dc451a2ed92a790be7b14bb
< vary: Origin, Access-Control-Request-Method, Access-Control-Request-Headers
< access-control-expose-headers: location
< date: Sat, 15 Jul 2023 04:40:36 GMT
```

The `code` in the **location** field is the authorization code. You need to use the curl command
within 30 seconds to obtain the token:

```shell
curl -X POST http://localhost:1080/auth/oauth2/token -d 'grant_type=authorization_code&code=eee02ae34b6c93f955ebf244bccec2b7e6534e1a8dc451a2ed92a790be7b14bb&redirect_uri=http%3A%2F%2Flocalhost%3A1080%2Fauth%2Foauth2%2Fredirect&client_id=public&code_verifier=dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk'
```

If you see the following message, it means you have obtained the token (your content will be
slightly different):

```
{"access_token":"6994982614dc9f6f2bff08169f7636873531686c34c02fbd6bb45655c8f24b13","refresh_token":"387822850a8fa9a474c413b62a17d9f218204ddcaad51ca475448827b83972fe","token_type":"bearer","expires_in":3599,"scope":""}
```

## Authentication Flow Endpoints

Here are the endpoints involved in the OAuth2 authentication flow:

- `GET /auth/oauth2/auth`
    - Verifies the client's basic information and redirects to the next endpoint if successful.
    - Query parameters:
        - `response_type`: Must be `code`.
        - `client_id`: Client identifier.
        - `redirect_uri`: The redirect URI where the authorization code will be received.
        - `scope`: (**Optional**) The requested scope of access.
        - `state`: (**Optional**) Will be included when receiving the authorization code. Generally
          used to retain the previous page information for returning after login.
        - `code_challenge`: The PKCE code challenge.
        - `code_challenge_method`: Must be `S256`.
    - Redirects with the `invalid_request` error if `code_challenge` is missing or
      `code_challenge_method` is not `S256`.
- `GET /auth/oauth2/login`
    - Displays the account login page.
    - Query parameters will be automatically populated from the previous step.
        - `state`: (Auto-generated)
    - Pressing the login button will trigger the next HTTP request.
- `POST /auth/oauth2/login`
    - Logs in with the account username and password and redirects to the next endpoint if
      successful.
    - HTTP body parameters:
        - `account`: Account username. Spaces around it are ignored.
        - `password`: Password.
            - Since plaintext is used, it is recommended to use HTTPS and a trusted browser
              component (webview).
        - `state`: Content of the state from the previous step.
    - Login attempts are limited by account and IP address. The endpoint responds
      `429 Too Many Requests` with the login page when exceeding the limits. See `auth.login` in
      the [**Configuration File**](../guide/configuration.md).
- `GET /auth/oauth2/signup`
    - Displays the sign-up page. Available only when `auth.signUp.enabled` is **true**, and the
      login page shows a "Sign up" link to it.
    - Query parameters:
        - `state`: Content of the state of the login page.
- `POST /auth/oauth2/signup`
    - Creates an account and shows the result on the sign-up page.
    - HTTP body parameters:
        - `account`: Account username. Spaces around it are ignored.
        - `password`: Password.
        - `confirm`: Password again. It must be the same as `password`.
        - `name`: (**Optional**) The display name.
        - `state`: Content of the state of the login page.
    - The account is verified or waits for verification by `auth.signUp.autoVerify`. Sign-ups are
      limited by IP address and the number of unverified users. The endpoint responds
      `429 Too Many Requests` with the sign-up page when exceeding the limits. See `auth.signUp` in
      the [**Configuration File**](../guide/configuration.md).
    - Programs can send `Accept: application/json` to get JSON instead of the page with the same
      status codes:
        - Success: `{"data":{"userId":"...","verified":true}}`. `verified` is **false** when the
          user waits for verification.
        - Failure: `{"error":"invalid_request","error_description":"..."}`, or `error` is
          `temporarily_unavailable` for `429 Too Many Requests`.
- `GET /auth/oauth2/oidc/{provider}`
    - Redirects to the OpenID Connect provider to log in with an external account. Available only
      when `auth.oidc` has providers, and the login page shows a "Log in with ..." button for each
      provider.
    - Query parameters:
        - `state`: Content of the state of the login page.
    - Redirections of one IP address are limited by `auth.login.ipMaxAttempts`. The endpoint
      responds `429 Too Many Requests` with the login page when exceeding the limit, and
      `503 Service Unavailable` with the login page when the provider cannot be connected.
- `GET /auth/oauth2/oidc/{provider}/callback`
    - The provider redirects here after the user logs in. **sylvia-iot-auth** exchanges the code,
      verifies the ID token, and redirects to `GET /auth/oauth2/authorize` like
      `POST /auth/oauth2/login`.
    - Query parameters (from the provider):
        - `state`: The state created by `GET /auth/oauth2/oidc/{provider}`. It is used only once
          within 10 minutes.
        - `code`: The authorization code of the provider.
        - `error`, `error_description`: The error of the provider.
    - Errors are shown on the login page:
        - `401 Unauthorized`: The provider rejects the login or the ID token is invalid.
        - `403 Forbidden`: The email domain is not allowed, the external account is not registered
          (`autoCreate` is **false**), it has no verified email, or the user is not available.
        - `400 Bad Request`: The account of the email exists.
        - `503 Service Unavailable`: The provider cannot be connected.
    - See `auth.oidc` in the [**Configuration File**](../guide/configuration.md).
- `GET /auth/oauth2/authorize`
    - Authenticates the client parameters and session ID, and displays the client's permission
      requirements.
    - Query parameters will be automatically populated from the previous step.
        - (Same as `GET /auth/oauth2/auth`)
        - `session_id`: The session ID for the current login process. Currently reserved for 60
          seconds.
    - Pressing the Allow or Deny button will trigger the next HTTP request.
- `POST /auth/oauth2/authorize`
    - Authenticates the client and generates the authorization code. The endpoint will redirect to
      the address specified by the client whether successful or failed.
    - HTTP body parameters:
        - (Same as `GET /auth/oauth2/authorize` query)
        - `allow`: `yes` indicates approval, while others indicate rejection.
    - Redirect parameters:
        - `code`: The authorization code. This content must be used in the next HTTP request within
          30 seconds.
- `POST /auth/oauth2/token`
    - Authenticates the client information and authorization code, and generates the access token.
    - HTTP body parameters:
        - `grant_type`: `authorization_code`, or `client_credentials` for the client credentials
          grant.
        - `code`: The value of the authorization code. For `authorization_code` only.
        - `redirect_uri`: The redirect URI of the client. For `authorization_code` only.
        - `code_verifier`: The PKCE code verifier of the `code_challenge`. For
          `authorization_code` only.
        - `client_id`: Client identifier. For clients without secrets.
        - `scope`: (**Optional**) The requested scopes of access. For `client_credentials` only.
    - Clients with secrets must use HTTP Basic authentication (`Authorization: Basic` with
      `client_id:client_secret`) instead of `client_id`.
    - The endpoint responds the `invalid_request` error if the `code_verifier` is missing or does
      not match the `code_challenge`.
    - The client credentials grant requires a client with a secret. The token is issued to the
      owner of the client without a refresh token.
    - Response content:
        - `access_token`: The access token to access the Sylvia-IoT HTTP APIs.
        - `refresh_token`: Used to obtain a new token when the access token expires.
        - `token_type`: `bearer`.
        - `expires_in`: Expiration time in seconds.
        - `scope`: Access scope.
- `POST /auth/oauth2/refresh`
    - Obtains a new access token using the refresh token.
    - HTTP body parameters:
        - `grant_type`: Must be `refresh_token`.
        - `refresh_token`: The value of the refresh token.
        - `scope`: (**Optional**) The requested scopes of access.
        - `client_id`: (**Optional**) Client identifier.
    - Response content: Same as the response content of `POST /auth/oauth2/token`.

## Developing Your Own Templates

You can refer to the [**original version**](https://github.com/woofdogtw/sylvia-iot-core/blob/main/sylvia-iot-auth/src/routes/oauth2/template.rs)
of the templates and pay attention to the Jinja2 variables to be preserved within `{{ }}`.

For the account login page, please reserve the following variables:

- `scope_path`: This will determine the endpoint to send the `POST /login` request when the "Login"
  button is clicked.
    - The default for Sylvia-IoT is `SCHEME://SERVER_HOST/auth`, where `SCHEME://SERVER_HOST`
      corresponds to the information from the `GET /auth` endpoint.
- `state`: When `GET /auth` is successful, **sylvia-iot-auth** generates the state content and
  includes it in the template.
- `error`: (optional) The error message such as "too many attempts" when login attempts exceed
  the limits. It is undefined otherwise.
- `signup`: **true** when sign-up is enabled to show the "Sign up" link.
- `state_query`: The URL query string `state=...` of the state for the links such as
  `{{scope_path}}/oauth2/signup?{{state_query}}`.
- `oidc`: The list of OpenID Connect providers with `id` and `name`. Show a link
  `{{scope_path}}/oauth2/oidc/{{provider.id}}?{{state_query}}` for each provider.

For the sign-up page, please reserve the following variables:

- `scope_path`: This will determine the endpoint to send the `POST /signup` request.
- `state` and `state_query`: The same as the login page. Use `state_query` for the link back to
  the login page `{{scope_path}}/oauth2/login?{{state_query}}`.
- `account` and `name`: The submitted values to fill the form again when the sign-up fails.
- `error`: (optional) The error message when the sign-up fails.
- `message`: (optional) The result message when the account is created. Hide the form when it is
  defined.

For the client authorization page, please reserve the following variables:

- `scope_path`: This will determine the endpoint to send the `POST /authorize` request when the
  "Login" button is clicked.
    - The default for Sylvia-IoT is `SCHEME://SERVER_HOST/auth`, where `SCHEME://SERVER_HOST`
      corresponds to the information from the `POST /login` endpoint.
- Other parameters should be referred to as described in the `GET /auth/oauth2/authorize` endpoint
  section.
    - `code_challenge` and `code_challenge_method` must be posted with other parameters. Templates
      of previous versions need to add them.

You can choose to implement the login or authorization web page content and provide the following
parameters in the [**Configuration File**](../guide/configuration.md):

- `auth.templates.login`: The file path to the login page template.
- `auth.templates.grant`: The file path to the authorization page template.
- `auth.templates.signup`: The file path to the sign-up page template.
