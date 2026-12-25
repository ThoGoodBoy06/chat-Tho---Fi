//! Private read service. The existing authenticated router supplies identity.
use axum::{extract::{Path, Query, State}, http::{HeaderMap, StatusCode}, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::{env, sync::Arc, time::Duration};

struct App {
    pool: sqlx::PgPool,
    secret: String,
}
#[derive(Deserialize,Default)]
struct Args {q: Option<String>}
type Response = (StatusCode, Json<Value>);
fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"success":false,"message":message})))
}

const PINS: &str = r#"
 SELECT json_build_object('id',m.id,'type',m.type,'content',
   CASE WHEN left(m.content,5)='data:' THEN '/api/chat/messages/'||m.id||'/media' ELSE m.content END,
   'senderName',coalesce(u."fullName",'Người dùng'),
   'createdAt',m."createdAt" AT TIME ZONE 'UTC','pinnedAt',m."pinnedAt" AT TIME ZONE 'UTC') AS item
 FROM "Messages" m LEFT JOIN "Users" u ON u.id=m."senderId"
 JOIN member c ON true
 WHERE m."conversationId"=$1 AND m."isPinned"=true AND m."isRecalled"=false
 AND NOT coalesce($2=ANY(m."deletedBy"),false)
 AND (c.cutoff IS NULL OR m."createdAt">c.cutoff)
 ORDER BY m."pinnedAt" DESC NULLS LAST,m.id DESC"#;

const SEARCH: &str = r#"
 SELECT json_build_object('id',m.id,'content',m.content,'senderId',m."senderId",
   'senderName',coalesce(u."fullName",'Người dùng'),
   'createdAt',m."createdAt" AT TIME ZONE 'UTC') AS item
 FROM "Messages" m LEFT JOIN "Users" u ON u.id=m."senderId"
 JOIN member c ON true
 WHERE m."conversationId"=$1 AND m."isRecalled"=false AND m.type='text'
 AND NOT coalesce($2=ANY(m."deletedBy"),false)
 AND (c.cutoff IS NULL OR m."createdAt">c.cutoff)
 AND strpos(lower(m.content),lower($3))>0
 ORDER BY m."createdAt" DESC NULLS LAST,m.id DESC LIMIT 50"#;

fn query(search:bool)->String{
    let body=if search {SEARCH} else {PINS};
    format!(r#"WITH member AS (
      SELECT "deletedAt" AS cutoff FROM "ConversationMembers"
      WHERE "conversationId"=$1 AND "userId"=$2 ORDER BY "joinedAt" DESC LIMIT 1
    ) SELECT CASE WHEN EXISTS (SELECT 1 FROM member)
      THEN coalesce((SELECT json_agg(item) FROM ({body}) AS visible),'[]'::json)
      ELSE NULL END"#)
}
async fn read(State(app):State<Arc<App>>,Path((room,action)):Path<(String,String)>,headers:HeaderMap,Query(args):Query<Args>)->Response{
    let field=|key:&str|headers.get(key).and_then(|h|h.to_str().ok()).unwrap_or("");
    let user=field("x-flash-user");
    if field("x-flash-service")!=app.secret || user.is_empty(){
        return error(StatusCode::UNAUTHORIZED,"Cần xác thực.");
    }
    let search=match action.as_str(){
        "search"=>true,"pins"=>false,_=>return error(StatusCode::NOT_FOUND,"Không tìm thấy.")
    };
    let q=args.q.unwrap_or_default();
    if search && (q.trim().is_empty()||q.len()>4096){
        return error(StatusCode::BAD_REQUEST,"Từ khóa không hợp lệ.");
    }
    let sql=query(search);
    let mut stmt=sqlx::query_scalar::<_,Option<Value>>(&sql).bind(room).bind(user).persistent(false);
    if search {stmt=stmt.bind(q);}
    match tokio::time::timeout(Duration::from_secs(8),stmt.fetch_one(&app.pool)).await{
        Ok(Ok(Some(data)))=>{
            let mut body=json!({"success":true});
            if search {body["total"]=json!(data.as_array().map_or(0,Vec::len));}
            body["data"]=data;
            (StatusCode::OK,Json(body))
        },
        Ok(Ok(None))=>error(StatusCode::FORBIDDEN,"Bạn không thuộc cuộc trò chuyện này."),
        _=>error(StatusCode::SERVICE_UNAVAILABLE,"Chưa tải được dữ liệu.")
    }
}
#[tokio::main]
async fn main(){
    let secret=env::var("FLASH_INTERNAL_TOKEN").expect("missing internal token");
    assert!(secret.len()>=32);
    let url=env::var("DATABASE_URL").expect("missing DATABASE_URL");
    let opts=url.parse::<PgConnectOptions>().expect("invalid PostgreSQL configuration");
    let pool=PgPoolOptions::new().max_connections(2).acquire_timeout(Duration::from_secs(4)).connect_lazy_with(opts);
    let app=Router::new().route("/health",get(||async{Json(json!({"status":"ok"}))}))
        .route("/chat/{room}/{action}",get(read)).with_state(Arc::new(App{pool,secret}));
    let socket=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("{}",socket.local_addr().unwrap().port());
    axum::serve(socket,app).await.unwrap();
}
#[test]
fn bounded_search_only(){
    assert!(query(true).contains("LIMIT 50"));
    assert!(!query(false).contains("$3"));
    for sql in [query(false),query(true)]{
        assert!(sql.contains("JOIN member")&&sql.contains("deletedBy")&&sql.contains("isRecalled"));
    }
}
