mod account;
mod actions;
mod admin;
mod admin_views;
mod ai;
mod calls;
mod friends;
mod gateway;
mod groups;
mod inbox;
mod media;
mod news;
mod people;
mod profile;
mod push;
mod realtime;
mod rooms;
mod sessions;
mod write;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::{env, sync::Arc, time::Duration};

struct App {
    push: push::Sender,
    news: news::Cache,
    photos: profile::PhotoCache,
    started: std::time::Instant,
    http: reqwest::Client,
    calls: calls::Calls,
    pool: sqlx::PgPool,
    secret: String,

    bcrypt: tokio::sync::Semaphore,
}
#[derive(Deserialize, Default)]
struct Args {
    q: Option<String>,
    before: Option<String>,
    limit: Option<i64>,
}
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

fn query(search: bool) -> String {
    let body = if search { SEARCH } else { PINS };
    format!(
        r#"WITH member AS (
      SELECT "deletedAt" AS cutoff FROM "ConversationMembers"
      WHERE "conversationId"=$1 AND "userId"=$2 ORDER BY "joinedAt" DESC LIMIT 1
    ) SELECT CASE WHEN EXISTS (SELECT 1 FROM member)
      THEN coalesce((SELECT json_agg(item) FROM ({body}) AS visible),'[]'::json)
      ELSE NULL END"#
    )
}
async fn read(
    State(app): State<Arc<App>>,
    Path((room, action)): Path<(String, String)>,
    headers: HeaderMap,
    Query(args): Query<Args>,
) -> Response {
    let u = match account::identity(&app, &headers).await {
        Ok(u) => u,
        Err(e) => return fail(e),
    };
    let user = account::get(&u, "id");
    if action == "messages" {
        return inbox::history(&app, room, user, args)
            .await
            .unwrap_or_else(fail);
    }
    let search = match action.as_str() {
        "search" => true,
        "pins" => false,
        _ => return error(StatusCode::NOT_FOUND, "Không tìm thấy."),
    };
    let q = args.q.unwrap_or_default();
    if search && (q.trim().is_empty() || q.len() > 4096) {
        return error(StatusCode::BAD_REQUEST, "Từ khóa không hợp lệ.");
    }
    let sql = query(search);
    let mut stmt = sqlx::query_scalar::<_, Option<Value>>(&sql)
        .bind(room)
        .bind(user)
        .persistent(false);
    if search {
        stmt = stmt.bind(q);
    }
    match tokio::time::timeout(Duration::from_secs(8), stmt.fetch_one(&app.pool)).await {
        Ok(Ok(Some(data))) => {
            let mut body = json!({"success":true});
            if search {
                body["total"] = json!(data.as_array().map_or(0, Vec::len));
            }
            body["data"] = data;
            (StatusCode::OK, Json(body))
        }
        Ok(Ok(None)) => error(
            StatusCode::FORBIDDEN,
            "Bạn không thuộc cuộc trò chuyện này.",
        ),
        _ => error(StatusCode::SERVICE_UNAVAILABLE, "Chưa tải được dữ liệu."),
    }
}
macro_rules! handler {
    ($f:ident,$name:literal) => {
        async fn $f(
            a: State<Arc<App>>,
            Path(room): Path<String>,
            h: HeaderMap,
            q: Query<Args>,
        ) -> Response {
            read(a, Path((room, $name.into())), h, q).await
        }
    };
}
handler!(messages, "messages");
handler!(pins, "pins");
handler!(search_route, "search");
type R<T> = Result<T, StatusCode>;
fn ok(data: Value) -> Response {
    (StatusCode::OK, Json(data))
}
// SQLx can split Parse/Describe and Bind across round trips. Keep the
// same Postgres session when using Supabase's shared pooler.
fn session_options(opts: PgConnectOptions) -> PgConnectOptions {
    if opts.get_host().ends_with(".pooler.supabase.com") && opts.get_port() == 6543 {
        eprintln!("Using Supabase session pool");
        opts.port(5432)
    } else {
        opts
    }
}
#[test]
fn pooler_session_port() {
    for (host, expected) in [
        ("aws-0-test.pooler.supabase.com", 5432),
        ("localhost", 6543),
    ] {
        assert_eq!(
            session_options(PgConnectOptions::new().host(host).port(6543)).get_port(),
            expected
        );
    }
}
fn db(e: sqlx::Error) -> StatusCode {
    if e.as_database_error()
        .is_some_and(|e| e.is_unique_violation())
    {
        return StatusCode::CONFLICT;
    }
    eprintln!(
        "PostgreSQL error: {} {:?}",
        match &e {
            sqlx::Error::PoolTimedOut => "busy",
            sqlx::Error::Io(_) => "io",
            sqlx::Error::Protocol(_) => "protocol",
            sqlx::Error::Database(_) => "database",
            sqlx::Error::ColumnDecode { .. } => "decode",
            _ => "other",
        },
        e.as_database_error().and_then(|e| e.code())
    );
    StatusCode::SERVICE_UNAVAILABLE
}
fn fail(e: StatusCode) -> Response {
    error(
        e,
        match e.as_u16() {
            401 => "Sai thông tin đăng nhập hoặc phiên đã hết hạn.",
            403 => "Truy cập bị từ chối.",
            409 => "Tên tài khoản đã được sử dụng.",
            400 => "Vui lòng kiểm tra thông tin đã nhập.",
            404 => "Không tìm thấy dữ liệu.",
            429 => "Hãy thử lại sau ít giây.",
            _ => "Dịch vụ tạm thời không khả dụng.",
        },
    )
}
#[tokio::main]
async fn main() {
    let secret = env::var("JWT_SECRET").expect("missing JWT_SECRET");
    assert!(!secret.is_empty());
    let url = env::var("DATABASE_URL").expect("missing DATABASE_URL");
    let opts = url
        .parse::<PgConnectOptions>()
        .expect("invalid PostgreSQL configuration");
    let opts = session_options(opts);
    let pool = PgPoolOptions::new()
        .max_connections(4)
        // Avoid a ping for every query in a burst. Validate idle sockets on reuse.
        .test_before_acquire(false)
        .before_acquire(|conn, meta| {
            Box::pin(async move {
                if meta.idle_for > Duration::from_secs(10) {
                    sqlx::Connection::ping(conn).await?;
                }
                Ok(true)
            })
        })
        .idle_timeout(Duration::from_secs(90))
        .acquire_timeout(Duration::from_secs(8))
        .connect_lazy_with(opts);
    let a = Arc::new(App {
        push: Default::default(),
        news: Default::default(),
        photos: Default::default(),
        started: std::time::Instant::now(),
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(90))
            .build()
            .unwrap(),
        calls: Default::default(),
        pool,
        secret,
        bcrypt: tokio::sync::Semaphore::new(3),
    });
    let native = people::routes()
        .merge(actions::routes())
        .merge(ai::routes())
        .merge(push::routes())
        .merge(news::routes())
        .merge(media::routes())
        .merge(profile::routes())
        .merge(calls::routes())
        .merge(rooms::routes())
        .merge(groups::routes())
        .merge(friends::routes())
        .merge(sessions::routes())
        .route("/api/auth/me", get(account::me))
        .route("/api/auth/{action}", axum::routing::post(account::auth))
        .route("/api/chat/conversations", get(inbox::list))
        .route("/api/chat/{room}/messages", get(messages).post(write::send))
        .route("/api/chat/{room}/pins", get(pins))
        .route("/api/chat/{room}/search", get(search_route))
        .layer(axum::middleware::from_fn_with_state(
            a.clone(),
            gateway::policy,
        ))
        .layer(tower_http::compression::CompressionLayer::new().br(false))
        .layer(tower_http::cors::CorsLayer::permissive());
    let probe = a.pool.clone();
    let native = native.route(
        "/api/health",
        get(move || async move {
            let check = sqlx::query_scalar::<_, bool>(
                r#"SELECT EXISTS(SELECT 1 FROM "Users" WHERE id=$1)"#,
            )
            .bind("")
            .persistent(false)
            .fetch_one(&probe);
            match tokio::time::timeout(Duration::from_secs(6), check).await {
                Ok(Ok(_)) => ok(
                    json!({"status":"ok","engine":"rust","database":"ok","timestamp":sqlx_time()}),
                ),
                _ => error(StatusCode::SERVICE_UNAVAILABLE, "Database unavailable"),
            }
        }),
    );
    let app = realtime::mount(
        native
            .merge(admin::routes(a.clone()))
            .route(
                "/health",
                get(|| async { Json(json!({"status":"ok","time":sqlx_time()})) }),
            )
            .route(
                "/api/client-error",
                axum::routing::post(|| async { Json(json!({"ok":true})) }),
            )
            .route(
                "/api/client_debug",
                axum::routing::post(|| async { Json(json!({"status":"ok"})) }),
            )
            .nest_service("/uploads", tower_http::services::ServeDir::new("uploads"))
            .nest_service(
                "/admin",
                tower_http::services::ServeDir::new("admin_dashboard").fallback(
                    tower_http::services::ServeFile::new("admin_dashboard/index.html"),
                ),
            )
            .fallback_service(
                tower_http::services::ServeDir::new("public")
                    .precompressed_br()
                    .precompressed_gzip(),
            )
            .layer(axum::middleware::from_fn(static_cache_headers))
            .with_state(a.clone()),
        a.clone(),
    );
    let port: u16 = env::var("PORT").unwrap_or("3000".into()).parse().unwrap();
    let listener =
        tokio::net::TcpListener::bind((env::var("BIND_HOST").unwrap_or("127.0.0.1".into()), port))
            .await
            .unwrap();
    axum::serve(listener, app).await.unwrap();
}
fn static_cache_control_for(path: &str) -> &'static str {
    if matches!(
        path,
        "/" | "/index.html"
            | "/release.json"
            | "/app_service_worker.js"
            | "/firebase-messaging-sw.js"
            | "/flutter_bootstrap.js"
            | "/manifest.json"
            | "/offline-assets.json"
    ) {
        "no-cache, must-revalidate"
    } else {
        "public, max-age=0, must-revalidate"
    }
}
async fn static_cache_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if !res.headers().contains_key(axum::http::header::CACHE_CONTROL)
        && !path.starts_with("/api/")
        && !path.starts_with("/socket.io")
        && !path.starts_with("/uploads/")
    {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static(static_cache_control_for(&path)),
        );
    }
    res
}
fn sqlx_time() -> String {
    chrono::Utc::now().to_rfc3339()
}
#[test]
fn pwa_shell_never_heuristically_cached() {
    for p in ["/", "/index.html", "/release.json", "/app_service_worker.js", "/manifest.json"] {
        assert_eq!(static_cache_control_for(p), "no-cache, must-revalidate");
    }
    assert_eq!(
        static_cache_control_for("/main.dart.js"),
        "public, max-age=0, must-revalidate"
    );
}
#[test]
fn bounded_search_only() {
    assert!(query(true).contains("LIMIT 50"));
    assert!(!query(false).contains("$3"));
    for sql in [query(false), query(true)] {
        assert!(
            sql.contains("JOIN member") && sql.contains("deletedBy") && sql.contains("isRecalled")
        );
    }
}
