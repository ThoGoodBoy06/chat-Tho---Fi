use super::*;
use axum::{
    body::Body,
    extract::{FromRequest, Multipart, Request},
    response::{IntoResponse, Response as Http},
    routing::post,
    Extension,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::Url;
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use socketioxide::SocketIo;
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/chat/presigned-upload-url", get(sign))
        .route("/api/chat/{room}/upload-media", post(upload))
        .route("/api/chat/messages/{id}/media", get(download))
        .route("/api/chat/media-proxy", get(proxy))
        .route("/api/chat/download-file", get(proxy))
        .route("/api/chat/thumbnail", get(thumbnail))
        .layer(axum::extract::DefaultBodyLimit::max(48 * 1024 * 1024))
}
fn setting(k: &str) -> R<String> {
    env::var(k)
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or(StatusCode::NOT_IMPLEMENTED)
}
fn signed(name: &str, category: &str) -> R<(Url, String, String)> {
    let account = setting("R2_ACCOUNT_ID")?;
    if !account.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(StatusCode::NOT_IMPLEMENTED);
    }
    let key = Credentials::new(
        setting("R2_ACCESS_KEY_ID")?,
        setting("R2_SECRET_ACCESS_KEY")?,
    );
    let bucket = setting("R2_BUCKET_NAME").unwrap_or_else(|_| "tho-fi-media".into());
    let endpoint = Url::parse(&format!("https://{account}.r2.cloudflarestorage.com"))
        .map_err(|_| StatusCode::NOT_IMPLEMENTED)?;
    let public = setting("R2_PUBLIC_DOMAIN")
        .unwrap_or_else(|_| format!("https://{bucket}.{account}.r2.cloudflarestorage.com"));
    let b = Bucket::new(endpoint, UrlStyle::Path, bucket, "auto")
        .map_err(|_| StatusCode::NOT_IMPLEMENTED)?;
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(140)
        .collect();
    let folder = match category {
        "images" | "videos" | "audio" | "files" | "avatars" => category,
        _ => "files",
    };
    let object = format!(
        "{folder}/{}/{}-{clean}",
        chrono::Utc::now().format("%Y-%m-%d"),
        uuid::Uuid::new_v4()
    );
    let url = b
        .put_object(Some(&key), &object)
        .sign(Duration::from_secs(3600));
    Ok((
        url,
        format!("{}/{object}", public.trim_end_matches('/')),
        object,
    ))
}
async fn sign(State(a): State<Arc<App>>, h: HeaderMap, Query(v): Query<Value>) -> Response {
    if let Err(e) = account::identity(&a, &h).await {
        return fail(e);
    }
    let name = account::get(&v, "fileName");
    if name.is_empty() || account::get(&v, "contentType").is_empty() {
        return fail(StatusCode::BAD_REQUEST);
    }
    match signed(&name, &account::get(&v, "category")) {
        Ok((url, public, key)) => ok(
            json!({"success":true,"data":{"uploadUrl":url.as_str(),"publicUrl":public,"key":key}}),
        ),
        Err(e) => error(e, "Chưa cấu hình lưu trữ R2."),
    }
}
async fn upload(
    State(a): State<Arc<App>>,
    Path(room): Path<String>,
    Extension(io): Extension<SocketIo>,
    req: Request,
) -> Response {
    let h = req.headers().clone();
    let u = match account::identity(&a, &h).await {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    if let Err(e) = realtime::recipients(&a, &room, &account::get(&u, "id")).await {
        return fail(e);
    }
    let v = match parse_upload(&a, req).await {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    write::send(State(a), Path(room), Extension(io), h, Json(v)).await
}
async fn parse_upload(a: &App, req: Request) -> R<Value> {
    let bad = StatusCode::BAD_REQUEST;
    let mut bytes = None;
    let mut meta = json!({});
    if req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .starts_with("multipart/form-data")
    {
        let mut fields = Multipart::from_request(req, &()).await.map_err(|_| bad)?;
        while let Some(f) = fields.next_field().await.map_err(|_| bad)? {
            let name = f.name().unwrap_or("").to_string();
            if name == "file" {
                if meta["fileName"].is_null() {
                    meta["fileName"] = json!(f.file_name())
                }
                if meta["mimeType"].is_null() {
                    meta["mimeType"] = json!(f.content_type())
                }
                bytes = Some(f.bytes().await.map_err(|_| bad)?);
            } else if matches!(
                name.as_str(),
                "fileName" | "type" | "mimeType" | "clientTempId" | "fileBytes"
            ) {
                meta[name] = json!(f.text().await.map_err(|_| bad)?);
            }
        }
    } else {
        meta = Json::<Value>::from_request(req, &())
            .await
            .map_err(|_| bad)?
            .0;
    }
    let data = match bytes {
        Some(b) => b,
        None => STANDARD
            .decode(meta["fileBytes"].as_str().ok_or(bad)?)
            .map_err(|_| bad)?
            .into(),
    };
    if data.is_empty() {
        return Err(bad);
    }
    let mime = meta["mimeType"]
        .as_str()
        .unwrap_or("application/octet-stream");
    let kind = match mime.split('/').next() {
        Some("image") => "image",
        Some("audio") => "audio",
        Some("video") => "video",
        _ => meta["type"].as_str().unwrap_or("file"),
    };
    let category = match kind {
        "image" => "images",
        "video" => "videos",
        "audio" => "audio",
        _ => "files",
    };
    let name = meta["fileName"].as_str().unwrap_or("upload");
    let mut stored = None;
    if let Ok((url, public, _)) = signed(name, category) {
        if a.http
            .put(url)
            .header("content-type", mime)
            .body(data.clone())
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            stored = Some(public);
        }
    }
    let public = if let Some(url) = stored {
        url
    } else {
        let root = setting("SUPABASE_URL")?;
        let key = setting("SUPABASE_KEY")?;
        if !root.starts_with("https://") {
            return Err(StatusCode::BAD_GATEWAY);
        }
        let base = root.trim_end_matches('/');
        let safe: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
            .take(100)
            .collect();
        let file = format!("{category}/{}-{safe}", uuid::Uuid::new_v4());
        let response = a
            .http
            .post(format!("{base}/storage/v1/object/chat-media/{file}"))
            .bearer_auth(&key)
            .header("apikey", key)
            .header("content-type", mime)
            .body(data)
            .send()
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        if !response.status().is_success() {
            return Err(StatusCode::BAD_GATEWAY);
        }
        format!("{base}/storage/v1/object/public/chat-media/{file}")
    };
    Ok(json!({"type":kind,"content":public,"clientTempId":meta["clientTempId"]}))
}
async fn download(State(a): State<Arc<App>>, Path(id): Path<String>, h: HeaderMap) -> Http {
    let user = match account::identity(&a, &h).await {
        Ok(u) => account::get(&u, "id"),
        Err(e) => return fail(e).into_response(),
    };
    let row=sqlx::query_scalar::<_,Option<String>>(r#"SELECT coalesce(nullif(m.content,''),m."imageUrl",m."videoUrl",m."audioUrl",m."fileUrl") FROM "Messages" m JOIN "ConversationMembers" c ON c."conversationId"=m."conversationId" WHERE m.id=$1 AND c."userId"=$2 AND NOT coalesce(m."isRecalled",false)
 AND NOT coalesce($2=ANY(m."deletedBy"),false) AND (c."deletedAt" IS NULL OR m."createdAt">c."deletedAt")"#).bind(id).bind(user).persistent(false).fetch_optional(&a.pool).await;
    let raw = match row {
        Ok(Some(Some(v))) => v,
        Ok(_) => return StatusCode::NOT_FOUND.into_response(),
        Err(e) => return fail(db(e)).into_response(),
    };
    if let Some((ty, data)) = raw
        .strip_prefix("data:")
        .and_then(|v| v.split_once(";base64,"))
    {
        let mime = match ty {
            "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "video/mp4"
            | "video/webm" | "audio/webm" | "audio/ogg" | "audio/mpeg" | "audio/mp4" => ty,
            _ => "application/octet-stream",
        };
        return match STANDARD.decode(data) {
            Ok(b) => (
                [
                    ("content-type", mime),
                    ("x-content-type-options", "nosniff"),
                ],
                b,
            )
                .into_response(),
            Err(_) => StatusCode::BAD_REQUEST.into_response(),
        };
    }
    stream(&a, &raw, h).await
}
async fn proxy(State(a): State<Arc<App>>, Query(q): Query<Value>, h: HeaderMap) -> Http {
    stream(&a, &account::get(&q, "url"), h).await
}
async fn stream(a: &App, raw: &str, h: HeaderMap) -> Http {
    let Ok(url) = Url::parse(raw) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Only configured storage origins are trusted. Redirects are disabled on the shared client.
    let trusted = ["R2_PUBLIC_DOMAIN", "SUPABASE_URL"]
        .iter()
        .filter_map(|k| setting(k).ok())
        .filter_map(|s| Url::parse(&s).ok())
        .any(|s| s.origin() == url.origin());
    if !trusted || url.scheme() != "https" || !url.username().is_empty() || url.password().is_some()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut req = a.http.get(url);
    if let Some(range) = h.get("range") {
        req = req.header("range", range)
    }
    let Ok(res) = req.send().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    if !res.status().is_success() {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let mut builder = Http::builder()
        .status(res.status())
        .header("x-content-type-options", "nosniff")
        .header("content-security-policy", "sandbox");
    for name in [
        "content-length",
        "content-range",
        "accept-ranges",
        "content-type",
        "etag",
    ] {
        if let Some(v) = res.headers().get(name) {
            builder = builder.header(name, v);
        }
    }
    builder.body(Body::from_stream(res.bytes_stream())).unwrap()
}

async fn thumbnail(State(a): State<Arc<App>>, Query(q): Query<Value>) -> Http {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let Ok(Ok(permit)) =
        tokio::time::timeout(std::time::Duration::from_secs(8), SLOTS.acquire()).await
    else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let width = account::get(&q, "w")
        .parse::<u32>()
        .unwrap_or(480)
        .clamp(80, 1440);
    let res = stream(&a, &account::get(&q, "url"), HeaderMap::new()).await;
    if !res.status().is_success() {
        return res;
    }
    let Ok(bytes) = axum::body::to_bytes(res.into_body(), 16 * 1024 * 1024).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut image = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_height = Some(8192);
        limits.max_image_width = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        image.limits(limits);
        let resized = image.decode().ok()?.thumbnail(width, width * 2);
        let mut out = std::io::Cursor::new(vec![]);
        resized.write_to(&mut out, image::ImageFormat::WebP).ok()?;
        Some(out.into_inner())
    })
    .await;
    match result {
        Ok(Some(bytes)) => (
            [
                ("content-type", "image/webp"),
                ("cache-control", "public, max-age=3600"),
            ],
            bytes,
        )
            .into_response(),
        _ => StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response(),
    }
}
