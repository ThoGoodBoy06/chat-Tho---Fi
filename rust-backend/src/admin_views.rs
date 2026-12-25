use super::*;
use account::get as field;
use axum::Extension;
use socketioxide::SocketIo;
type A = State<Arc<App>>;
type Io = Extension<SocketIo>;
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/calls/active", get(active))
        .route("/calls/stats", get(calls))
        .route("/system/health", get(health))
        .route("/media/stats", get(media))
        .route("/media/gallery", get(gallery))
        .route("/messages/lookup", get(lookup))
        .route("/conversations", get(conversations))
        .route("/conversations/{room}/messages", get(history))
        .route("/messages/{id}", axum::routing::delete(remove))
}
async fn health(State(a): A, Extension(io): Io) -> Response {
    let now = std::time::Instant::now();
    let connected = sqlx::query("SELECT 1")
        .persistent(false)
        .execute(&a.pool)
        .await
        .is_ok();
    let clients = io.sockets();
    let unique = clients
        .iter()
        .map(realtime::uid)
        .collect::<std::collections::HashSet<_>>();
    admin::data(
        json!({"engine":"Rust","platform":env::consts::OS,"uptimeSeconds":a.started.elapsed().as_secs(),"database":{"connected":connected,"latencyMs":now.elapsed().as_millis()},"socketIO":{"connectedClients":clients.len(),"registeredUsers":unique.len()},"timestamp":sqlx_time()}),
    )
}
async fn active(State(a): A) -> Response {
    admin::data(a.calls.list().await)
}
async fn calls(State(a): A) -> Response {
    let r=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('totalMissedCalls',count(*),'recentCalls',coalesce((SELECT json_agg(t) FROM (SELECT m.id,coalesce(u."fullName",'Ẩn danh') AS "callerName",m."conversationId",m.content,m."createdAt" FROM "Messages" m LEFT JOIN "Users" u ON m."senderId"=u.id WHERE m.type='missed_call' ORDER BY m."createdAt" DESC LIMIT 20)t),'[]'::json)) FROM "Messages" WHERE type='missed_call'"#).persistent(false).fetch_one(&a.pool).await;
    match r {
        Ok(v) => admin::data(v),
        Err(e) => fail(db(e)),
    }
}
async fn media(State(a): A) -> Response {
    let r=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('images',count(*) FILTER(WHERE type='image'),'videos',count(*) FILTER(WHERE type='video'),'audios',count(*) FILTER(WHERE type='audio'),'files',count(*) FILTER(WHERE type='file'),'avatars',(SELECT count(*) FROM "Users" WHERE avatar IS NOT NULL)) FROM "Messages""#).persistent(false).fetch_one(&a.pool).await;
    match r {
        Ok(mut v) => {
            v["total"] = json!(v
                .as_object()
                .unwrap()
                .values()
                .filter_map(Value::as_u64)
                .sum::<u64>());
            admin::data(
                json!({"counts":v,"storageBackends":{"supabase":{"configured":env::var("SUPABASE_URL").is_ok()},"cloudflareR2":{"configured":env::var("R2_ACCOUNT_ID").is_ok(),"bucket":env::var("R2_BUCKET_NAME").unwrap_or_else(|_|"tho-fi-media".into())}}}),
            )
        }
        Err(e) => fail(db(e)),
    }
}
const ROOMS: &str = r#"SELECT json_build_object('id',c.id,'type',c.type,'name',coalesce(c.name,people.labels,'Nhóm chat'),'avatar',c.avatar,'createdAt',c."createdAt",'members',coalesce(people.members,'[]'::json),'messageCount',(SELECT count(*) FROM "Messages" WHERE "conversationId"=c.id))
 FROM "Conversations" c LEFT JOIN LATERAL (SELECT string_agg(u."fullName",' - ') AS labels,json_agg(json_build_object('id',u.id,'fullName',u."fullName",'username',u.username,'role',m.role)) AS members FROM "ConversationMembers" m JOIN "Users" u ON u.id=m."userId" WHERE m."conversationId"=c.id) people ON true"#;
