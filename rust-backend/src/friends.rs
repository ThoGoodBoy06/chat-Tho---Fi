use super::*;
use account::get as field;
use axum::{
    routing::{delete, post},
    Extension,
};
use socketioxide::{
    extract::{Data, SocketRef, State as Shared},
    SocketIo,
};
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/users/friend-requests", post(send))
        .route("/api/users/friend-requests/{id}/accept", post(accept))
        .route("/api/users/friend-requests/{id}/reject", post(reject))
        .route("/api/users/friend-requests/{id}/cancel", post(cancel))
        .route("/api/users/friend-requests/cancel", post(cancel_body))
        .route("/api/users/friends/{id}", delete(unfriend))
        .route("/api/users/friends/{id}/delete", post(unfriend))
        .route("/api/users/friends/delete", post(unfriend_body))
}
macro_rules! by_path {
    ($name:ident) => {
        async fn $name(
            State(a): State<Arc<App>>,
            Extension(io): Extension<SocketIo>,
            h: HeaderMap,
            Path(key): Path<String>,
        ) -> Response {
            run(&a, &io, h, &key, stringify!($name)).await
        }
    };
}
by_path!(accept);
by_path!(reject);
by_path!(cancel);
by_path!(unfriend);
macro_rules! by_body {
    ($name:ident,$op:literal) => {
        async fn $name(
            State(a): State<Arc<App>>,
            Extension(io): Extension<SocketIo>,
            h: HeaderMap,
            Json(v): Json<Value>,
        ) -> Response {
            let key = ["receiverId", "targetUserId", "friendId", "userId"]
                .into_iter()
                .find_map(|k| v[k].as_str())
                .unwrap_or("");
            run(&a, &io, h, key, $op).await
        }
    };
}
by_body!(send, "send");
by_body!(cancel_body, "cancel");
by_body!(unfriend_body, "unfriend");
async fn run(a: &App, io: &SocketIo, h: HeaderMap, key: &str, op: &str) -> Response {
    match account::identity(a, &h).await {
        Ok(u) => change(a, io, &field(&u, "id"), key, op)
            .await
            .unwrap_or_else(fail),
        Err(e) => fail(e),
    }
}
pub fn register(s: &SocketRef) {
    for (name, op, key) in [
        ("send_friend_request", "send", "receiverId"),
        ("accept_friend_request", "accept", "requestId"),
        ("reject_friend_request", "reject", "requestId"),
    ] {
        s.on(name,move|s:SocketRef,Shared(a):Shared<Arc<App>>,io:SocketIo,Data(v):Data<Value>|async move{
 if let Err(e)=change(&a,&io,&realtime::uid(&s),&field(&v,key),op).await{let _=s.emit("friend_request_failed",&fail(e).1.0);}
 });
    }
}
async fn change(a: &App, io: &SocketIo, user: &str, key: &str, op: &str) -> R<Response> {
    if user == key || key.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut tx = a.pool.begin().await.map_err(db)?;
    let peer = if matches!(op, "accept" | "reject") {
        sqlx::query_scalar::<_,String>(r#"SELECT "requesterId" FROM "FriendRequests" WHERE (id=$1 OR "requesterId"=$1) AND "receiverId"=$2 AND status='PENDING' ORDER BY (id=$1) DESC LIMIT 1"#).bind(key).bind(user).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?.ok_or(StatusCode::NOT_FOUND)?
    } else {
        key.to_owned()
    };
    let pair=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',id,'fullName',"fullName",'avatar','/api/users/'||id||'/avatar') FROM "Users" WHERE id IN ($1,$2) ORDER BY id FOR UPDATE"#).bind(user).bind(&peer).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
    if pair.len() != 2 {
        return Err(StatusCode::NOT_FOUND);
    }
    let mine = pair.iter().find(|v| v["id"] == user).unwrap();
    let other = pair.iter().find(|v| v["id"] == peer).unwrap();
    if matches!(op,"send"|"accept")&&sqlx::query_scalar::<_,bool>(r#"SELECT EXISTS(SELECT 1 FROM "Block" WHERE ("blockerId"=$1 AND "blockedId"=$2) OR ("blockerId"=$2 AND "blockedId"=$1))"#).bind(user).bind(&peer).persistent(false).fetch_one(&mut *tx).await.map_err(db)?{return Err(StatusCode::FORBIDDEN)}
    let mut data = Value::Null;
    match op {
        "send" => {
            let found=sqlx::query_scalar::<_,bool>(r#"SELECT EXISTS(SELECT 1 FROM "FriendRequests" WHERE status IN ('PENDING','ACCEPTED') AND (("requesterId"=$1 AND "receiverId"=$2) OR ("requesterId"=$2 AND "receiverId"=$1)))"#).bind(user).bind(&peer).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
            if found {
                return Err(StatusCode::BAD_REQUEST);
            }
            sqlx::query(r#"DELETE FROM "FriendRequests" WHERE "requesterId"=$1 AND "receiverId"=$2 AND status='REJECTED'"#).bind(user).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?;
            data=sqlx::query_scalar(r#"INSERT INTO "FriendRequests" AS r (id,"requesterId","receiverId",status,"updatedAt") VALUES($1,$2,$3,'PENDING',now()) RETURNING to_jsonb(r)"#).bind(id()).bind(user).bind(&peer).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
            data["requester"] = mine.clone();
            data["senderId"] = json!(user);
        }
        "accept" | "reject" => {
            data=sqlx::query_scalar(r#"UPDATE "FriendRequests" r SET status=$3,"updatedAt"=now() WHERE "requesterId"=$1 AND "receiverId"=$2 AND status='PENDING' AND (id=$4 OR "requesterId"=$4) RETURNING to_jsonb(r)"#).bind(&peer).bind(user).bind(if op=="accept"{"ACCEPTED"}else{"REJECTED"}).bind(key).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?.ok_or(StatusCode::NOT_FOUND)?;
            if op == "accept" {
                sqlx::query(r#"INSERT INTO "Friends"(id,"senderId","receiverId",status) VALUES($1,$2,$3,'accepted')"#).bind(id()).bind(&peer).bind(user).persistent(false).execute(&mut *tx).await.map_err(db)?;
                sqlx::query(r#"INSERT INTO "Notifications"(id,"senderId","userId",type,content) VALUES($1,$2,$3,'FRIEND_ACCEPTED','đã chấp nhận lời mời kết bạn của bạn')"#).bind(id()).bind(user).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?;
                let room = id();
                let added=sqlx::query(r#"INSERT INTO "Conversations"(id,type,"createdBy") SELECT $1,'private',$2 WHERE NOT EXISTS(SELECT 1 FROM "Conversations" c JOIN "ConversationMembers" m ON m."conversationId"=c.id WHERE c.type='private' AND m."userId" IN ($2,$3) GROUP BY c.id HAVING count(DISTINCT m."userId")=2)"#).bind(&room).bind(user).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
                if added == 1 {
                    sqlx::query(r#"INSERT INTO "ConversationMembers"(id,"conversationId","userId") VALUES($1,$2,$3),($4,$2,$5)"#).bind(id()).bind(room).bind(user).bind(id()).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?;
                }
            }
        }
        "cancel" => {
            let n=sqlx::query(r#"DELETE FROM "FriendRequests" WHERE "requesterId"=$1 AND "receiverId"=$2 AND status='PENDING'"#).bind(user).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
            if n == 0 {
                return Err(StatusCode::NOT_FOUND);
            }
        }
        "unfriend" => {
            let n=sqlx::query(r#"DELETE FROM "FriendRequests" WHERE status='ACCEPTED' AND (("requesterId"=$1 AND "receiverId"=$2) OR ("requesterId"=$2 AND "receiverId"=$1))"#).bind(user).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
            let m=sqlx::query(r#"DELETE FROM "Friends" WHERE upper(status)='ACCEPTED' AND (("senderId"=$1 AND "receiverId"=$2) OR ("senderId"=$2 AND "receiverId"=$1))"#).bind(user).bind(&peer).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
            if n + m == 0 {
                return Err(StatusCode::NOT_FOUND);
            }
            let rooms=sqlx::query_scalar::<_,String>(r#"SELECT c.id FROM "Conversations" c JOIN "ConversationMembers" m ON m."conversationId"=c.id WHERE c.type='private' GROUP BY c.id HAVING count(*)=2 AND count(DISTINCT m."userId") FILTER (WHERE m."userId" IN ($1,$2))=2"#).bind(user).bind(&peer).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
            for sql in [
                r#"DELETE FROM "Messages" WHERE "conversationId"=ANY($1)"#,
                r#"DELETE FROM "ConversationMembers" WHERE "conversationId"=ANY($1)"#,
                r#"DELETE FROM "Conversations" WHERE id=ANY($1)"#,
            ] {
                sqlx::query(sql)
                    .bind(&rooms)
                    .persistent(false)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
            }
        }
        _ => return Err(StatusCode::BAD_REQUEST),
    }
    tx.commit().await.map_err(db)?;
    let us = user.to_owned();
    match op {
        "send" => {
            let _ = io.to(peer.clone()).emit("new_friend_request", &data).await;
            let _ = io
                .to(peer.clone())
                .emit(
                    "friend_request_updated",
                    &json!({"type":"SEND","senderId":user}),
                )
                .await;
            let _ = io
                .to(us)
                .emit("friend_request_sent", &json!({"receiverId":peer}))
                .await;
        }
        "accept" => {
            let _ = io
                .to(peer.clone())
                .emit(
                    "friend_request_accepted",
                    &json!({"userId":user,"friend":mine}),
                )
                .await;
            let _ = io
                .to(us.clone())
                .emit(
                    "friend_request_accepted",
                    &json!({"userId":peer,"friend":other}),
                )
                .await;
            let _ = io.to(us).emit("you_accepted_friend_request", other).await;
        }
        "unfriend" => {
            for (to, from) in [(us.clone(), peer.clone()), (peer, us)] {
                let _ = io
                    .to(to.clone())
                    .emit("user_unfriended", &json!({"userId":from,"friendId":from}))
                    .await;
                let _ = io
                    .to(to)
                    .emit("unfriended", &json!({"unfriendedBy":from}))
                    .await;
            }
        }
        _ => {
            let _ = io
                .to(peer.clone())
                .emit(
                    "new_friend_request",
                    &json!({"canceled":op=="cancel","rejected":op=="reject"}),
                )
                .await;
            if op == "reject" {
                let _ = io
                    .to(peer)
                    .emit("friend_request_rejected", &json!({"receiverId":user}))
                    .await;
            }
        }
    }
    Ok(ok(json!({"success":true,"data":data})))
}
