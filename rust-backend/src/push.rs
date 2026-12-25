use super::*;
use account::get as field;
use axum::{routing::post, Extension};
use futures_util::{stream, StreamExt};
use socketioxide::SocketIo;
use std::collections::HashMap;
use tokio::sync::Mutex;
#[derive(Default)]
pub struct Sender {
    token: Mutex<Option<(i64, String, String)>>,
    probes: Mutex<HashMap<String, Probe>>,
}
struct Probe {
    owner: String,
    device: String,
    key: String,
    state: Value,
}
type A = State<Arc<App>>;
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/users/test-push", post(test))
        .route("/api/users/test-push-background", post(schedule))
        .route("/api/users/test-push-background/status", post(status))
        .route("/api/users/push-receipt", post(receipt))
}
pub fn admin_routes() -> Router<Arc<App>> {
    Router::new()
        .route("/notifications/preview", post(preview))
        .route("/notifications/broadcast", post(broadcast))
}
async fn token(a: &App) -> Option<(String, String)> {
    let mut guard = a.push.token.lock().await;
    let now = chrono::Utc::now().timestamp();
    if let Some((expires, project, bearer)) = guard.as_ref() {
        if *expires > now + 60 {
            return Some((project.clone(), bearer.clone()));
        }
    }
    let config: Value = serde_json::from_str(&env::var("FIREBASE_SERVICE_ACCOUNT").ok()?).ok()?;
    let project = field(&config, "project_id");
    let private = field(&config, "private_key").replace("\\n", "\n");
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(private.as_bytes()).ok()?;
    let url = "https://oauth2.googleapis.com/token";
    let claims = json!({"iss":config["client_email"],"scope":"https://www.googleapis.com/auth/firebase.messaging","aud":url,"iat":now,"exp":now+3600});
    let jwt = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &key,
    )
    .ok()?;
    let res = a
        .http
        .post(url)
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", &jwt),
        ])
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<Value>()
        .await
        .ok()?;
    let bearer = res["access_token"].as_str()?.to_string();
    *guard = Some((
        now + res["expires_in"].as_i64().unwrap_or(3600),
        project.clone(),
        bearer.clone(),
    ));
    Some((project, bearer))
}
async fn send(
    a: &App,
    ids: &[String],
    device: Option<&str>,
    title: &str,
    body: &str,
    payload: Value,
) -> R<Value> {
    let tokens=sqlx::query_scalar::<_,String>(r#"SELECT DISTINCT "fcmToken" FROM "UserDevices" WHERE "userId"=ANY($1) AND ($2 IS NULL OR "deviceId"=$2) UNION SELECT "fcmToken" FROM "Users" WHERE id=ANY($1) AND $2 IS NULL AND "fcmToken" IS NOT NULL"#).bind(ids).bind(device).persistent(false).fetch_all(&a.pool).await.map_err(db)?;
    let count = tokens.len();
    if count == 0 {
        return Ok(json!({"totalRecipients":0,"successCount":0,"failureCount":0}));
    }
    let (project, bearer) = token(a).await.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let url = format!("https://fcm.googleapis.com/v1/projects/{project}/messages:send");
    let mut data = serde_json::Map::new();
    for (k, v) in payload.as_object().into_iter().flatten() {
        if !v.is_null() {
            data.insert(
                k.clone(),
                json!(v
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())),
            );
        }
    }
    data.insert("title".into(), json!(title));
    data.insert("body".into(), json!(body));
    let call = data.get("type").and_then(Value::as_str) == Some("incoming_call");
    let ttl = if call { "45" } else { "86400" };
    let channel = if call {
        "incoming_calls_v3"
    } else {
        "chat_messages_v3"
    };
    let mut android = json!({"channel_id":channel});
    let mut aps = json!({"sound":"default"});
    if let Some(room) = data.get("conversationId").and_then(Value::as_str) {
        let tag = format!("{}-{room}", if call { "call" } else { "chat" });
        android["tag"] = json!(tag);
        aps["thread-id"] = json!(tag);
    }
    let tasks=tokens.into_iter().map(|token|{
 let message=json!({"message":{"token":token,"notification":{"title":title,"body":body},"data":data,"android":{"priority":"HIGH","ttl":format!("{ttl}s"),"notification":android},"apns":{"headers":{"apns-expiration":(chrono::Utc::now().timestamp()+if call{45}else{86400}).to_string()},"payload":{"aps":aps}},"webpush":{"headers":{"Urgency":"high","TTL":ttl},"notification":{"icon":"/icon.png","badge":"/icon.png"}}}});
 let req=a.http.post(&url).bearer_auth(&bearer).json(&message);
 async move{
 let Ok(response)=req.send().await else{return 0usize};
 if response.status().is_success(){return 1}
 if response.status()==StatusCode::NOT_FOUND{
 if let Ok(v)=response.json::<Value>().await{
 if v["error"]["details"].as_array().is_some_and(|details|details.iter().any(|d|d["errorCode"]=="UNREGISTERED")){
 let _=sqlx::query(r#"DELETE FROM "UserDevices" WHERE "fcmToken"=$1"#).bind(&token).persistent(false).execute(&a.pool).await;
 let _=sqlx::query(r#"UPDATE "Users" SET "fcmToken"=NULL WHERE "fcmToken"=$1"#).bind(&token).persistent(false).execute(&a.pool).await;
 }
 }}
 0
 }
 });
    let success = stream::iter(tasks)
        .buffer_unordered(6)
        .fold(0, |a, b| async move { a + b })
        .await;
    Ok(json!({"successCount":success,"failureCount":count-success,"totalRecipients":count}))
}
pub fn notify(a: Arc<App>, ids: Vec<String>, title: String, body: String, payload: Value) {
    if ids.is_empty() || env::var_os("FIREBASE_SERVICE_ACCOUNT").is_none() {
        return;
    }
    tokio::spawn(async move {
        let _ = send(&a, &ids, None, &title, &body, payload).await;
    });
}
async fn test(State(a): A, h: HeaderMap, Json(v): Json<Value>) -> Response {
    let user = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e),
    };
    match send(
        &a,
        &[user],
        v["deviceId"].as_str(),
        "FlashChat",
        "Đây là thông báo thử trên thiết bị của bạn.",
        json!({"type":"test_notification"}),
    )
    .await
    {
        Ok(r) => ok(json!({"success":r["successCount"].as_u64().unwrap_or(0)>0,"data":r})),
        Err(e) => fail(e),
    }
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
async fn schedule(State(a): A, h: HeaderMap, Json(v): Json<Value>) -> Response {
    let owner = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e),
    };
    let device = field(&v, "deviceId");
    if device.is_empty() {
        return fail(StatusCode::BAD_REQUEST);
    }
    let mut probes = a.push.probes.lock().await;
    probes.retain(|_, p| p.state["expiresAt"].as_i64().unwrap_or(0) > now());
    if let Some(p) = probes
        .values()
        .find(|p| p.owner == owner && p.device == device && p.state["phase"] == "scheduled")
    {
        return ok(p.state.clone());
    }
    if probes.len() >= 500 {
        return fail(StatusCode::TOO_MANY_REQUESTS);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let key = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )[..48]
        .to_owned();
    let state = json!({"success":true,"testId":id,"phase":"scheduled","sendAt":now()+15000,"expiresAt":now()+600000,"receivedAt":null,"notificationRequested":null});
    probes.insert(
        id.clone(),
        Probe {
            owner: owner.clone(),
            device: device.clone(),
            key: key.clone(),
            state: state.clone(),
        },
    );
    drop(probes);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let base = env::var("RENDER_EXTERNAL_URL")
            .unwrap_or_else(|_| "https://chat-tho-fi-vn-9s8u.onrender.com".into());
        let res=send(&a,&[owner],Some(&device),"FlashChat","Thử thông báo nền",json!({"type":"test_notification","pushProbeId":id,"pushProbeKey":key,"pushProbeUrl":format!("{base}/api/users/push-receipt")})).await;
        if let Some(p) = a.push.probes.lock().await.get_mut(&id) {
            if p.state["receivedAt"].is_null() {
                p.state["phase"] = json!(if res
                    .is_ok_and(|r| r["successCount"].as_u64().unwrap_or(0) > 0)
                {
                    "accepted"
                } else {
                    "send_failed"
                });
            }
        }
    });
    ok(state)
}
async fn status(State(a): A, h: HeaderMap, Json(v): Json<Value>) -> Response {
    let owner = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e),
    };
    let probes = a.push.probes.lock().await;
    match probes
        .get(&field(&v, "testId"))
        .filter(|p| p.owner == owner && p.state["expiresAt"].as_i64().unwrap_or(0) > now())
    {
        Some(p) => ok(p.state.clone()),
        None => fail(StatusCode::NOT_FOUND),
    }
}
async fn receipt(State(a): A, Json(v): Json<Value>) -> Response {
    let mut probes = a.push.probes.lock().await;
    let Some(p) = probes.get_mut(&field(&v, "testId")) else {
        return fail(StatusCode::FORBIDDEN);
    };
    let key = field(&v, "key");
    let h = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, p.key.as_bytes());
    let check = ring::hmac::sign(&h, b"receipt");
    let other = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.as_bytes());
    if p.state["expiresAt"].as_i64().unwrap_or(0) <= now()
        || ring::hmac::verify(&other, b"receipt", check.as_ref()).is_err()
    {
        return fail(StatusCode::FORBIDDEN);
    }
    if p.state["receivedAt"].is_null() {
        p.state["receivedAt"] = json!(now());
        p.state["phase"] = json!("worker_received");
        p.state["notificationRequested"] = json!(v["notificationRequested"] == true);
    }
    ok(json!({"success":true}))
}
async fn preview(State(a): A, Extension(u): Extension<Value>, Json(v): Json<Value>) -> Response {
    announce(&a, &u, v, None).await.unwrap_or_else(fail)
}
async fn broadcast(
    State(a): A,
    Extension(u): Extension<Value>,
    Extension(io): Extension<SocketIo>,
    Json(v): Json<Value>,
) -> Response {
    announce(&a, &u, v, Some(io)).await.unwrap_or_else(fail)
}
async fn announce(a: &App, u: &Value, v: Value, io: Option<SocketIo>) -> R<Response> {
    if u["role"] == "MODERATOR" {
        return Err(StatusCode::FORBIDDEN);
    }
    let audience = v["audience"].as_str().unwrap_or("ALL");
    let role = field(&v, "targetRole");
    if !matches!(audience, "ALL" | "ROLE" | "ONLINE") || (audience == "ROLE" && role.is_empty()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let ids=sqlx::query_scalar::<_,String>(r#"SELECT id FROM "Users" WHERE status='active' AND NOT coalesce("isBlocked",false) AND ($1='ALL' OR ($1='ONLINE' AND "isOnline") OR ($1='ROLE' AND role=$2))"#).bind(audience).bind(&role).persistent(false).fetch_all(&a.pool).await.map_err(db)?;
    if let Some(io) = io {
        let title = field(&v, "title");
        let body = field(&v, "body");
        if title.is_empty() || body.is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let result = send(
            a,
            &ids,
            None,
            &title,
            &body,
            json!({"type":"ADMIN_BROADCAST","sentAt":sqlx_time()}),
        )
        .await?;
        if !ids.is_empty() {
            let _ = io
                .to(ids)
                .emit(
                    "admin_broadcast_message",
                    &json!({"title":title,"body":body,"sentAt":sqlx_time()}),
                )
                .await;
        }
        let mut tx = a.pool.begin().await.map_err(db)?;
        admin::log(&mut tx, u, "BROADCAST_FCM", "broadcast", result.clone()).await?;
        tx.commit().await.map_err(db)?;
        Ok(admin::data(result))
    } else {
        let count = sqlx::query_scalar::<_, i64>(
            r#"SELECT count(*) FROM "UserDevices" WHERE "userId"=ANY($1)"#,
        )
        .bind(&ids)
        .persistent(false)
        .fetch_one(&a.pool)
        .await
        .map_err(db)?;
        Ok(admin::data(
            json!({"audience":audience,"targetRole":v["targetRole"],"estimatedUsers":ids.len(),"estimatedDevices":count}),
        ))
    }
}
