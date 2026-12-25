use super::*;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    sender_id: String,
    conversation_id: String,
    content: String,
    kind: String,
    expiry: Option<i32>,
    image: bool,
    video: bool,
    reply_message_id: Option<String>,
}
async fn save(app: &App, m: Message) -> Response {
    if m.content.is_empty() {
        return fail(StatusCode::BAD_REQUEST);
    }
    let row=sqlx::query_scalar::<_,Value>(r#"
 WITH saved AS (
 INSERT INTO "Messages" (id,"conversationId","senderId",content,type,"imageUrl","videoUrl","audioUrl","fileUrl","replyMessageId","isRead","isDelivered","selfDestructDuration")
 SELECT $1,$2,$3,$4,$5,CASE WHEN $6 THEN $4 END, CASE WHEN $7 THEN $4 END,CASE WHEN $5='audio' THEN $4 END,CASE WHEN $5='file' THEN $4 END,$8,false,true,$9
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
 "#).bind(uuid::Uuid::new_v4().to_string()).bind(m.conversation_id).bind(m.sender_id).bind(m.content).bind(m.kind).bind(m.image).bind(m.video).bind(m.reply_message_id).bind(m.expiry).persistent(false).fetch_optional(&app.pool).await;
    match row {
        Ok(Some(v)) => ok(v),
        Ok(None) => fail(StatusCode::FORBIDDEN),
        Err(e) => fail(db(e)),
    }
}
pub async fn send(
    State(a): State<Arc<App>>,
    Path(room): Path<String>,
    axum::Extension(io): axum::Extension<socketioxide::SocketIo>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let u = match account::identity(&a, &h).await {
        Ok(u) => u,
        Err(e) => return fail(e),
    };
    let id = account::get(&u, "id");
    let ids = match realtime::recipients(&a, &room, &id).await {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let content = v["content"].as_str().unwrap_or("").to_owned();
    let kind = v["type"].as_str().unwrap_or("text");
    let image = kind == "image" || content.starts_with("data:image");
    let video = kind == "video" || content.starts_with("data:video");
    let m = Message {
        sender_id: id.clone(),
        conversation_id: room.clone(),
        content,
        kind: if image {
            "image"
        } else if video {
            "video"
        } else {
            kind
        }
        .into(),
        image,
        video,
        expiry: v["selfDestructDuration"]
            .as_i64()
            .filter(|d| *d > 0 && *d <= 31536000)
            .map(|d| d as i32),
        reply_message_id: v["replyMessageId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    };
    let (status, Json(mut data)) = save(&a, m).await;
    if status != StatusCode::OK {
        return (status, Json(data));
    }
    if let Some(parent) = data["replyMessageId"].as_str() {
        if let Ok(Some(p))=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',p.id,'senderId',p."senderId",'senderName',u."fullName",'type',p.type,'isRecalled',p."isRecalled",'content',CASE WHEN p."isRecalled" THEN '' ELSE left(p.content,300) END) FROM "Messages" p LEFT JOIN "Users" u ON u.id=p."senderId" WHERE p.id=$1 AND p."conversationId"=$2 AND NOT coalesce($3=ANY(p."deletedBy"),false)"#).bind(parent).bind(&room).bind(&id).persistent(false).fetch_optional(&a.pool).await{data["replyMessage"]=p;}
    }
    data["clientTempId"] = v["clientTempId"].clone();
    data["Users"]["avatar"] = json!(format!("/api/users/{id}/avatar"));
    let _ = io.to(ids.clone()).emit("receive_message", &data).await;
    push::notify(
        a,
        ids.into_iter().filter(|peer| peer != &id).collect(),
        account::get(&u, "fullName"),
        if kind == "text" {
            account::get(&v, "content").chars().take(180).collect()
        } else {
            "Tệp đính kèm".into()
        },
        json!({"type":"chat","conversationId":room,"senderId":id,"messageId":data["id"]}),
    );
    (
        StatusCode::CREATED,
        Json(json!({"success":true,"data":data})),
    )
}
