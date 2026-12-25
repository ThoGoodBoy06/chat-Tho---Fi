use super::*;
use axum::{
    extract::Request,
    middleware::Next,
    response::{IntoResponse, Response as Http},
};
pub async fn policy(State(a): State<Arc<App>>, req: Request, next: Next) -> Http {
    let path = req.uri().path();
    if path != "/api/auth/login" {
        let values=sqlx::query_as::<_,(String,Value)>(r#"SELECT key,value FROM "SystemConfig" WHERE key IN ('maintenanceMode','maintenanceMessage','allowRegistration','allowFileUploads')"#)
    .persistent(false).fetch_all(&a.pool).await;
        let Ok(data) = values else {
            return fail(StatusCode::SERVICE_UNAVAILABLE).into_response();
        };
        let cfg: serde_json::Map<_, _> = data.into_iter().collect();
        if cfg.get("maintenanceMode") == Some(&Value::Bool(true)) {
            return (StatusCode::SERVICE_UNAVAILABLE,Json(json!({"success":false,"maintenance":true,"message":cfg.get("maintenanceMessage").and_then(Value::as_str).unwrap_or("Đang bảo trì.")}))).into_response();
        }
        if (path.ends_with("/upload-media") || path.ends_with("/presigned-upload-url"))
            && cfg.get("allowFileUploads") == Some(&Value::Bool(false))
        {
            return fail(StatusCode::FORBIDDEN).into_response();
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
