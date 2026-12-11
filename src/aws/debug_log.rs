//! `--debug <FILE>` (#433): one line per AWS request, for bug reports.
//!
//! When on, `AwsClients` installs [`http_client`] on every `SdkConfig`: the
//! SDK's default HTTPS client wrapped in a connector that writes what was
//! asked where, and how it ended — the operation, the URL (query keys only),
//! the region and service the request was **signed for**, the status, the
//! AWS error code and message, the time taken and the request id. One seam
//! covers every service client, and the STS / SSO / AssumeRole calls behind
//! the credentials too, because they all inherit the config's HTTP client.
//! `AwsClients::build` adds a line per session (profile, region, endpoint),
//! and every status-bar message is copied in as it enters the `M` history
//! (`message`), so an action neboto refuses itself shows up too.
//!
//! **Never written:** credentials, session tokens, signatures, the
//! `Authorization` header (only the region/service of its credential scope
//! is read), any other header value, request bodies, or response bodies
//! beyond an error's code and message. Off unless the flag is given.

use aws_smithy_runtime_api::client::http::{
    http_client_fn, HttpConnector, HttpConnectorFuture, SharedHttpClient, SharedHttpConnector,
};
use aws_smithy_runtime_api::client::orchestrator::{HttpRequest, HttpResponse};
use aws_smithy_types::body::SdkBody;
use aws_smithy_types::byte_stream::ByteStream;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static LOG: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

/// Open (append) the log file and turn logging on for the process. Called
/// once from `main`, before any client is built. The file is created
/// owner-only: it names profiles, accounts (in ARNs) and resource names.
pub fn enable(path: &Path) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    let _ = LOG.set(Mutex::new(file));
    write_line("start", &format!("version={}", env!("CARGO_PKG_VERSION")));
    Ok(())
}

pub fn enabled() -> bool {
    LOG.get().is_some()
}

/// Every line is `<timestamp>  <kind>  <rest>`: the kind (`start`,
/// `session`, `request`, `error`, `ok`) is always the second column, so
/// `grep ' request '` picks one kind out. Request and session lines are
/// `key=value` after their positional prefix; message lines are the
/// message text as shown.
fn write_line(kind: &str, rest: &str) {
    let Some(file) = LOG.get() else { return };
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ");
    if let Ok(mut f) = file.lock() {
        let _ = writeln!(f, "{now}  {kind:<7}  {rest}");
    }
}

/// One line per `AwsClients` build: which credentials and endpoint the
/// requests that follow were made with. With an endpoint it also says
/// whether the dummy `test`/`test` keys or configured ones sign (#426).
pub fn session(
    profile: Option<&str>,
    region: &str,
    endpoint: Option<&str>,
    mock_creds: bool,
    role: Option<(&str, &str)>,
) {
    if !enabled() {
        return;
    }
    let mut line = format!(
        "profile={}  region={region}",
        profile.unwrap_or("(default-chain)")
    );
    if let Some(ep) = endpoint {
        let creds = if mock_creds { "test/test" } else { "configured" };
        line.push_str(&format!("  endpoint={ep}  credentials={creds}"));
    }
    if let Some((account, role)) = role {
        line.push_str(&format!("  assumed-role={account}/{role}"));
    }
    write_line("session", &line);
}

/// A status-bar message as it enters the `M` history (`error` / `ok`), so
/// the log also says why nothing was requested — neboto refuses some
/// actions itself (assuming a role in a suspended account) before any call.
/// Same text the screen shows, which already never carries secret values.
pub fn message(level: &str, text: &str) {
    if enabled() {
        write_line(level, &one_line(text, 500));
    }
}

/// The SDK's default HTTPS client behind the logging connector. Built the
/// way `aws-smithy-runtime`'s `default_https_client` builds it (rustls with
/// aws-lc, native roots — so `SSL_CERT_FILE` still applies — and the proxy
/// read from the environment), since that function isn't public.
pub fn http_client() -> SharedHttpClient {
    use aws_smithy_http_client::proxy::ProxyConfig;
    use aws_smithy_http_client::tls::{rustls_provider::CryptoMode, Provider};
    use aws_smithy_http_client::{Builder, ConnectorBuilder};
    let inner = Builder::new().build_with_connector_fn(|settings, components| {
        let mut conn = ConnectorBuilder::default().tls_provider(Provider::Rustls(CryptoMode::AwsLc));
        conn.set_connector_settings(settings.cloned());
        if let Some(components) = components {
            conn.set_sleep_impl(components.sleep_impl());
        }
        conn.set_proxy_config(Some(ProxyConfig::from_env()));
        conn.build()
    });
    http_client_fn(move |settings, components| {
        use aws_smithy_runtime_api::client::http::HttpClient;
        SharedHttpConnector::new(LoggingConnector {
            inner: inner.http_connector(settings, components),
        })
    })
}

