use super::*;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    sender_id: String,
    conversation_id: String,
    content: String,
    kind: String,
    image: bool,
    video: bool,
    reply_message_id: Option<String>,
}
type Writer = (Arc<App>, String);
async fn store(State((app, key)): State<Writer>, h: HeaderMap, Json(m): Json<Message>) -> Response {
    if h.get("x-writer").and_then(|v| v.to_str().ok()) != Some(key.as_str()) {
        return fail(StatusCode::FORBIDDEN);
    }
    if m.content.is_empty() {
        return fail(StatusCode::BAD_REQUEST);
    }
    let row=sqlx::query_scalar::<_,Value>(r#"
 WITH saved AS (
 INSERT INTO "Messages" (id,"conversationId","senderId",content,type,"imageUrl","videoUrl","replyMessageId","isRead","isDelivered")
 SELECT $1,$2,$3,$4,$5,CASE WHEN $6 THEN $4 END, CASE WHEN $7 THEN $4 END,$8,false,true
 FROM "Conversations" c
 WHERE c.id=$2 AND EXISTS (SELECT 1 FROM "ConversationMembers" WHERE "conversationId"=$2 AND "userId"=$3)
 AND (c.type IS DISTINCT FROM 'private' OR NOT EXISTS (
  SELECT 1 FROM "ConversationMembers" other JOIN "Block" b ON
   (b."blockerId"=$3 AND b."blockedId"=other."userId") OR (b."blockedId"=$3 AND b."blockerId"=other."userId")
  WHERE other."conversationId"=$2 AND other."userId"<>$3))
 AND ($8 IS NULL OR EXISTS (SELECT 1 FROM "Messages" WHERE id=$8 AND "conversationId"=$2))
 RETURNING *
 )
 SELECT to_jsonb(s) || jsonb_build_object('Users',jsonb_build_object('id',u.id,'fullName',u."fullName"),
 'createdAt',s."createdAt" AT TIME ZONE 'UTC','updatedAt',s."updatedAt" AT TIME ZONE 'UTC')
 FROM saved s JOIN "Users" u ON u.id=s."senderId"
 "#).bind(uuid::Uuid::new_v4().to_string()).bind(m.conversation_id).bind(m.sender_id).bind(m.content).bind(m.kind).bind(m.image).bind(m.video).bind(m.reply_message_id).persistent(false).fetch_optional(&app.pool).await;
    match row {
        Ok(Some(v)) => ok(v),
        Ok(None) => fail(StatusCode::FORBIDDEN),
        Err(e) => fail(db(e)),
    }
}
pub async fn start(app: Arc<App>) -> (String, String) {
    let inner = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = inner.local_addr().unwrap();
    let key = uuid::Uuid::new_v4().to_string();
    let router = Router::new()
        .route("/save", axum::routing::post(store))
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024 * 1024))
        .with_state((app, key.clone()));
    tokio::spawn(async move {
        axum::serve(inner, router).await.unwrap();
    });
    (format!("http://{addr}/save"), key)
}
