use super::*;
use account::get as field;
use axum::{
    routing::{delete, patch, post, put},
    Extension,
};
use socketioxide::{
    extract::{Data, SocketRef, State as Shared},
    SocketIo,
};
type A = State<Arc<App>>;
type Io = Extension<SocketIo>;
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/chat/conversations", post(create))
        .route("/api/chat/block", post(block))
        .route("/api/chat/conversations/{room}", delete(hide))
        .route("/api/chat/conversations/{room}/theme", patch(theme))
        .route(
            "/api/chat/conversations/{room}/nickname",
            patch(nickname).post(nickname),
        )
        .route(
            "/api/chat/conversations/{room}/members/{target}/nickname",
            put(member).post(member).patch(member),
        )
        .route("/api/chat/{room}/members/{target}/nickname", put(member))
        .route("/api/chat/messages/forward", post(forward))
}
pub fn register(s: &SocketRef) {
    for name in [
        "change_nickname",
        "update_nickname",
        "update_conversation_theme",
    ] {
        s.on(name,move|s:SocketRef,Shared(a):Shared<Arc<App>>,io:SocketIo,Data(v):Data<Value>|async move{
 let uid=realtime::uid(&s);
 let _=update(&a,&io,&uid,&field(&v,"conversationId"),&v,name=="update_conversation_theme").await;
 });
    }
}
async fn create(State(a): A, h: HeaderMap, Json(v): Json<Value>) -> Response {
    pair(&a, h, None, v).await.unwrap_or_else(fail)
}
async fn block(State(a): A, Extension(io): Io, h: HeaderMap, Json(v): Json<Value>) -> Response {
    pair(&a, h, Some(io), v).await.unwrap_or_else(fail)
}
async fn pair(a: &App, h: HeaderMap, io: Option<SocketIo>, v: Value) -> R<Response> {
    let u = account::identity(a, &h).await?;
    let me = field(&u, "id");
    let peer = field(
        &v,
        if io.is_some() {
            "targetUserId"
        } else {
            "receiverId"
        },
    );
    if peer.is_empty() || peer == me {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut tx = a.pool.begin().await.map_err(db)?;
    let ids = sqlx::query_scalar::<_, String>(
        r#"SELECT id FROM "Users" WHERE id IN ($1,$2) ORDER BY id FOR UPDATE"#,
    )
    .bind(&me)
    .bind(&peer)
    .persistent(false)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    if ids.len() != 2 {
        return Err(StatusCode::NOT_FOUND);
    }
    let existing=sqlx::query_scalar::<_,String>(r#"SELECT c.id FROM "Conversations" c JOIN "ConversationMembers" m ON m."conversationId"=c.id WHERE c.type='private' AND m."userId" IN ($1,$2) GROUP BY c.id HAVING count(DISTINCT m."userId")=2 LIMIT 1"#).bind(&me).bind(&peer).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?;
    if let Some(io) = io {
        let action = field(&v, "action");
        let n=match action.as_str(){
 "block"=>sqlx::query(r#"INSERT INTO "Block"(id,"blockerId","blockedId") SELECT $1,$2,$3 WHERE NOT EXISTS(SELECT 1 FROM "Block" WHERE "blockerId"=$2 AND "blockedId"=$3)"#).bind(id()).bind(&me).bind(&peer).persistent(false).execute(&mut *tx).await,
 "unblock"=>sqlx::query(r#"DELETE FROM "Block" WHERE "blockerId"=$1 AND "blockedId"=$2"#).bind(&me).bind(&peer).persistent(false).execute(&mut *tx).await,
 _=>return Err(StatusCode::BAD_REQUEST)
 }.map_err(db)?.rows_affected();
        let msg = if let Some(room) = existing.filter(|_| n > 0) {
            let label = if action == "block" {
                "chặn"
            } else {
                "bỏ chặn"
            };
            Some(
                system(
                    &mut tx,
                    &room,
                    &me,
                    format!("{} đã {label} cuộc trò chuyện này.", field(&u, "fullName")),
                )
                .await?,
            )
        } else {
            None
        };
        tx.commit().await.map_err(db)?;
        let data = json!({"blockerId":me,"blockedId":peer,"action":action});
        let _ = io.to(ids.clone()).emit("block_status_changed", &data).await;
        if let Some(msg) = msg {
            let _ = io.to(ids).emit("receive_message", &msg).await;
        }
        return Ok(ok(json!({"success":true,"data":data})));
    }
    if let Some(room) = existing {
        return Ok(ok(json!({"success":true,"data":{"id":room}})));
    }
    let room = id();
    let row=sqlx::query_scalar::<_,Value>(r#"INSERT INTO "Conversations" AS c(id,type,"createdBy") VALUES($1,'private',$2) RETURNING to_jsonb(c)"#).bind(&room).bind(&me).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
    sqlx::query(r#"INSERT INTO "ConversationMembers"(id,"conversationId","userId") VALUES($1,$2,$3),($4,$2,$5)"#).bind(id()).bind(&room).bind(&me).bind(id()).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"success":true,"data":row})),
    ))
}
async fn system(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    room: &str,
    user: &str,
    text: String,
) -> R<Value> {
    sqlx::query_scalar(r#"INSERT INTO "Messages" AS m (id,"conversationId","senderId",type,content) VALUES($1,$2,$3,'system',$4) RETURNING to_jsonb(m)"#).bind(id()).bind(room).bind(user).bind(text).persistent(false).fetch_one(&mut **tx).await.map_err(db)
}
async fn hide(State(a): A, Extension(io): Io, h: HeaderMap, Path(room): Path<String>) -> Response {
    let fut = async {
        let me = field(&account::identity(&a, &h).await?, "id");
        let mut tx = a.pool.begin().await.map_err(db)?;
        let n=sqlx::query(r#"UPDATE "ConversationMembers" SET "deletedAt"=now() WHERE "conversationId"=$1 AND "userId"=$2"#).bind(&room).bind(&me).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
        if n == 0 {
            return Err(StatusCode::FORBIDDEN);
        }
        sqlx::query(r#"UPDATE "Messages" SET "deletedBy"=array_append("deletedBy",$2) WHERE "conversationId"=$1 AND NOT coalesce($2=ANY("deletedBy"),false)"#).bind(&room).bind(&me).persistent(false).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        let _ = io
            .to(me)
            .emit("conversation_deleted", &json!({"conversationId":room}))
            .await;
        Ok(ok(json!({"success":true})))
    };
    fut.await.unwrap_or_else(fail)
}
async fn member(
    a: A,
    io: Io,
    h: HeaderMap,
    Path((room, target)): Path<(String, String)>,
    Json(mut v): Json<Value>,
) -> Response {
    if !v.is_object() {
        return fail(StatusCode::BAD_REQUEST);
    }
    v["targetUserId"] = json!(target);
    nickname(a, io, h, Path(room), Json(v)).await
}
async fn nickname(
    State(a): A,
    Extension(io): Io,
    h: HeaderMap,
    Path(room): Path<String>,
    Json(v): Json<Value>,
) -> Response {
    edit(a, io, h, room, v, false).await
}
async fn theme(
    State(a): A,
    Extension(io): Io,
    h: HeaderMap,
    Path(room): Path<String>,
    Json(v): Json<Value>,
) -> Response {
    edit(a, io, h, room, v, true).await
}
async fn edit(
    a: Arc<App>,
    io: SocketIo,
    h: HeaderMap,
    room: String,
    v: Value,
    is_theme: bool,
) -> Response {
    match account::identity(&a, &h).await {
        Ok(u) => update(&a, &io, &field(&u, "id"), &room, &v, is_theme)
            .await
            .unwrap_or_else(fail),
        Err(e) => fail(e),
    }
}
async fn update(
    a: &App,
    io: &SocketIo,
    user: &str,
    room: &str,
    v: &Value,
    is_theme: bool,
) -> R<Response> {
    let ids = realtime::recipients(a, room, user).await?;
    let mut tx = a.pool.begin().await.map_err(db)?;
    let mut data = json!({"conversationId":room,"conversation_id":room});
    let text = if is_theme {
        let t = field(v, "theme");
        if !matches!(
            t.as_str(),
            "classic" | "sunset" | "ocean" | "berry" | "emerald" | "love" | "default"
        ) {
            return Err(StatusCode::BAD_REQUEST);
        }
        sqlx::query(r#"UPDATE "Conversations" SET theme=$2 WHERE id=$1"#)
            .bind(room)
            .bind(&t)
            .persistent(false)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        data["theme"] = json!(t);
        format!("Đã thay đổi chủ đề thành {t}")
    } else {
        let target = v["targetUserId"]
            .as_str()
            .or(v["userId"].as_str())
            .unwrap_or("");
        let nick = v["nickname"]
            .as_str()
            .or(v["newNickname"].as_str())
            .map(str::trim)
            .filter(|n| !n.is_empty());
        let n=sqlx::query(r#"UPDATE "ConversationMembers" SET nickname=$3 WHERE "conversationId"=$1 AND "userId"=$2"#).bind(room).bind(target).bind(nick).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
        if n == 0 {
            return Err(StatusCode::NOT_FOUND);
        }
        let names=sqlx::query_scalar::<_,Value>(r#"UPDATE "Conversations" SET nicknames=CASE WHEN $3::text IS NULL THEN coalesce(nicknames,'{}')-$2::text ELSE coalesce(nicknames,'{}')||jsonb_build_object($2::text,$3::text) END WHERE id=$1 RETURNING nicknames"#).bind(room).bind(target).bind(nick).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
        data = json!({"conversationId":room,"targetUserId":target,"userId":target,"nickname":nick,"newNickname":nick,"nicknames":names});
        json!({"action":"nickname","actorId":user,"targetId":target,"nickname":nick,"text":"Đã cập nhật biệt danh"}).to_string()
    };
    let msg = system(&mut tx, room, user, text).await?;
    tx.commit().await.map_err(db)?;
    data["systemMessage"] = msg.clone();
    if !is_theme {
        let _ = io.to(ids.clone()).emit("nickname_changed", &data).await;
    }
    let _ = io
        .to(ids.clone())
        .emit(
            if is_theme {
                "conversation_theme_updated"
            } else {
                "conversation_nicknames_updated"
            },
            &data,
        )
        .await;
    let _ = io.to(ids).emit("receive_message", &msg).await;
    Ok(ok(json!({"success":true,"data":data})))
}
async fn forward(State(a): A, Extension(io): Io, h: HeaderMap, Json(v): Json<Value>) -> Response {
    let fut = async {
        let u = account::identity(&a, &h).await?;
        let me = field(&u, "id");
        let rooms = v["conversationIds"]
            .as_array()
            .ok_or(StatusCode::BAD_REQUEST)?;
        let one = vec![v["messageId"].clone()];
        let msgs = v["messageIds"]
            .as_array()
            .filter(|v| !v.is_empty())
            .unwrap_or(&one);
        if rooms.is_empty() || msgs.len().saturating_mul(rooms.len()) > 500 {
            return Err(StatusCode::BAD_REQUEST);
        }
        let mut targets = vec![];
        for r in rooms {
            let room = r.as_str().ok_or(StatusCode::BAD_REQUEST)?;
            targets.push((room, realtime::recipients(&a, room, &me).await?));
        }
        let mut tx = a.pool.begin().await.map_err(db)?;
        let mut results = vec![];
        for mid in msgs {
            for (room, _) in &targets {
                let mut row=sqlx::query_scalar::<_,Value>(r#"INSERT INTO "Messages" AS m(id,"conversationId","senderId",content,type,"imageUrl","videoUrl","audioUrl","fileUrl","isForwarded","isDelivered")
 SELECT $1,$2,$3,s.content,s.type,s."imageUrl",s."videoUrl",s."audioUrl",s."fileUrl",true,true FROM "Messages" s
 WHERE s.id=$4 AND NOT coalesce(s."isRecalled",false) AND NOT coalesce($3=ANY(s."deletedBy"),false)
 AND EXISTS(SELECT 1 FROM "ConversationMembers" c WHERE c."conversationId"=s."conversationId" AND c."userId"=$3 AND (c."deletedAt" IS NULL OR s."createdAt">c."deletedAt"))
 RETURNING to_jsonb(m)"#).bind(id()).bind(room).bind(&me).bind(mid.as_str()).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?.ok_or(StatusCode::NOT_FOUND)?;
                row["Users"] = json!({"id":me,"fullName":u["fullName"],"avatar":u["avatar"]});
                results.push(row);
            }
        }
        tx.commit().await.map_err(db)?;
        for (row, (_, ids)) in results.iter().zip(targets.iter().cycle()) {
            let _ = io.to(ids.clone()).emit("receive_message", row).await;
        }
        Ok((
            StatusCode::CREATED,
            Json(json!({"success":true,"data":results})),
        ))
    };
    fut.await.unwrap_or_else(fail)
}