#[derive(Debug)]
struct LoggingConnector {
    inner: SharedHttpConnector,
}

impl HttpConnector for LoggingConnector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let summary = RequestSummary::of(&request);
        let start = Instant::now();
        let fut = self.inner.call(request);
        HttpConnectorFuture::new(async move {
            let result = fut.await;
            let ms = start.elapsed().as_millis();
            match result {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let failure = if status >= 400 {
                        // Error bodies are small: read it for the code and
                        // message, then hand the SDK an identical body.
                        let body = resp.take_body();
                        let bytes = ByteStream::new(body)
                            .collect()
                            .await
                            .map(|b| b.into_bytes())
                            .unwrap_or_default();
                        let parsed = error_of(&resp, &bytes);
                        *resp.body_mut() = SdkBody::from(bytes);
                        Some(parsed)
                    } else {
                        None
                    };
                    let request_id = ["x-amzn-requestid", "x-amz-request-id"]
                        .iter()
                        .find_map(|h| resp.headers().get(*h))
                        .map(str::to_string);
                    write_line("request", &summary.line(&Outcome::Status { status, failure, request_id }, ms));
                    Ok(resp)
                }
                Err(e) => {
                    write_line("request", &summary.line(&Outcome::Transport(error_chain(&e)), ms));
                    Err(e)
                }
            }
        })
    }
}

/// What the log keeps of a request. Built from the request without
/// copying any header value except the credential scope's region/service.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RequestSummary {
    method: String,
    /// Scheme, host, path and the query's **keys** (`?location`,
    /// `?list-type&prefix`) — values (prefixes, continuation tokens) dropped.
    url: String,
    operation: String,
    /// `region/service` from the SigV4 credential scope; `unsigned` if none.
    signed_for: String,
}

enum Outcome {
    Status { status: u16, failure: Option<(Option<String>, String)>, request_id: Option<String> },
    Transport(String),
}

impl RequestSummary {
    fn of(req: &HttpRequest) -> Self {
        let (path, query) = req.uri().split_once('?').unwrap_or((req.uri(), ""));
        let url = format!("{path}{}", query_keys(query));
        let headers = req.headers();
        let operation = if let Some(target) = headers.get("x-amz-target") {
            target.rsplit('.').next().unwrap_or(target).to_string()
        } else if headers.get("smithy-protocol").is_some() {
            path.rsplit('/').next().unwrap_or_default().to_string()
        } else if let Some(action) = req
            .body()
            .bytes()
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(form_action)
        {
            action
        } else if let Some(op) = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("x-id="))
            .filter(|op| !op.is_empty() && op.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            // Some REST calls (S3's ListBuckets, GetObject…) carry the
            // operation name itself as `x-id` — the one query value kept.
            op.to_string()
        } else {
            // REST protocols name the operation by method + path + query
            // keys (`GET /bucket?tagging`), which the URL column shows.
            "-".to_string()
        };
        RequestSummary {
            method: req.method().to_string(),
            url,
            operation,
            signed_for: headers
                .get("authorization")
                .and_then(credential_scope)
                .unwrap_or_else(|| "unsigned".to_string()),
        }
    }

    fn line(&self, outcome: &Outcome, ms: u128) -> String {
        let head = format!(
            "{}  {} {}  signed={}",
            self.operation, self.method, self.url, self.signed_for
        );
        // `key=value` like the session line, so `grep status=4` / `error=`
        // and `awk` work on it; free text is quoted.
        match outcome {
            Outcome::Status { status, failure, request_id } => {
                let mut s = format!("{head}  status={status}");
                if let Some((code, message)) = failure {
                    if let Some(code) = code {
                        s.push_str(&format!("  error={code}"));
                    }
                    if !message.is_empty() {
                        s.push_str(&format!("  message={}", quoted(message)));
                    }
                }
                s.push_str(&format!("  ms={ms}"));
                if let Some(id) = request_id {
                    s.push_str(&format!("  request_id={id}"));
                }
                s
            }
            Outcome::Transport(e) => format!("{head}  transport_error={}  ms={ms}", quoted(e)),
        }
    }
}