async fn conversations(State(a): A) -> Response {
    match sqlx::query_scalar::<_, Value>(&format!(
        r#"{ROOMS} ORDER BY c."createdAt" DESC LIMIT 100"#
    ))
    .persistent(false)
    .fetch_all(&a.pool)
    .await
    {
        Ok(rows) => admin::data(json!(rows)),
        Err(e) => fail(db(e)),
    }
}
async fn history(State(a): A, Path(room): Path<String>, Query(q): Query<Value>) -> Response {
    messages(&a, q, Some(room), false)
        .await
        .unwrap_or_else(fail)
}
async fn gallery(State(a): A, Query(q): Query<Value>) -> Response {
    messages(&a, q, None, true).await.unwrap_or_else(fail)
}
async fn lookup(State(a): A, Query(q): Query<Value>) -> Response {
    messages(&a, q, None, false).await.unwrap_or_else(fail)
}
async fn messages(a: &App, q: Value, room: Option<String>, gallery: bool) -> R<Response> {
    let (page, limit) = admin::page(&q);
    let kind = field(&q, "type");
    let sender = field(&q, "senderId");
    let receiver = field(&q, "receiverId");
    let mut rows=sqlx::query_scalar::<_,Value>(r#"SELECT jsonb_build_object('id',m.id,'conversationId',c.id,'conversationType',c.type,'conversationName',c.name,'isDirect',c.type='private',
 'senderId',u.id,'senderName',u."fullName",'senderUsername',u.username,'senderAvatar','/api/users/'||u.id||'/avatar',
 'receiverId',r.id,'receiverName',coalesce(r."fullName",c.name),'receiverUsername',r.username,'receiverAvatar','/api/users/'||r.id||'/avatar',
 'type',m.type,'content',m.content,'imageUrl',m."imageUrl",'videoUrl',m."videoUrl",'audioUrl',m."audioUrl",'fileUrl',m."fileUrl",'isRecalled',m."isRecalled",'createdAt',m."createdAt" AT TIME ZONE 'UTC','total',count(*) over())
 FROM "Messages" m JOIN "Conversations" c ON c.id=m."conversationId" LEFT JOIN "Users" u ON u.id=m."senderId"
 LEFT JOIN LATERAL (SELECT p.id,p."fullName",p.username FROM "ConversationMembers" cm JOIN "Users" p ON p.id=cm."userId" WHERE cm."conversationId"=c.id AND cm."userId"<>m."senderId" AND c.type='private' LIMIT 1) r ON true
 WHERE ($1 IS NULL OR c.id=$1) AND (NOT $2 OR m.type IN ('image','video','audio','file'))
 AND ($3 IN ('all','') OR m.type=$3) AND ($4='' OR strpos(lower(m.content),lower($4))>0)
 AND ((($5='' OR u.id=$5) AND ($6='' OR r.id=$6)) OR ($7 AND u.id=$6 AND r.id=$5))
 ORDER BY m."createdAt" DESC,m.id DESC LIMIT $8 OFFSET $9"#)
 .bind(&room).bind(gallery||q["onlyMedia"]=="true").bind(kind).bind(field(&q,"search")).bind(sender).bind(receiver).bind(q["bidirectional"]=="true").bind(limit).bind((page-1)*limit).persistent(false).fetch_all(&a.pool).await.map_err(db)?;
    let total = rows
        .first()
        .and_then(|v| v["total"].as_i64())
        .unwrap_or_default();
    for row in &mut rows {
        row.as_object_mut().unwrap().remove("total");
    }
    let conv = if let Some(id) = room {
        rows.reverse();
        sqlx::query_scalar::<_, Value>(&format!("{ROOMS} WHERE c.id=$1"))
            .bind(id)
            .persistent(false)
            .fetch_optional(&a.pool)
            .await
            .map_err(db)?
    } else {
        None
    };
    Ok(ok(
        json!({"success":true,"data":rows,"conversation":conv,"pagination":{"page":page,"limit":limit,"total":total,"totalPages":(total+limit-1)/limit}}),
    ))
}
async fn remove(
    State(a): A,
    Extension(io): Io,
    Extension(u): Extension<Value>,
    Path(id): Path<String>,
) -> Response {
    let fut = async {
        let mut tx = a.pool.begin().await.map_err(db)?;
        let room = sqlx::query_scalar::<_, String>(
            r#"DELETE FROM "Messages" WHERE id=$1 RETURNING "conversationId""#,
        )
        .bind(&id)
        .persistent(false)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(StatusCode::NOT_FOUND)?;
        let users=sqlx::query_scalar::<_,String>(r#"SELECT "userId" FROM "ConversationMembers" WHERE "conversationId"=$1 AND "userId" IS NOT NULL"#).bind(&room).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
        admin::log(
            &mut tx,
            &u,
            "MESSAGE_DELETE",
            &id,
            json!({"conversationId":room}),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        let _ = io
            .to(users)
            .emit(
                "message_deleted",
                &json!({"conversationId":room,"messageId":id}),
            )
            .await;
        Ok(ok(json!({"success":true})))
    };
    fut.await.unwrap_or_else(fail)
}
