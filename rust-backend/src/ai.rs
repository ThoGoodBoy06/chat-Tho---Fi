use super::*;
use account::get as field;
use axum::{
    body::{Body, Bytes},
    response::{IntoResponse, Response as Http},
    routing::post,
};
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/ai/chat", post(chat))
        .route("/api/ai/chat/stream", post(stream))
}
async fn chat(State(a): State<Arc<App>>, h: HeaderMap, Json(v): Json<Value>) -> Http {
    request(a, h, v, false).await
}
async fn stream(State(a): State<Arc<App>>, h: HeaderMap, Json(v): Json<Value>) -> Http {
    request(a, h, v, true).await
}
fn failure(status: StatusCode, msg: &str) -> Http {
    (status, Json(json!({"success":false,"error":msg}))).into_response()
}
async fn request(a: Arc<App>, h: HeaderMap, v: Value, stream: bool) -> Http {
    let user = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e).into_response(),
    };
    let prompt = field(&v, "prompt");
    if prompt.is_empty() || prompt.chars().count() > 8000 {
        return failure(StatusCode::BAD_REQUEST, "Câu hỏi cần từ 1 đến 8000 ký tự.");
    }
    let key = env::var("GEMINI_API_KEY").unwrap_or_default();
    if key.is_empty() {
        return failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Chưa cấu hình API Key của Gemini.",
        );
    }
    let session = match sessions::execute(
        &a,
        h,
        "history",
        v["conversationId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    )
    .await
    {
        Ok(r) => r.1 .0,
        Err(e) => return fail(e).into_response(),
    };
    let room = field(&session, "conversationId");
    let mut name = field(&session, "conversationName");
    let mut contents = vec![];
    if let Some(items) = session["messages"].as_array() {
        for item in items.iter().skip(items.len().saturating_sub(40)) {
            contents.push(json!({"role":item["role"],"parts":[{"text":item["content"]}]}))
        }
        if items.is_empty() {
            name = prompt.chars().take(55).collect()
        }
    }
    contents.push(json!({"role":"user","parts":[{"text":prompt}]}));
    let model = env::var("GEMINI_MODEL").unwrap_or_else(|_| "gemini-2.5-flash".into());
    if !model
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    {
        return fail(StatusCode::SERVICE_UNAVAILABLE).into_response();
    }
    let method = if stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent"
    };
    let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:{method}");
    let Ok(response) = a
        .http
        .post(url)
        .header("x-goog-api-key", key)
        .json(&json!({"contents":contents}))
        .send()
        .await
    else {
        return fail(StatusCode::BAD_GATEWAY).into_response();
    };
    if !response.status().is_success() {
        return failure(
            response.status(),
            "Trợ lý chưa phản hồi. Vui lòng thử lại sau.",
        );
    }
    if !stream {
        let text = extract(&response.json::<Value>().await.unwrap_or_default());
        if text.is_empty() {
            return fail(StatusCode::BAD_GATEWAY).into_response();
        }
        if let Err(e) = save(&a, &room, &user, &name, &prompt, &text).await {
            return fail(e).into_response();
        }
        return ok(
            json!({"success":true,"text":text,"conversationId":room,"conversationName":name}),
        )
        .into_response();
    }
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(32);
    tokio::spawn(async move {
        let mut res = response;
        let mut pending = vec![];
        let mut text = String::new();
        let complete = loop {
            match res.chunk().await {
                Ok(Some(chunk)) => pending.extend_from_slice(&chunk),
                Ok(None) => break true,
                Err(_) => break false,
            }
            if pending.len() > 2_000_000 {
                break false;
            }
            while let Some(pos) = pending.iter().position(|c| *c == b'\n') {
                let line: Vec<u8> = pending.drain(..=pos).collect();
                if let Some(raw) = line.strip_prefix(b"data:") {
                    let Ok(v) = serde_json::from_slice::<Value>(raw) else {
                        continue;
                    };
                    let part = extract(&v);
                    if part.is_empty() {
                        continue;
                    }
                    text.push_str(&part);
                    if tx
                        .send(format!("data: {}\n\n", json!({"text":part})).into())
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        };
        let event = if complete
            && !text.is_empty()
            && save(&a, &room, &user, &name, &prompt, &text).await.is_ok()
        {
            json!({"done":true,"conversationId":room,"conversationName":name})
        } else {
            json!({"error":"Không thể hoàn tất câu trả lời."})
        };
        let _ = tx.send(format!("data: {event}\n\n").into()).await;
    });
    let body = Body::from_stream(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|b| (Ok::<_, std::io::Error>(b), rx))
    }));
    (
        [
            ("content-type", "text/event-stream"),
            ("cache-control", "no-cache"),
            ("x-accel-buffering", "no"),
        ],
        body,
    )
        .into_response()
}
fn extract(v: &Value) -> String {
    v["candidates"][0]["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect()
}
async fn save(a: &App, room: &str, user: &str, name: &str, prompt: &str, text: &str) -> R<()> {
    let mut tx = a.pool.begin().await.map_err(db)?;
    let n = sqlx::query(
        r#"UPDATE "Conversations" SET name=$3 WHERE id=$1 AND "createdBy"=$2 AND type='ai'"#,
    )
    .bind(room)
    .bind(user)
    .bind(name)
    .persistent(false)
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    if n == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    sqlx::query(r#"INSERT INTO "Messages"(id,"conversationId","senderId",content,"createdAt") VALUES($1,$2,$3,$4,now()),($5,$2,NULL,$6,now()+interval '1 millisecond')"#)
 .bind(uuid::Uuid::new_v4().to_string()).bind(room).bind(user).bind(prompt).bind(uuid::Uuid::new_v4().to_string()).bind(text).persistent(false).execute(&mut *tx).await.map_err(db)?;
    tx.commit().await.map_err(db)
}
