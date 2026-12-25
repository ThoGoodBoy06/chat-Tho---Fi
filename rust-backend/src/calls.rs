use super::*;
use crate::{account::get as field, realtime::uid};
use socketioxide::{
    extract::{AckSender, Data, SocketRef, State as Shared},
    SocketIo,
};
use std::collections::HashMap;
use tokio::sync::Mutex;

#[derive(Clone)]
struct Call {
    caller: String,
    callee: String,
    id: String,
    room: String,
    incoming: Value,
    answered: Option<String>,
    serial: uuid::Uuid,
}
#[derive(Default)]
pub struct Calls(Mutex<HashMap<String, Call>>);
impl Call {
    fn peer(&self, user: &str) -> String {
        if user == self.caller {
            self.callee.clone()
        } else {
            self.caller.clone()
        }
    }
}
async fn finish(a: &App, io: &SocketIo, c: &Call, why: &str) {
    let mut calls = a.calls.0.lock().await;
    let Some(active) = calls.get(&c.caller) else {
        return;
    };
    if active.serial != c.serial
        || (matches!(why, "timeout" | "rejected") && active.answered.is_some())
    {
        return;
    }
    let missed = active.answered.is_none();
    calls.remove(&c.caller);
    calls.remove(&c.callee);
    drop(calls);
    let event = json!({"callerId":c.caller,"targetId":c.callee,"callId":c.id,"conversationId":c.room,"reason":why});
    let ids = vec![c.caller.clone(), c.callee.clone()];
    let _ = io.to(ids.clone()).emit("call_ended", &event).await;
    if missed && !c.room.is_empty() {
        let text = if c.incoming["callType"] == "video" {
            "Cuộc gọi video nhỡ"
        } else {
            "Cuộc gọi nhỡ"
        };
        if let Ok(Some(row))=sqlx::query_scalar::<_,Value>(r#"INSERT INTO "Messages" AS m (id,"conversationId","senderId",content,type)
 SELECT $1,$2,$3,$4,'missed_call' WHERE NOT EXISTS(SELECT 1 FROM "Messages" WHERE "conversationId"=$2 AND "senderId"=$3 AND type='missed_call' AND "createdAt">now()-interval '15 seconds')
 RETURNING to_jsonb(m)"#).bind(uuid::Uuid::new_v4().to_string()).bind(&c.room).bind(&c.caller).bind(text).persistent(false).fetch_optional(&a.pool).await{
 let _=io.to(ids).emit("receive_message",&row).await;
 }
    }
}
async fn request(
    a: Arc<App>,
    io: SocketIo,
    caller: String,
    v: Value,
) -> Result<String, &'static str> {
    let callee = field(&v, "calleeId");
    if caller == callee || callee.is_empty() {
        return Err("invalid");
    }
    let mut room = field(&v, "conversationId");
    if room.is_empty() {
        room = field(&v, "convId")
    }
    let allowed=sqlx::query_scalar::<_,bool>(r#"SELECT EXISTS(SELECT 1 FROM "Users" WHERE id=$1 AND NOT coalesce("isBlocked",false))
 AND NOT EXISTS(SELECT 1 FROM "Block" WHERE ("blockerId"=$1 AND "blockedId"=$2) OR ("blockerId"=$2 AND "blockedId"=$1))"#).bind(&callee).bind(&caller).persistent(false).fetch_one(&a.pool).await.unwrap_or(false);
    if !allowed {
        return Err("blocked");
    }
    if !room.is_empty()
        && !realtime::recipients(&a, &room, &caller)
            .await
            .unwrap_or_default()
            .contains(&callee)
    {
        return Err("invalid");
    }
    let mut id = field(&v, "callId");
    if id.is_empty() {
        id = uuid::Uuid::new_v4().to_string()
    }
    let incoming = json!({"callerId":caller,"callerName":v["callerName"],"callerAvatar":v["callerAvatar"],"callType":if v["callType"]=="video"{"video"}else{"audio"},"callId":id,"conversationId":room});
    let c = Call {
        caller: caller.clone(),
        callee: callee.clone(),
        id: id.clone(),
        room,
        incoming,
        answered: None,
        serial: uuid::Uuid::new_v4(),
    };
    let mut calls = a.calls.0.lock().await;
    if let Some(prev) = calls.get(&caller) {
        if prev.caller == caller && prev.callee == callee && prev.id == id {
            return Ok(id);
        }
        return Err("busy");
    }
    if calls.contains_key(&callee) {
        return Err("busy");
    }
    calls.insert(caller, c.clone());
    calls.insert(callee.clone(), c.clone());
    drop(calls);
    let _ = io
        .to(callee.clone())
        .emit("incoming_call", &c.incoming)
        .await;
    let mut notice = c.incoming.clone();
    notice["type"] = json!("incoming_call");
    notice["expiresAt"] = json!(chrono::Utc::now().timestamp_millis() + 45000);
    push::notify(
        a.clone(),
        vec![callee],
        field(&v, "callerName"),
        "Cuộc gọi đến".into(),
        notice,
    );
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        finish(&a, &io, &c, "timeout").await;
    });
    Ok(id)
}
pub async fn disconnect(a: &App, io: &SocketIo, user: &str) {
    let prev = a.calls.0.lock().await.get(user).cloned();
    if let Some(c) = prev {
        tokio::time::sleep(Duration::from_secs(10)).await;
        if io.within(user.to_owned()).sockets().is_empty() {
            finish(a, io, &c, "disconnect").await;
        }
    }
}
pub fn register(s: &SocketRef) {
    s.on("request_call",async |s:SocketRef,Shared(a):Shared<Arc<App>>,io:SocketIo,Data(v):Data<Value>,ack:AckSender|{
 let result=match request(a,io,uid(&s),v.clone()).await{
 Ok(id)=>json!({"ok":true,"callId":id}),
 Err(why)=>{let err=json!({"ok":false,"callId":v["callId"],"calleeId":v["calleeId"],"reason":why});let _=s.emit("call_rejected",&err);err}
 };
 let _=ack.send(&result);
 });
    s.on(
        "sync_pending_call",
        async |s: SocketRef, Shared(a): Shared<Arc<App>>| {
            let user = uid(&s);
            if let Some(c) = a.calls.0.lock().await.get(&user) {
                if c.callee == user && c.answered.is_none() {
                    let _ = s.emit("incoming_call", &c.incoming);
                }
            };
        },
    );
    for name in [
        "accept_call",
        "reject_call",
        "end_call",
        "webrtc_signal",
        "did_upgrade_to_video",
    ] {
        s.on(name,move|s:SocketRef,Shared(a):Shared<Arc<App>>,io:SocketIo,Data(v):Data<Value>,ack:AckSender|async move{
 let v=if let Some(raw)=v.as_str(){serde_json::from_str(raw).unwrap_or_default()}else{v};
 let user=uid(&s);
 let mut calls=a.calls.0.lock().await;
 let Some(mut c)=calls.get(&user).cloned().filter(|c|v["callId"].as_str().is_none_or(|id|id==c.id)) else{let _=ack.send(&json!({"ok":false,"reason":"expired"}));return};
 let peer=c.peer(&user);
 if name=="accept_call"&&c.callee==user{
 let sid=s.id.to_string();
 if c.answered.as_ref().is_some_and(|id|*id!=sid){let _=ack.send(&json!({"ok":false,"reason":"answered_elsewhere"}));return}
 c.answered=Some(sid);
 calls.insert(user,c.clone());calls.insert(peer.clone(),c.clone());drop(calls);
 let _=io.to(peer).emit("call_accepted",&json!({"callerId":c.caller,"calleeId":c.callee,"calleeInfo":null,"isAccepted":true,"callId":c.id,"conversationId":c.room})).await;
 let _=ack.send(&json!({"ok":true,"callId":c.id}));return
 }
 drop(calls);
 match name{
 "reject_call" if user==c.callee&&c.answered.is_none()=>{
 let _=io.to(peer).emit("call_rejected",&json!({"reason":"rejected","calleeId":user,"callId":c.id})).await;
 finish(&a,&io,&c,"rejected").await;
 },
 "end_call"=>finish(&a,&io,&c,"ended").await,
 "webrtc_signal" if !v["signal"].is_null()=>{let _=io.to(peer).emit("webrtc_signal",&json!({"signal":v["signal"],"callId":c.id,"senderId":user})).await;},
 "did_upgrade_to_video"=>{let _=io.to(peer).emit(name,&()).await;},
 _=>{}
 }
 });
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/call/status", get(status))
        .route("/api/call/end", axum::routing::post(end))
        .route("/api/call/ice-config", get(ice))
}
async fn status(State(a): State<Arc<App>>, h: HeaderMap, Query(v): Query<Value>) -> Response {
    let user = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e),
    };
    if v["callerId"] != user && v["calleeId"] != user {
        return fail(StatusCode::FORBIDDEN);
    }
    let calls = a.calls.0.lock().await;
    let call = calls.get(&user).filter(|c| {
        (c.caller == v["callerId"] && c.callee == v["calleeId"])
            || (c.callee == v["callerId"] && c.caller == v["calleeId"])
    });
    ok(
        json!({"active":call.is_some(),"isAccepted":call.is_some_and(|c|c.answered.is_some()),"callId":call.map(|c|c.id.clone()),"t":chrono::Utc::now().timestamp_millis()}),
    )
}
async fn end(
    State(a): State<Arc<App>>,
    axum::Extension(io): axum::Extension<SocketIo>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    let user = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e),
    };
    if v["callerId"] != user {
        return fail(StatusCode::FORBIDDEN);
    }
    let active = a.calls.0.lock().await.get(&user).cloned();
    let Some(c) = active.filter(|c| {
        c.peer(&user) == v["connectedUserId"] && v["callId"].as_str().is_none_or(|id| id == c.id)
    }) else {
        return (StatusCode::CONFLICT, Json(json!({"status":"expired"})));
    };
    finish(&a, &io, &c, "ended").await;
    ok(json!({"status":"ok"}))
}
async fn ice(State(a): State<Arc<App>>, h: HeaderMap) -> Response {
    use base64::Engine;
    let user = match account::identity(&a, &h).await {
        Ok(u) => field(&u, "id"),
        Err(e) => return fail(e),
    };
    let mut servers: Vec<Value> = [
        "stun:stun.l.google.com:19302",
        "stun:stun1.l.google.com:19302",
        "stun:stun2.l.google.com:19302",
        "stun:stun.cloudflare.com:3478",
    ]
    .into_iter()
    .map(|url| json!({"urls":url}))
    .collect();
    let urls: Vec<String> = env::var("TURN_URLS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| {
            (s.starts_with("turn:") || s.starts_with("turns:")) && !s.contains(char::is_whitespace)
        })
        .map(str::to_owned)
        .collect();
    if !urls.is_empty() {
        if let Some(secret) = env::var("TURN_SHARED_SECRET")
            .ok()
            .filter(|s| !s.is_empty())
        {
            let username = format!("{}:{user}", chrono::Utc::now().timestamp() + 3600);
            let key =
                ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes());
            let credential = base64::engine::general_purpose::STANDARD
                .encode(ring::hmac::sign(&key, username.as_bytes()).as_ref());
            servers.push(json!({"urls":urls,"username":username,"credential":credential}));
        } else if let (Ok(username), Ok(credential)) =
            (env::var("TURN_USERNAME"), env::var("TURN_CREDENTIAL"))
        {
            servers.push(json!({"urls":urls,"username":username,"credential":credential}));
        }
    }
    ok(
        json!({"success":true,"data":{"iceServers":servers,"relayConfigured":servers.len()>4,"iceCandidatePoolSize":0}}),
    )
}

impl Calls {
    pub async fn count(&self) -> usize {
        self.0.lock().await.len() / 2
    }
}

impl Calls {
    pub async fn list(&self) -> Value {
        let calls = self.0.lock().await;
        let values:Vec<_>=calls.iter().filter(|(key,c)|key.as_str()==c.caller).map(|(_,c)|json!({"callerId":c.caller,"calleeId":c.callee,"conversationId":c.room,"callId":c.id,"isAccepted":c.answered.is_some(),"callType":c.incoming["callType"]})).collect();
        json!(values)
    }
}
