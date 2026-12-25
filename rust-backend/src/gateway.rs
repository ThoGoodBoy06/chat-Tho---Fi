use super::*;
use axum::{
    body::Body,
    extract::Request,
    middleware::Next,
    response::{IntoResponse, Response as Http},
};
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client},
    rt::{TokioExecutor, TokioIo},
};
pub type Backend = Client<HttpConnector, Body>;
pub fn client() -> Backend {
    Client::builder(TokioExecutor::new()).build_http()
}

pub async fn legacy(State(a): State<Arc<App>>, mut req: Request) -> Http {
    let path = req
        .uri()
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/");
    let Ok(uri) = format!("http://127.0.0.1:{}{}", a.port, path).parse() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    *req.uri_mut() = uri;
    *req.version_mut() = hyper::Version::HTTP_11;
    let upgrade = req
        .headers()
        .get("upgrade")
        .is_some_and(|h| h.as_bytes().eq_ignore_ascii_case(b"websocket"));
    let inbound = upgrade.then(|| hyper::upgrade::on(&mut req));
    let Ok(mut result) = a.client.request(req).await else {
        return fail(StatusCode::BAD_GATEWAY).into_response();
    };
    if let Some(incoming) = inbound.filter(|_| result.status() == StatusCode::SWITCHING_PROTOCOLS) {
        let outgoing = hyper::upgrade::on(&mut result);
        tokio::spawn(async move {
            if let (Ok(input), Ok(output)) = tokio::join!(incoming, outgoing) {
                let _ = tokio::io::copy_bidirectional(
                    &mut TokioIo::new(input),
                    &mut TokioIo::new(output),
                )
                .await;
            }
        });
    }
    result.map(Body::new)
}

pub async fn policy(State(a): State<Arc<App>>, req: Request, next: Next) -> Http {
    let path = req.uri().path();
    if path != "/api/auth/login" {
        let values=sqlx::query_as::<_,(String,Value)>(r#"SELECT key,value FROM "SystemConfig" WHERE key IN ('maintenanceMode','maintenanceMessage','allowRegistration')"#)
    .persistent(false).fetch_all(&a.pool).await;
        let Ok(data) = values else {
            return fail(StatusCode::SERVICE_UNAVAILABLE).into_response();
        };
        let cfg: serde_json::Map<_, _> = data.into_iter().collect();
        if cfg.get("maintenanceMode") == Some(&Value::Bool(true)) {
            return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"success":false,"maintenance":true,"message":cfg.get("maintenanceMessage").and_then(Value::as_str).unwrap_or("Đang bảo trì.")}))).into_response();
        }
        if path == "/api/auth/register" && cfg.get("allowRegistration") == Some(&Value::Bool(false))
        {
            return fail(StatusCode::FORBIDDEN).into_response();
        }
    }
    let mut res = next.run(req).await;
    res.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    res
}