/// `"…"` with inner quotes and backslashes escaped, so a value stays one field.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `?a=1&b` → `?a&b`: the keys say which REST operation it was (S3's
/// `?location`, `?tagging`); the values are dropped.
fn query_keys(query: &str) -> String {
    let keys: Vec<&str> = query
        .split('&')
        .map(|kv| kv.split('=').next().unwrap_or_default())
        .filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
        .collect();
    if keys.is_empty() {
        String::new()
    } else {
        format!("?{}", keys.join("&"))
    }
}

/// `Action=` from an awsQuery / EC2 query form body.
fn form_action(body: &str) -> Option<String> {
    body.split('&')
        .find_map(|kv| kv.strip_prefix("Action="))
        .filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_string)
}

/// `region/service` from `AWS4-HMAC-SHA256 Credential=KEY/DATE/REGION/SERVICE/aws4_request, …`.
/// The key id, date and signature are never returned.
fn credential_scope(authorization: &str) -> Option<String> {
    let cred = authorization.split("Credential=").nth(1)?;
    let scope = cred.split([',', ' ']).next()?;
    let mut parts = scope.split('/').skip(2); // key id, date
    let region = parts.next()?;
    let service = parts.next()?;
    Some(format!("{region}/{service}"))
}

/// An error response's code and message: `x-amzn-errortype`, then the body
/// (JSON `__type` / `code`, XML `<Code>`, CBOR decoded to JSON).
fn error_of(resp: &HttpResponse, body: &[u8]) -> (Option<String>, String) {
    let header_code = resp
        .headers()
        .get("x-amzn-errortype")
        .map(|t| t.split(':').next().unwrap_or(t).to_string());
    let text = if resp.headers().get("smithy-protocol").is_some() {
        crate::demo::cbor::to_json(body).unwrap_or_default()
    } else {
        String::from_utf8_lossy(body).into_owned()
    };
    let (body_code, message) = parse_error_body(&text);
    let code = header_code.or(body_code);
    (code, one_line(&message, 300))
}

fn parse_error_body(text: &str) -> (Option<String>, String) {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        let code = s("__type")
            .or_else(|| s("code"))
            .or_else(|| s("Code"))
            .map(|c| c.rsplit('#').next().unwrap_or(&c).to_string());
        let message = s("message").or_else(|| s("Message")).unwrap_or_default();
        return (code, message);
    }
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let start = text.find(&open)? + open.len();
        let end = text[start..].find(&format!("</{name}>"))?;
        Some(text[start..start + end].to_string())
    };
    (tag("Code"), tag("Message").unwrap_or_default())
}

fn one_line(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max).collect::<String>())
    } else {
        flat
    }
}

