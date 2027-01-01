//! Streaming reverse proxy: `/{id}` → the backend MCP for `{id}`.
//!
//! Per request: introspect the bearer at Hydra to get the subject, decrypt the
//! subject's credentials for this MCP, replace any client-supplied copy of
//! those headers with the stored values, and stream the request to the backend
//! and the response back (streamable-HTTP responses can be SSE). The request
//! body is not read until the bearer is accepted, and never held whole, so how
//! large one may be is each backend's decision.
//!
//! No valid bearer gets a 401 with an RFC 9728 `WWW-Authenticate`, which is
//! what starts a client's OAuth flow.

use std::time::Duration;

use axum::body::{Body, HttpBody};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;

use crate::state::AppState;

/// How much of a refused request is read and thrown away before answering:
/// room for a 25 MB attachment as base64.
const DISCARD_BYTES: usize = 40 * 1024 * 1024;
const DISCARD_TIMEOUT: Duration = Duration::from_secs(30);

pub const HOP_BY_HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailers",
    "transfer-encoding",
    "upgrade",
];

pub async fn handle(
    State(state): State<AppState>,
    Path(id): Path<String>,
    method: Method,
    uri: Uri,
    mut headers: HeaderMap,
    body: Body,
) -> Response {
    let Some(mcp) = state.config.mcp(&id) else {
        return refuse(body, (StatusCode::NOT_FOUND, "unknown mcp").into_response()).await;
    };

    let Some(token) = bearer(&headers).map(str::to_owned) else {
        return refuse(body, challenge(&state, &id)).await;
    };
    let sub = match state.hydra.introspect(&token).await {
        Ok(Some(sub)) => sub,
        Ok(None) => return refuse(body, challenge(&state, &id)).await,
        // A 401 would send the client back through OAuth for an outage that a
        // new token cannot fix.
        Err(e) => {
            tracing::error!(error = format!("{e:#}"), "token introspection failed");
            return refuse(body, unavailable("authorization server unavailable")).await;
        }
    };

    let credentials = match mcp.no_auth {
        true => None,
        false => match state.store.get_credentials(&sub, &id).await {
            Ok(credentials) => credentials,
            Err(e) => {
                tracing::error!(error = format!("{e:#}"), mcp = %id, "credential lookup failed");
                return refuse(body, unavailable("credential store unavailable")).await;
            }
        },
    };
    if credentials.is_none() && !mcp.no_auth {
        // Forwarded anyway: the backend answers with its own "not configured"
        // error, which the model can relay to the user.
        tracing::debug!(%sub, mcp = %id, "no credential stored");
    }

    prepare_headers(&mut headers, mcp, credentials.as_ref());

    let url = match uri.query() {
        Some(query) if mcp.backend.contains('?') => format!("{}&{query}", mcp.backend),
        Some(query) => format!("{}?{query}", mcp.backend),
        None => mcp.backend.clone(),
    };
    let mut upstream = match forward(&state.proxy_http, method, url, headers, body).await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(error = %e, mcp = %id, "backend request failed");
            return (StatusCode::BAD_GATEWAY, "backend unavailable").into_response();
        }
    };

    let status = upstream.status();
    let mut resp_headers = std::mem::take(upstream.headers_mut());
    resp_headers.remove(header::CONTENT_LENGTH);
    resp_headers.remove(header::SET_COOKIE);
    for h in HOP_BY_HOP {
        resp_headers.remove(h);
    }
    // The gateway's security headers are set only where a response lacks
    // them, and the backend answers on the gateway's origin.
    for h in [
        header::CONTENT_SECURITY_POLICY,
        header::X_CONTENT_TYPE_OPTIONS,
        header::X_FRAME_OPTIONS,
        header::REFERRER_POLICY,
    ] {
        resp_headers.remove(h);
    }

    let mut out = Response::new(Body::from_stream(upstream.bytes_stream()));
    *out.status_mut() = status;
    *out.headers_mut() = resp_headers;
    out
}

fn prepare_headers(
    headers: &mut HeaderMap,
    mcp: &crate::config::Mcp,
    credentials: Option<&crate::store::CredentialSet>,
) {
    // The session cookie must not reach backends, and a backend's Set-Cookie
    // must not land on the gateway's origin; MCP sessions use `mcp-session-id`.
    headers.remove(header::AUTHORIZATION);
    headers.remove(header::HOST);
    headers.remove(header::COOKIE);
    for h in HOP_BY_HOP {
        headers.remove(h);
    }
    for field in &mcp.fields {
        headers.remove(&field.header);
        let Some(value) = credentials
            .and_then(|c| c.get(&field.id))
            .filter(|v| !v.is_empty())
        else {
            continue;
        };
        match HeaderValue::from_str(value) {
            Ok(mut v) => {
                v.set_sensitive(true);
                headers.insert(field.header.clone(), v);
            }
            Err(_) => tracing::warn!(
                mcp = %mcp.id,
                field = %field.id,
                "stored credential is not a valid header value; skipping"
            ),
        }
    }
}

/// Answer without forwarding, once the client has finished sending or
/// [`DISCARD_BYTES`] have been thrown away. Closing on a client that is still
/// sending resets the connection, and it never sees the 401 that would start
/// its OAuth flow.
async fn refuse(body: Body, response: Response) -> Response {
    let discard = async {
        let mut body = body.into_data_stream();
        let mut left = DISCARD_BYTES;
        while left > 0
            && let Some(Ok(chunk)) = body.next().await
        {
            left = left.saturating_sub(chunk.len());
        }
    };
    let _ = tokio::time::timeout(DISCARD_TIMEOUT, discard).await;
    response
}

