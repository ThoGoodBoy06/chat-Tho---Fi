use super::*;
use account::get as field;
use socketioxide::{
    extract::{Data, SocketRef, State as Shared},
    handler::ConnectHandler,
    SocketIo,
};

pub fn mount(router: Router, app: Arc<App>) -> Router {
    let (layer, io) = SocketIo::builder().with_state(app.clone()).build_layer();
    io.ns("/", connect.with(auth));
    router
        .layer(axum::Extension(io))
        .layer(layer)
        .layer(tower_http::cors::CorsLayer::permissive())
}
async fn auth(
    s: SocketRef,
    Shared(a): Shared<Arc<App>>,
    Data(v): Data<Value>,
) -> Result<(), std::io::Error> {
    let denied = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "Unauthorized");
    let mut h = HeaderMap::new();
    h.insert(
        "authorization",
        format!("Bearer {}", field(&v, "token"))
            .parse()
            .map_err(|_| denied())?,
    );
    let u = account::identity(&a, &h).await.map_err(|_| denied())?;
    s.extensions.insert(field(&u, "id"));
    Ok(())
}
pub fn uid(s: &SocketRef) -> String {
    s.extensions.get::<String>().expect("authenticated user")
}
pub async fn recipients(a: &App, room: &str, user: &str) -> R<Vec<String>> {
    let ids = sqlx::query_scalar::<_, String>(
        r#"SELECT DISTINCT m."userId" FROM "ConversationMembers" m
 JOIN "Conversations" c ON c.id=m."conversationId" WHERE c.id=$1 AND m."userId" IS NOT NULL
 AND (c.type IS DISTINCT FROM 'private' OR NOT EXISTS (SELECT 1 FROM "Block" WHERE
 ("blockerId"=$2 AND "blockedId"=m."userId") OR ("blockedId"=$2 AND "blockerId"=m."userId")))"#,
    )
    .bind(room)
    .bind(user)
    .persistent(false)
    .fetch_all(&a.pool)
    .await
    .map_err(db)?;
    if !ids.iter().any(|id| id == user) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(ids)
}
async fn online(a: &App, io: &SocketIo, user: String, on: bool) {
    if !on && !io.within(user.clone()).sockets().is_empty() {
        return;
    }
    if sqlx::query(r#"UPDATE "Users" SET "isOnline"=$2,"lastActive"=now() WHERE id=$1"#)
        .bind(&user)
        .bind(on)
        .persistent(false)
        .execute(&a.pool)
        .await
        .is_ok()
    {
        let v = json!({"userId":user,"isOnline":on,"lastActive":sqlx_time()});
        for event in ["user_status_change", "user_status_changed"] {
            let _ = io.emit(event, &v).await;
        }
    }
}
async fn connect(s: SocketRef, Shared(a): Shared<Arc<App>>, io: SocketIo) {
    let id = uid(&s);
    for (event, op) in [
        ("pin_message", "pin"),
        ("react_message", "react"),
        ("recall_message", "recall"),
    ] {
        s.on(event,move |s:SocketRef,Shared(a):Shared<Arc<App>>,io:SocketIo,Data(v):Data<Value>|async move{let mid=field(&v,"messageId");if let Err(e)=actions::action(&a,&io,&uid(&s),&mid,op,v).await{let _=s.emit(if op=="pin"{"pin_error"}else{"message_error"},&fail(e).1.0);}});
    }
    s.join(id.clone());
    s.on("user_connected",async |s:SocketRef,Shared(a):Shared<Arc<App>>|{
      let user=uid(&s);
      if let Ok(requests)=sqlx::query_scalar::<_,Value>(r#"SELECT to_jsonb(r)||jsonb_build_object('requester',jsonb_build_object('id',u.id,'fullName',u."fullName",'avatar','/api/users/'||u.id||'/avatar')) FROM "FriendRequests" r JOIN "Users" u ON u.id=r."requesterId" WHERE r."receiverId"=$1 AND r.status='PENDING' ORDER BY r."createdAt" DESC"#).bind(&user).persistent(false).fetch_all(&a.pool).await{let _=s.emit("initial_friend_requests",&requests);}
    });
    s.on("unfriend_user",async |s:SocketRef,Shared(a):Shared<Arc<App>>,Data(v):Data<Value>|{
      let peer=field(&v,"friendId");let me=uid(&s);
      let gone=sqlx::query_scalar::<_,bool>(r#"SELECT NOT EXISTS (SELECT 1 FROM "FriendRequests" WHERE status='ACCEPTED' AND $1 IN ("requesterId","receiverId") AND $2 IN ("requesterId","receiverId"))"#).bind(&me).bind(&peer).persistent(false).fetch_one(&a.pool).await;
      if matches!(gone,Ok(true)){let _=s.emit("user_unfriended",&json!({"userId":peer}));}
    });
    calls::register(&s);
    friends::register(&s);
    rooms::register(&s);
    s.on_disconnect(
        async |s: SocketRef, Shared(a): Shared<Arc<App>>, io: SocketIo| {
            let id = uid(&s);
            tokio::time::sleep(Duration::from_secs(2)).await;
            online(&a, &io, id.clone(), false).await;
            calls::disconnect(&a, &io, &id).await;
        },
    );
    s.on(
        "go_online",
        async |s: SocketRef, Shared(a): Shared<Arc<App>>, io: SocketIo| {
            s.join(uid(&s));
            online(&a, &io, uid(&s), true).await;
        },
    );
    s.on(
        "go_offline",
        async |s: SocketRef, Shared(a): Shared<Arc<App>>, io: SocketIo| {
            s.leave(uid(&s));
            online(&a, &io, uid(&s), false).await;
        },
    );
    for event in ["join_room", "join_conversation"] {
        s.on(
            event,
            async |s: SocketRef, Shared(a): Shared<Arc<App>>, Data(room): Data<String>| {
                if recipients(&a, &room, &uid(&s)).await.is_ok() {
                    s.join(format!("chat:{room}"))
                }
            },
        );
    }
    for event in ["typing", "stop_typing", "stop-typing", "send_message"] {
        s.on(event,move |s:SocketRef,Shared(a):Shared<Arc<App>>,Data(v):Data<Value>|async move{
 let user=uid(&s);let room=field(&v,"conversationId");
 let Ok(mut ids)=recipients(&a,&room,&user).await else{return};
 ids.retain(|id|id!=&user);if ids.is_empty(){return}
 if event=="send_message"{
 let id=v["tempId"].as_str().map(str::to_owned).unwrap_or_else(||uuid::Uuid::new_v4().to_string());
 let msg=json!({"id":id,"clientTempId":v["tempId"],"status":"sent","conversationId":room,"senderId":user,
 "content":v["content"],"type":v["type"].as_str().unwrap_or("text"),"replyMessageId":v["replyMessageId"],"imageUrl":v["imageUrl"],"videoUrl":v["videoUrl"],"audioUrl":v["audioUrl"],
 "isRead":false,"isDelivered":true,"isRecalled":false,"createdAt":sqlx_time(),"_isSocketRelay":true});
 let _=s.to(ids).emit("receive_message",&msg).await;
 }else{
 let typing=event=="typing";let data=json!({"userId":user,"senderId":user,"conversationId":room,"isTyping":typing,"userName":v["userName"]});
 for name in if typing{["typing","user_typing"]}else{["stop_typing","user_stop_typing"]}{
 let _=s.to(ids.clone()).emit(name,&data).await;}
 }
 });
    }
    for name in ["mark_as_read", "mark_as_delivered", "mark_messages_read"] {
        s.on(name,move|s:SocketRef,Shared(a):Shared<Arc<App>>,io:SocketIo,Data(v):Data<Value>|async move{
 let _=receipt(&a,&io,&uid(&s),&v,name!="mark_as_delivered").await;
 });
    }
    tokio::spawn(async move {
        online(&a, &io, id, true).await;
    });
}
pub async fn receipt(a: &App, io: &SocketIo, user: &str, v: &Value, read: bool) -> R<()> {
    let message = v["messageId"].as_str();
    let room = if let Some(mid) = message {
        sqlx::query_scalar::<_, String>(r#"SELECT "conversationId" FROM "Messages" WHERE id=$1"#)
            .bind(mid)
            .persistent(false)
            .fetch_optional(&a.pool)
            .await
            .map_err(db)?
            .ok_or(StatusCode::NOT_FOUND)?
    } else {
        field(v, "conversationId")
    };
    let ids = recipients(a, &room, user).await?;
    sqlx::query(
        r#"UPDATE "Messages" SET "isRead"=coalesce("isRead",false) OR $4,"isDelivered"=true
 WHERE "conversationId"=$1 AND "senderId"<>$2 AND ($3 IS NULL OR id=$3) AND (NOT coalesce("isDelivered",false) OR ($4 AND NOT coalesce("isRead",false)))"#,
    )
    .bind(&room)
    .bind(user)
    .bind(message)
    .bind(read)
    .persistent(false)
    .execute(&a.pool)
    .await
    .map_err(db)?;
    let mut data = json!({"conversationId":room,"messageId":message,"readBy":user,"userId":user,"readAt":sqlx_time()});
    if read {
        if let Some((id,ts))=sqlx::query_as::<_,(String,Value)>(r#"SELECT id,to_jsonb("createdAt" AT TIME ZONE 'UTC') FROM "Messages" WHERE "conversationId"=$1 AND "senderId"<>$2 AND "isRead" AND ($3 IS NULL OR id=$3) ORDER BY "createdAt" DESC,id DESC LIMIT 1"#).bind(&room).bind(user).bind(message).persistent(false).fetch_optional(&a.pool).await.map_err(db)?{data["lastReadMessageId"]=json!(id);data["lastReadCreatedAt"]=ts;}
        let expiring=sqlx::query_as::<_,(String,i32)>(r#"UPDATE "Messages" SET "expiresAt"=now()+"selfDestructDuration"*interval '1 second' WHERE "conversationId"=$1 AND "senderId"<>$2 AND "isRead" AND "expiresAt" IS NULL AND "selfDestructDuration">0 RETURNING id,"selfDestructDuration""#).bind(&room).bind(user).persistent(false).fetch_all(&a.pool).await.map_err(db)?;
        for (id, delay) in expiring {
            let events = io.clone();
            let db = a.pool.clone();
            let room = room.clone();
            let ids = ids.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(delay as u64)).await;
                if sqlx::query(r#"DELETE FROM "Messages" WHERE id=$1 AND "expiresAt"<=now() AND "selfDestructDuration">0"#).bind(&id).persistent(false).execute(&db).await.is_ok_and(|r|r.rows_affected()==1){
 let _=events.to(ids).emit("message_self_destructed",&json!({"messageId":id,"conversationId":room})).await;}
            });
        }
    }
    let event = if !read {
        "message_delivered"
    } else if message.is_some() {
        "message_read"
    } else {
        "messages_read"
    };
    let _ = io.to(ids).emit(event, &data).await;
    Ok(())
}
