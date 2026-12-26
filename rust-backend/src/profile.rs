use super::*;
use account::get as field;
use axum::{
    response::{IntoResponse, Response as Http},
    routing::{post, put},
    Extension,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use socketioxide::SocketIo;
use std::collections::HashMap;
use std::time::Instant;
use tokio::sync::RwLock;

const MAX_PHOTO_CACHE: usize = 256;
const PHOTO_TTL_SECS: u64 = 600;
const MISSING_TTL_SECS: u64 = 120;

#[derive(Clone)]
enum CachedEntry {
    Bytes {
        kind: &'static str,
        bytes: Vec<u8>,
        etag: String,
    },
    Redirect(String),
    Missing,
}

#[derive(Clone)]
struct CachedPhoto {
    entry: CachedEntry,
    stored_at: Instant,
}

#[derive(Default)]
pub struct PhotoCache(RwLock<HashMap<(String, bool), CachedPhoto>>);

impl PhotoCache {
    pub async fn invalidate(&self, user_id: &str, cover: bool) {
        self.0.write().await.remove(&(user_id.to_owned(), cover));
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/users", get(users))
        .route("/api/users/{id}/lookup", get(lookup))
        .route("/api/users/profile", put(profile))
        .route("/api/users/avatar", post(avatar))
        .route("/api/users/cover", post(cover))
        .route("/api/users/{id}/avatar", get(photo))
        .route("/api/users/{id}/cover", get(banner))
        .route("/api/users/fcm-token", post(device).delete(unregister))
        .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024))
}
type A = State<Arc<App>>;
async fn users(State(a): A, h: HeaderMap) -> Response {
    if let Err(e) = account::identity(&a, &h).await {
        return fail(e);
    }
    match sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',id,'username',username,'fullName',"fullName",'isOnline',"isOnline") FROM "Users""#).persistent(false).fetch_all(&a.pool).await{
 Ok(data)=>ok(json!({"success":true,"data":data})),Err(e)=>fail(db(e))
 }
}
async fn photo(
    State(a): A,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Http {
    image(&a, id, false, &q, &h).await
}
async fn banner(
    State(a): A,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Http {
    image(&a, id, true, &q, &h).await
}
fn picture(raw: &str) -> Option<(&'static str, Vec<u8>)> {
    let (mime, data) = if let Some(v) = raw.strip_prefix("data:") {
        v.split_once(";base64,")?
    } else {
        ("image/jpeg", raw)
    };
    let bytes = STANDARD.decode(data).ok()?;
    let ty = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return None;
    };
    if raw.starts_with("data:") && mime != ty {
        return None;
    }
    Some((ty, bytes))
}
fn compute_etag(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("\"{:016x}-{}\"", hash, bytes.len())
}
fn cache_control_header(q: &HashMap<String, String>) -> &'static str {
    let versioned = q
        .get("v")
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false);
    if versioned {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=3600, stale-while-revalidate=604800"
    }
}
fn photo_response(entry: CachedEntry, q: &HashMap<String, String>, h: &HeaderMap) -> Http {
    match entry {
        CachedEntry::Redirect(url) => {
            (StatusCode::TEMPORARY_REDIRECT, [("location", url)]).into_response()
        }
        CachedEntry::Bytes { kind, bytes, etag } => {
            let cc = cache_control_header(q);
            let client_etag = h
                .get("if-none-match")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .trim();
            if client_etag == etag {
                return (
                    StatusCode::NOT_MODIFIED,
                    [("etag", etag.as_str()), ("cache-control", cc)],
                )
                    .into_response();
            }
            (
                [
                    ("content-type", kind),
                    ("cache-control", cc),
                    ("etag", etag.as_str()),
                    ("x-content-type-options", "nosniff"),
                ],
                bytes,
            )
                .into_response()
        }
        CachedEntry::Missing => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn image(
    a: &App,
    id: String,
    cover: bool,
    q: &HashMap<String, String>,
    h: &HeaderMap,
) -> Http {
    let key = (id.clone(), cover);
    if let Some(cached) = a.photos.0.read().await.get(&key).cloned() {
        let ttl = match cached.entry {
            CachedEntry::Missing => MISSING_TTL_SECS,
            _ => PHOTO_TTL_SECS,
        };
        if cached.stored_at.elapsed().as_secs() < ttl {
            return photo_response(cached.entry, q, h);
        }
    }
    let row = sqlx::query_scalar::<_, Option<String>>(
        r#"SELECT CASE WHEN $2 THEN "coverPhoto" ELSE avatar END FROM "Users" WHERE id=$1"#,
    )
    .bind(&id)
    .bind(cover)
    .persistent(false)
    .fetch_optional(&a.pool)
    .await;
    let entry = match row {
        Err(e) => return fail(db(e)).into_response(),
        Ok(Some(Some(raw))) if raw.starts_with("https://") && raw.parse::<axum::http::Uri>().is_ok() => {
            CachedEntry::Redirect(raw)
        }
        Ok(Some(Some(raw))) => match picture(&raw) {
            Some((kind, bytes)) => {
                let etag = compute_etag(&bytes);
                CachedEntry::Bytes { kind, bytes, etag }
            }
            None => CachedEntry::Missing,
        },
        _ => CachedEntry::Missing,
    };
    {
        let mut map = a.photos.0.write().await;
        if map.len() >= MAX_PHOTO_CACHE {
            map.retain(|_, v| v.stored_at.elapsed().as_secs() < PHOTO_TTL_SECS);
            if map.len() >= MAX_PHOTO_CACHE {
                if let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, v)| v.stored_at)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest_key);
                }
            }
        }
        map.insert(
            key,
            CachedPhoto {
                entry: entry.clone(),
                stored_at: Instant::now(),
            },
        );
    }
    photo_response(entry, q, h)
}
macro_rules! edit {
    ($name:ident) => {
        async fn $name(
            State(a): A,
            h: HeaderMap,
            Extension(io): Extension<SocketIo>,
            Json(v): Json<Value>,
        ) -> Response {
            update(&a, h, io, v, stringify!($name))
                .await
                .unwrap_or_else(fail)
        }
    };
}
edit!(avatar);
edit!(cover);
edit!(profile);
async fn update(a: &App, h: HeaderMap, io: SocketIo, v: Value, mode: &str) -> R<Response> {
    let me = field(&account::identity(a, &h).await?, "id");
    let keys = if mode == "avatar" {
        ["avatar", "avatarUrl", "image"]
    } else {
        ["coverPhoto", "coverImage", "cover"]
    };
    let source = keys
        .into_iter()
        .find_map(|key| v[key].as_str())
        .unwrap_or("");
    if mode != "profile" && !source.starts_with("https://") && picture(source).is_none() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut row=sqlx::query_scalar::<_,Value>(r#"UPDATE "Users" SET "updatedAt"=now(),
 "fullName"=CASE WHEN $2='profile' THEN coalesce(nullif($3,''),"fullName") ELSE "fullName" END,
 bio=CASE WHEN $2='profile' AND $4 THEN $5 ELSE bio END,
 avatar=CASE WHEN $2='avatar' THEN $6 ELSE avatar END,
 "coverPhoto"=CASE WHEN $2='cover' THEN $6 ELSE "coverPhoto" END
 WHERE id=$1 RETURNING json_build_object('id',id,'fullName',"fullName",'username',username,'bio',bio)"#)
 .bind(&me).bind(mode).bind(v["fullName"].as_str()).bind(v.get("bio").is_some()).bind(v["bio"].as_str()).bind(source).persistent(false).fetch_one(&a.pool).await.map_err(db)?;
    if mode == "avatar" {
        a.photos.invalidate(&me, false).await;
    } else if mode == "cover" {
        a.photos.invalidate(&me, true).await;
    }
    let ts = chrono::Utc::now().timestamp_millis();
    row["avatar"] = json!(format!("/api/users/{me}/avatar?v={ts}"));
    row["coverPhoto"] = json!(format!("/api/users/{me}/cover?v={ts}"));
    row["coverImage"] = row["coverPhoto"].clone();
    let _ = io.emit("user_profile_updated", &row).await;
    Ok(ok(
        json!({"success":true,"avatarUrl":row["avatar"],"coverUrl":row["coverPhoto"],"data":row}),
    ))
}
async fn lookup(State(a): A, h: HeaderMap, Path(key): Path<String>) -> Response {
    let fut = async {
        let me = field(&account::identity(&a, &h).await?, "id");
        let sql=include_str!("people.sql").replace("LIMIT CASE WHEN $2 THEN NULL ELSE 200 END",r#"AND (id=$3 OR lower(username)=lower($3) OR phone=$3 OR lower(email)=lower($3)
 OR id IN (SELECT "userId" FROM "ConversationMembers" WHERE "conversationId"=$3 AND "userId"<>$1 AND EXISTS(SELECT 1 FROM "ConversationMembers" WHERE "conversationId"=$3 AND "userId"=$1)))
 ORDER BY (id=$3) DESC LIMIT 1"#).replace("username,phone,email",r#"username,phone,email,bio,coalesce(trim("coverPhoto")<>'',false) AS "hasCover""#);
        let mut row = sqlx::query_scalar::<_, Value>(&sql)
            .bind(me)
            .bind(false)
            .bind(key.trim().trim_start_matches('@'))
            .persistent(false)
            .fetch_optional(&a.pool)
            .await
            .map_err(db)?
            .ok_or(StatusCode::NOT_FOUND)?;
        let id = field(&row, "id");
        row["avatar"] = json!(format!("/api/users/{id}/avatar"));
        row["avatarUrl"] = row["avatar"].clone();
        row["coverPhoto"] = if row["hasCover"] == true {
            json!(format!("/api/users/{id}/cover"))
        } else {
            Value::Null
        };
        row["coverImage"] = row["coverPhoto"].clone();
        Ok(ok(json!({"success":true,"data":row})))
    };
    fut.await.unwrap_or_else(fail)
}
async fn device(State(a): A, h: HeaderMap, Json(v): Json<Value>) -> Response {
    let fut = async {
        let me = field(&account::identity(&a, &h).await?, "id");
        let token = field(&v, "fcmToken");
        if token.is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let device = v["deviceId"].as_str().filter(|d| !d.is_empty());
        let agent = h
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();
        let platform = match v["platform"].as_str() {
            Some(p @ ("android" | "ios")) => p,
            _ if ["mobile", "android", "iphone", "ipad", "ipod"]
                .iter()
                .any(|s| agent.contains(s)) =>
            {
                "web_mobile"
            }
            _ => "web_desktop",
        };
        let mut tx = a.pool.begin().await.map_err(db)?;
        sqlx::query(
            r#"DELETE FROM "UserDevices" WHERE ("userId"=$1 AND "deviceId"=$2) OR "fcmToken"=$3"#,
        )
        .bind(&me)
        .bind(device)
        .bind(&token)
        .persistent(false)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(r#"INSERT INTO "UserDevices"(id,"userId","deviceId","fcmToken",platform,"updatedAt") VALUES($1,$2,$3,$4,$5,now())"#).bind(uuid::Uuid::new_v4().to_string()).bind(&me).bind(device).bind(&token).bind(platform).persistent(false).execute(&mut *tx).await.map_err(db)?;
        sqlx::query(r#"UPDATE "Users" SET "fcmToken"=CASE WHEN id=$1 THEN $2 ELSE NULL END WHERE id=$1 OR "fcmToken"=$2"#).bind(me).bind(token).persistent(false).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(ok(json!({"success":true})))
    };
    fut.await.unwrap_or_else(fail)
}

async fn unregister(State(a): State<Arc<App>>, h: HeaderMap, Json(v): Json<Value>) -> Response {
    let fut = async {
        let me = field(&account::identity(&a, &h).await?, "id");
        let token = field(&v, "fcmToken");
        if token.is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        sqlx::query(r#"WITH removed AS (DELETE FROM "UserDevices" WHERE "userId"=$1 AND "fcmToken"=$2) UPDATE "Users" SET "fcmToken"=NULL WHERE id=$1 AND "fcmToken"=$2"#).bind(me).bind(token).persistent(false).execute(&a.pool).await.map_err(db)?;
        Ok(ok(json!({"success":true})))
    };
    fut.await.unwrap_or_else(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etag_and_cache_control_handle_versioned_and_304() {
        let png = b"\x89PNG\r\n\x1a\nhello";
        let etag = compute_etag(png);
        assert_eq!(etag, compute_etag(png));
        assert_ne!(etag, compute_etag(b"\x89PNG\r\n\x1a\nworld"));

        let mut versioned = HashMap::new();
        versioned.insert("v".to_string(), "1735200000000".to_string());
        assert_eq!(
            cache_control_header(&versioned),
            "public, max-age=31536000, immutable"
        );

        let empty = HashMap::new();
        assert_eq!(
            cache_control_header(&empty),
            "public, max-age=3600, stale-while-revalidate=604800"
        );

        let entry = CachedEntry::Bytes {
            kind: "image/png",
            bytes: png.to_vec(),
            etag: etag.clone(),
        };
        let mut headers = HeaderMap::new();
        headers.insert("if-none-match", etag.parse().unwrap());
        let resp = photo_response(entry, &versioned, &headers);
        assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    }
}