/// Send the request on, streaming its body. `Content-Length` goes with it, so a
/// backend can judge the size up front; a request with no body gets none, as
/// an empty stream would be sent chunked.
async fn forward(
    client: &reqwest::Client,
    method: Method,
    url: String,
    headers: HeaderMap,
    body: Body,
) -> reqwest::Result<reqwest::Response> {
    let mut request = client.request(method, url).headers(headers);
    if !body.is_end_stream() {
        request = request.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    request.send().await
}

/// The auth scheme is case-insensitive (RFC 9110 §11.1).
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

fn challenge(state: &AppState, id: &str) -> Response {
    let metadata_url = crate::well_known::metadata_url(state, id);
    (
        StatusCode::UNAUTHORIZED,
        [(
            header::WWW_AUTHENTICATE,
            format!("Bearer resource_metadata=\"{metadata_url}\""),
        )],
    )
        .into_response()
}

fn unavailable(message: &'static str) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::RETRY_AFTER, "5")],
        message,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hivemind_only_receives_the_authenticated_subjects_read_token() {
        let registry = crate::config::load_registry(include_str!("../docs/hivemind.yaml")).unwrap();
        let [mcp] = registry.as_slice() else {
            panic!("expected one entry")
        };
        assert_eq!(mcp.id, "hivemind");
        assert!(!mcp.no_auth);
        assert_eq!(mcp.backend, "http://127.0.0.1:8787/mcp");
        assert_eq!(
            mcp.graphql.as_deref(),
            Some("http://127.0.0.1:8787/graphql")
        );
        assert_eq!(mcp.verify.as_ref().unwrap().query, "{ ready }");
        let key = "x-hivemind-token";
        for token in [
            Some("first"),
            Some("second"),
            None,
            Some(""),
            Some("bad\nvalue"),
        ] {
            let mut headers = auth("Bearer client");
            headers.append(key, HeaderValue::from_static("forged"));
            headers.append(key, HeaderValue::from_static("duplicate"));
            headers.insert(
                "mcp-protocol-version",
                HeaderValue::from_static("2025-06-18"),
            );
            let credentials =
                token.map(|v| crate::store::CredentialSet::from([("token".into(), v.into())]));
            prepare_headers(&mut headers, mcp, credentials.as_ref());
            assert!(!headers.contains_key(header::AUTHORIZATION));
            assert_eq!(headers["mcp-protocol-version"], "2025-06-18");
            if let Some(value @ ("first" | "second")) = token {
                assert_eq!(headers.get_all(key).iter().count(), 1);
                assert_eq!(headers[key], value);
                assert!(headers[key].is_sensitive());
            } else {
                assert!(!headers.contains_key(key));
            }
        }
    }

    fn auth(value: &str) -> HeaderMap {
        HeaderMap::from_iter([(header::AUTHORIZATION, HeaderValue::from_str(value).unwrap())])
    }

    #[test]
    fn reads_the_bearer_token_whatever_the_scheme_case() {
        assert_eq!(bearer(&auth("Bearer abc")), Some("abc"));
        assert_eq!(bearer(&auth("bearer abc")), Some("abc"));
        assert_eq!(bearer(&auth("Basic abc")), None);
        assert_eq!(bearer(&auth("Bearer ")), None);
        assert_eq!(bearer(&HeaderMap::new()), None);
    }

    /// Reports the framing headers it was sent and how much body followed.
    async fn backend() -> String {
        let app = axum::Router::new().fallback(|headers: HeaderMap, body: Body| async move {
            let framing = [header::CONTENT_LENGTH, header::TRANSFER_ENCODING].map(|name| {
                headers
                    .get(name)
                    .map_or("-".to_owned(), |v| v.to_str().unwrap().to_owned())
            });
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            format!("{} {} {}", framing[0], framing[1], body.len())
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    async fn forwarded(method: Method, headers: HeaderMap, body: Body) -> String {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        forward(&client, method, backend().await, headers, body)
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_body_over_axums_default_limit_reaches_the_backend_with_its_length() {
        let size = 3 * 1024 * 1024;
        let headers = HeaderMap::from_iter([(header::CONTENT_LENGTH, HeaderValue::from(size))]);
        assert_eq!(
            forwarded(Method::POST, headers, Body::from(vec![b'a'; size])).await,
            format!("{size} - {size}")
        );
    }

    #[tokio::test]
    async fn a_request_without_a_body_is_forwarded_without_one() {
        assert_eq!(
            forwarded(Method::GET, HeaderMap::new(), Body::empty()).await,
            "- - 0"
        );
    }

    #[tokio::test]
    async fn a_client_still_sending_receives_the_refusal() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let app = axum::Router::new().fallback(|body: Body| async {
            refuse(body, StatusCode::UNAUTHORIZED.into_response()).await
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });

        let size = 8 * 1024 * 1024;
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let head = format!("POST / HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {size}\r\n\r\n");
        client.write_all(head.as_bytes()).await.unwrap();
        client.write_all(&vec![b'a'; size]).await.unwrap();
        let mut status = String::new();
        BufReader::new(client).read_line(&mut status).await.unwrap();
        assert!(status.contains("401"), "{status}");
    }
}