/// A connector error with its sources — the top level alone is often just
/// "io error"; the TLS or DNS reason is further down.
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        let msg = s.to_string();
        if !out.contains(&msg) {
            out.push_str(": ");
            out.push_str(&msg);
        }
        src = s.source();
    }
    one_line(&out, 400)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET_SIG: &str = "deadbeefcafef00d";
    const TOKEN: &str = "IQoJb3JpZ2luX2VjEXAMPLETOKEN";

    fn request(uri: &str, headers: &[(&str, &str)], body: &str) -> HttpRequest {
        let mut req = HttpRequest::new(SdkBody::from(body.to_string()));
        *req.uri_mut() = uri.try_into().expect("uri");
        req.set_method("POST").expect("method");
        for (k, v) in headers {
            req.headers_mut().insert(k.to_string(), v.to_string());
        }
        req
    }

    fn signed(scope: &str) -> String {
        format!(
            "AWS4-HMAC-SHA256 Credential=AKIAEXAMPLEKEYID/20261211/{scope}/aws4_request, \
             SignedHeaders=host;x-amz-date;x-amz-security-token, Signature={SECRET_SIG}"
        )
    }

    #[test]
    fn summary_names_the_operation_per_protocol_and_drops_the_query() {
        let auth = signed("us-east-1/sts");
        let q = RequestSummary::of(&request(
            "https://sts.us-east-1.amazonaws.com/?x=1",
            &[("authorization", &auth), ("x-amz-security-token", TOKEN)],
            "Action=GetCallerIdentity&Version=2011-06-15",
        ));
        assert_eq!(q.operation, "GetCallerIdentity");
        assert_eq!(q.url, "https://sts.us-east-1.amazonaws.com/?x");
        assert_eq!(q.signed_for, "us-east-1/sts");

        let j = RequestSummary::of(&request(
            "https://ecs.cn-north-1.amazonaws.com.cn/",
            &[("x-amz-target", "AmazonEC2ContainerServiceV20141113.ListClusters")],
            "{}",
        ));
        assert_eq!(j.operation, "ListClusters");
        assert_eq!(j.signed_for, "unsigned");

        let s3 = RequestSummary::of(&request("https://s3.amazonaws.com/?x-id=ListBuckets", &[], ""));
        assert_eq!(s3.operation, "ListBuckets");
        let rest = RequestSummary::of(&request("https://s3.amazonaws.com/b/?location", &[], ""));
        assert_eq!((rest.operation.as_str(), rest.url.as_str()), ("-", "https://s3.amazonaws.com/b/?location"));

        let c = RequestSummary::of(&request(
            "https://127.0.0.1:9297/service/CodeBuild_20161006/operation/ListProjects",
            &[("smithy-protocol", "rpc-v2-cbor")],
            "",
        ));
        assert_eq!(c.operation, "ListProjects");
    }

    /// The log line must never carry key material: not the signature, the
    /// session token, the key id, or a request body.
    #[test]
    fn a_logged_line_holds_no_credentials_or_bodies() {
        let auth = signed("cn-north-1/s3");
        let s = RequestSummary::of(&request(
            "https://s3.us-east-1.amazonaws.com/?list-type=2&prefix=payroll%2Fsecret&continuation-token=T0K",
            &[("authorization", &auth), ("x-amz-security-token", TOKEN)],
            "Action=ListBuckets&SecretValue=hunter2",
        ));
        let line = s.line(
            &Outcome::Status {
                status: 400,
                failure: Some((Some("InvalidToken".into()), "The provided \"token\" is malformed".into())),
                request_id: Some("REQ123".into()),
            },
            84,
        );
        assert_eq!(
            line,
            "ListBuckets  POST https://s3.us-east-1.amazonaws.com/?list-type&prefix&continuation-token  signed=cn-north-1/s3  \
             status=400  error=InvalidToken  message=\"The provided \\\"token\\\" is malformed\"  ms=84  request_id=REQ123"
        );
        for leak in [SECRET_SIG, TOKEN, "AKIAEXAMPLEKEYID", "hunter2", "payroll", "T0K"] {
            assert!(!line.contains(leak), "{leak} leaked into {line}");
        }
    }

    #[test]
    fn error_bodies_parse_across_protocols() {
        let (c, m) = parse_error_body(r#"{"__type":"com.amazon#AccessDeniedException","message":"no"}"#);
        assert_eq!((c.as_deref(), m.as_str()), (Some("AccessDeniedException"), "no"));
        let (c, m) = parse_error_body(
            "<ErrorResponse><Error><Code>InvalidClientTokenId</Code><Message>bad\n token</Message></Error></ErrorResponse>",
        );
        assert_eq!((c.as_deref(), one_line(&m, 300).as_str()), (Some("InvalidClientTokenId"), "bad token"));
        assert_eq!(parse_error_body(""), (None, String::new()));
    }

    /// The connector passes the response through untouched — an error body
    /// it read for the log is handed back byte for byte.
    #[tokio::test]
    async fn the_response_reaches_the_sdk_unchanged() {
        #[derive(Debug)]
        struct Canned;
        impl HttpConnector for Canned {
            fn call(&self, _: HttpRequest) -> HttpConnectorFuture {
                let mut resp = HttpResponse::new(
                    403.try_into().expect("status"),
                    SdkBody::from(r#"{"__type":"AccessDenied","message":"nope"}"#),
                );
                resp.headers_mut().insert("x-amzn-requestid", "R1");
                HttpConnectorFuture::ready(Ok(resp))
            }
        }
        let conn = LoggingConnector { inner: SharedHttpConnector::new(Canned) };
        let resp = conn
            .call(request("https://iam.amazonaws.com/", &[], "Action=ListUsers"))
            .await
            .expect("response");
        assert_eq!(resp.status().as_u16(), 403);
        assert_eq!(resp.body().bytes(), Some(&br#"{"__type":"AccessDenied","message":"nope"}"#[..]));
    }
}
