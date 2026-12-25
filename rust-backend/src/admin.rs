use super::*;
use account::get as field;
use axum::{
    extract::Request,
    middleware::Next,
    response::{IntoResponse, Response as Http},
    routing::{post, put},
    Extension,
};
use socketioxide::SocketIo;
type A = State<Arc<App>>;
type User = Extension<Value>;
type Io = Extension<SocketIo>;
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn routes(a: Arc<App>) -> Router<Arc<App>> {
    let routes = admin_views::routes()
        .merge(push::admin_routes())
        .route("/me", get(me))
        .route("/stats", get(stats))
        .route("/users", get(users))
        .route("/users/all-simple", get(simple))
        .route("/users/{id}", get(details))
        .route("/users/{id}/permanent", axum::routing::delete(permanent))
        .route("/users/invite", post(invite))
        .route("/users/{id}/reset-password", post(reset))
        .route("/users/{id}/status", put(status))
        .route("/users/{id}/role", put(role))
        .route("/users/{id}/force-logout", post(logout))
        .route("/users/{id}/pending-deletion", post(pending))
        .route("/system/config", get(config).put(settings))
        .route("/audit-logs", get(audit))
        .route("/reports", get(reports))
        .route("/reports/{id}", put(report))
        .layer(axum::middleware::from_fn_with_state(a, guard));
    Router::new().nest("/api/admin", routes)
}
async fn guard(State(a): A, mut req: Request, next: Next) -> Http {
    let u = match account::identity(&a, req.headers()).await {
        Ok(v) => v,
        Err(e) => return fail(e).into_response(),
    };
    if !matches!(
        u["role"].as_str(),
        Some("SUPER_ADMIN" | "ADMIN" | "MODERATOR")
    ) {
        return fail(StatusCode::FORBIDDEN).into_response();
    }
    req.extensions_mut().insert(u);
    let mut res = next.run(req).await;
    res.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    res
}
pub(super) fn data(v: Value) -> Response {
    ok(json!({"success":true,"data":v}))
}
async fn me(Extension(mut u): User) -> Response {
    for k in ["tokenVersion", "isBlocked", "coverPhoto"] {
        u.as_object_mut().unwrap().remove(k);
    }
    data(u)
}
async fn stats(State(a): A, Extension(io): Io) -> Response {
    match sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('users',json_build_object('total',count(*),'active',count(*) FILTER(WHERE status='active'),'suspended',count(*) FILTER(WHERE status='suspended'),'pendingDeletion',count(*) FILTER(WHERE status='pending_deletion'),'online',count(*) FILTER(WHERE "isOnline")),
 'chat',json_build_object('totalMessages',(SELECT count(*) FROM "Messages"),'totalGroups',(SELECT count(*) FROM "Conversations" WHERE type='group')),
 'moderation',json_build_object('totalReports',(SELECT count(*) FROM "Report"),'pendingReports',(SELECT count(*) FROM "Report" WHERE status='PENDING'))) FROM "Users""#).persistent(false).fetch_one(&a.pool).await{
 Ok(mut v)=>{v["operations"]=json!({"activeSockets":io.sockets().len(),"activeCallsCount":a.calls.count().await,"serverUptimeSeconds":a.started.elapsed().as_secs()});data(v)},Err(e)=>fail(db(e))}
}
async fn simple(State(a): A) -> Response {
    match sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',id,'username',username,'fullName',"fullName",'avatar','/api/users/'||id||'/avatar') FROM "Users" ORDER BY "fullName""#).persistent(false).fetch_all(&a.pool).await{Ok(v)=>data(json!(v)),Err(e)=>fail(db(e))}
}
pub(super) fn page(v: &Value) -> (i64, i64) {
    let num =
        |k: &str, default: i64, max| field(v, k).parse::<i64>().unwrap_or(default).clamp(1, max);
    (num("page", 1, 10000000), num("limit", 20, 100))
}
const USERS: &str = r#"SELECT jsonb_build_object('id',id,'fullName',"fullName",'username',username,'email',email,'phone',phone,'bio',bio,'role',role,'status',status,'avatar','/api/users/'||id||'/avatar',
 'createdAt',"createdAt" AT TIME ZONE 'UTC','lastActive',"lastActive" AT TIME ZONE 'UTC','isBlocked',"isBlocked",'isOnline',"isOnline",
 'deviceCount',(SELECT count(*) FROM "UserDevices" WHERE "userId"=u.id),
 'messageCount',(SELECT count(*) FROM "Messages" WHERE "senderId"=u.id),
 'reportedCount',(SELECT count(*) FROM "Report" WHERE "reportedUserId"=u.id)) FROM "Users" u"#;
async fn details(State(a): A, Path(id): Path<String>) -> Response {
    match sqlx::query_scalar::<_, Value>(&format!("{USERS} WHERE id=$1"))
        .bind(id)
        .persistent(false)
        .fetch_optional(&a.pool)
        .await
    {
        Ok(Some(v)) => data(v),
        Ok(None) => fail(StatusCode::NOT_FOUND),
        Err(e) => fail(db(e)),
    }
}
async fn users(State(a): A, Query(q): Query<Value>) -> Response {
    listing(&a, q, "users").await.unwrap_or_else(fail)
}
async fn reports(State(a): A, Query(q): Query<Value>) -> Response {
    listing(&a, q, "reports").await.unwrap_or_else(fail)
}
async fn audit(State(a): A, Extension(u): User, Query(q): Query<Value>) -> Response {
    if u["role"] == "MODERATOR" {
        return fail(StatusCode::FORBIDDEN);
    }
    listing(&a, q, "logs").await.unwrap_or_else(fail)
}
async fn listing(a: &App, q: Value, kind: &str) -> R<Response> {
    let (page, limit) = page(&q);
    let (select, table, filter, params) = match kind {
        "users" => (
            USERS,
            r#""Users" u"#,
            r#"($1='' OR strpos(lower(concat_ws(' ',username,"fullName",phone,email)),lower($1))>0) AND ($2='' OR role=upper($2)) AND ($3='' OR status=lower($3))"#,
            ["search", "role", "status"],
        ),
        "reports" => (
            r#"SELECT to_jsonb(r)||jsonb_build_object('reporter',(SELECT json_build_object('id',id,'username',username,'fullName',"fullName") FROM "Users" WHERE id=r."reporterId"),'reportedUser',(SELECT json_build_object('id',id,'username',username,'fullName',"fullName") FROM "Users" WHERE id=r."reportedUserId")) FROM "Report" r"#,
            r#""Report" r"#,
            r#"($1='' OR status=upper($1)) AND ($2='' OR "reporterId"=$2) AND ($3='' OR "reportedUserId"=$3)"#,
            ["status", "reporterId", "reportedUserId"],
        ),
        _ => (
            r#"SELECT to_jsonb(l) FROM "AdminAuditLog" l"#,
            r#""AdminAuditLog" l"#,
            r#"($1='' OR action=$1) AND ($2='' OR "targetType"=$2) AND ($3='' OR "adminId"=$3)"#,
            ["action", "targetType", "adminId"],
        ),
    };
    let sql = format!(
        r#"SELECT json_build_object('success',true,'data',coalesce((SELECT json_agg(item) FROM ({select} WHERE {filter} ORDER BY "createdAt" DESC LIMIT $4 OFFSET $5) t(item)),'[]'::json),'pagination',json_build_object('page',$6::bigint,'limit',$4::bigint,'total',count(*),'totalPages',ceil(count(*)::numeric/$4::bigint))) FROM {table} WHERE {filter}"#
    );
    let row = sqlx::query_scalar::<_, Value>(&sql)
        .bind(field(&q, params[0]))
        .bind(field(&q, params[1]))
        .bind(field(&q, params[2]))
        .bind(limit)
        .bind((page - 1) * limit)
        .bind(page)
        .persistent(false)
        .fetch_one(&a.pool)
        .await
        .map_err(db)?;
    Ok(ok(row))
}
async fn config(State(a): A) -> Response {
    let mut v = json!({"maintenanceMode":false,"allowRegistration":true,"allowVoiceCalls":true,"allowVideoCalls":true,"allowFileUploads":true});
    match sqlx::query_as::<_, (String, Value)>(r#"SELECT key,value FROM "SystemConfig""#)
        .persistent(false)
        .fetch_all(&a.pool)
        .await
    {
        Ok(rows) => {
            for (k, val) in rows {
                v[k] = val;
            }
            data(v)
        }
        Err(e) => fail(db(e)),
    }
}
pub(super) async fn log(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    u: &Value,
    op: &str,
    target: &str,
    details: Value,
) -> R<()> {
    sqlx::query(r#"INSERT INTO "AdminAuditLog"(id,"adminId","adminUsername",action,"targetType","targetId",details) VALUES($1,$2,$3,$4,$5,$6,$7)"#)
 .bind(id()).bind(field(u,"id")).bind(field(u,"username")).bind(op).bind(if op.starts_with("USER"){"USER"}else if op.starts_with("REPORT"){"REPORT"}else{"SYSTEM"}).bind(target).bind(details).persistent(false).execute(&mut **tx).await.map_err(db)?;
    Ok(())
}
async fn settings(State(a): A, Extension(u): User, Json(v): Json<Value>) -> Response {
    let fut = async {
        if u["role"] == "MODERATOR" {
            return Err(StatusCode::FORBIDDEN);
        }
        let mut tx = a.pool.begin().await.map_err(db)?;
        for (key, val) in v.as_object().ok_or(StatusCode::BAD_REQUEST)? {
            if key.is_empty()
                || key.len() > 100
                || ((key.starts_with("allow") || key == "maintenanceMode") && !val.is_boolean())
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            sqlx::query(r#"INSERT INTO "SystemConfig"(id,key,value,"updatedBy","updatedAt") VALUES($1,$2,$3,$4,now()) ON CONFLICT(key) DO UPDATE SET value=excluded.value,"updatedBy"=excluded."updatedBy","updatedAt"=now()"#).bind(id()).bind(key).bind(val).bind(field(&u,"username")).persistent(false).execute(&mut *tx).await.map_err(db)?;
        }
        log(&mut tx, &u, "SYSTEM_CONFIG_UPDATE", "config", v.clone()).await?;
        tx.commit().await.map_err(db)?;
        Ok(data(v))
    };
    fut.await.unwrap_or_else(fail)
}
async fn invite(State(a): A, Extension(u): User, Json(v): Json<Value>) -> Response {
    let fut = async {
        let role = v["role"].as_str().unwrap_or("USER");
        if u["role"] == "MODERATOR"
            || !matches!(role, "USER" | "ADMIN" | "MODERATOR" | "SUPER_ADMIN")
            || (u["role"] != "SUPER_ADMIN" && matches!(role, "ADMIN" | "SUPER_ADMIN"))
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let expires = v["expiresInHours"].as_i64().unwrap_or(48).clamp(1, 720);
        let token = id();
        let key = id();
        let mut tx = a.pool.begin().await.map_err(db)?;
        let expiry=sqlx::query_scalar::<_,Value>(r#"INSERT INTO "UserInvites"(id,email,role,token,"createdBy","expiresAt") VALUES($1,$2,$3,$4,$5,now()+$6::bigint*interval '1 hour') RETURNING to_jsonb("expiresAt" AT TIME ZONE 'UTC')"#).bind(&key).bind(v["email"].as_str()).bind(role).bind(&token).bind(field(&u,"id")).bind(expires).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
        log(
            &mut tx,
            &u,
            "USER_INVITE_CREATE",
            &key,
            json!({"role":role}),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(data(
            json!({"inviteUrl":format!("{}/register?invite={token}",origin()),"token":token,"expiresAt":expiry}),
        ))
    };
    fut.await.unwrap_or_else(fail)
}
fn origin() -> String {
    env::var("FRONTEND_URL")
        .unwrap_or_else(|_| "https://chat-tho-fi.pages.dev".into())
        .trim_end_matches('/')
        .into()
}
macro_rules! mutation {
    ($name:ident) => {
        async fn $name(
            State(a): A,
            Extension(u): User,
            Extension(io): Io,
            Path(target): Path<String>,
            raw: axum::body::Bytes,
        ) -> Response {
            let v = if raw.is_empty() {
                json!({})
            } else {
                match serde_json::from_slice(&raw) {
                    Ok(v) => v,
                    Err(_) => return fail(StatusCode::BAD_REQUEST),
                }
            };
            mutate(&a, &u, &io, stringify!($name), target, v)
                .await
                .unwrap_or_else(fail)
        }
    };
}
mutation!(permanent);
mutation!(reset);
mutation!(status);
mutation!(role);
mutation!(logout);
mutation!(pending);
mutation!(report);
async fn mutate(
    a: &App,
    u: &Value,
    io: &SocketIo,
    op: &str,
    mut target: String,
    v: Value,
) -> R<Response> {
    let forbidden = StatusCode::FORBIDDEN;
    let bad = StatusCode::BAD_REQUEST;
    let superuser = u["role"] == "SUPER_ADMIN";
    let mut tx = a.pool.begin().await.map_err(db)?;
    let status = field(&v, "status");
    if op == "report" {
        if !matches!(status.as_str(), "RESOLVED" | "DISMISSED" | "PENDING") {
            return Err(bad);
        }
        let peer = sqlx::query_scalar::<_, String>(
            r#"UPDATE "Report" SET status=$2 WHERE id=$1 RETURNING "reportedUserId""#,
        )
        .bind(&target)
        .bind(&status)
        .persistent(false)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(StatusCode::NOT_FOUND)?;
        log(
            &mut tx,
            u,
            "REPORT_STATUS_CHANGE",
            &target,
            json!({"status":status}),
        )
        .await?;
        if v["suspendUser"] != true {
            tx.commit().await.map_err(db)?;
            return Ok(data(json!({"id":target,"status":status})));
        }
        target = peer;
    }
    if u["role"] == "MODERATOR" || u["id"] == target {
        return Err(forbidden);
    }
    let old = sqlx::query_scalar::<_, String>(r#"SELECT role FROM "Users" WHERE id=$1 FOR UPDATE"#)
        .bind(&target)
        .persistent(false)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if old == "SUPER_ADMIN" || (!superuser && old == "ADMIN") {
        return Err(forbidden);
    }
    if op == "permanent" {
        if !superuser {
            return Err(forbidden);
        }
        let name = sqlx::query_scalar::<_, String>(r#"SELECT username FROM "Users" WHERE id=$1"#)
            .bind(&target)
            .persistent(false)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        if field(&v, "confirmText") != format!("XÓA VĨNH VIỄN {name}") {
            return Err(bad);
        }
        for sql in [
            r#"DELETE FROM "UserDevices" WHERE "userId"=$1"#,
            r#"DELETE FROM "UserInvites" WHERE "usedBy"=$1"#,
            r#"DELETE FROM "PasswordResets" WHERE "userId"=$1"#,
        ] {
            sqlx::query(sql)
                .bind(&target)
                .persistent(false)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        let anonymous = format!("deleted_{}", id());
        sqlx::query(r#"UPDATE "Users" SET username=$2,email=$3,"fullName"='Người dùng đã xóa',password=$4,"tokenVersion"="tokenVersion"+1,phone=NULL,"fcmToken"=NULL,avatar=NULL,"coverPhoto"=NULL,bio=NULL,status='deleted',"isBlocked"=true,"deletedAt"=now(),"deletedBy"=$5,"updatedAt"=now() WHERE id=$1"#).bind(&target).bind(&anonymous).bind(format!("{anonymous}@deleted.internal")).bind(account::hash(a,id()).await?).bind(field(u,"username")).persistent(false).execute(&mut *tx).await.map_err(db)?;
        log(&mut tx, u, "USER_PERMANENT_DELETE", &target, json!({})).await?;
        tx.commit().await.map_err(db)?;
        for s in io.within(target).sockets() {
            let _ = s.disconnect();
        }
        return Ok(ok(json!({"success":true})));
    }
    if op == "reset" {
        let token = id();
        let expiry=sqlx::query_scalar::<_,Value>(r#"INSERT INTO "PasswordResets"(id,"userId",token,"expiresAt") VALUES($1,$2,$3,now()+interval '24 hours') RETURNING to_jsonb("expiresAt" AT TIME ZONE 'UTC')"#).bind(id()).bind(&target).bind(&token).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
        log(
            &mut tx,
            u,
            "USER_PASSWORD_RESET_LINK_GENERATE",
            &target,
            json!({}),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        return Ok(data(
            json!({"resetUrl":format!("{}/reset-password?token={token}",origin()),"expiresAt":expiry}),
        ));
    }
    let role = field(&v, "role");
    let (action, new_status, new_role) = match op {
        "logout" => ("USER_FORCE_LOGOUT", None, None),
        "pending" => ("USER_PENDING_DELETION", Some("pending_deletion"), None),
        "report" => ("USER_STATUS_CHANGE", Some("suspended"), None),
        "status" if matches!(status.as_str(), "active" | "suspended") => {
            ("USER_STATUS_CHANGE", Some(status.as_str()), None)
        }
        "role" if !superuser => return Err(forbidden),
        "role"
            if matches!(
                role.as_str(),
                "ADMIN" | "MODERATOR" | "USER" | "SUPER_ADMIN"
            ) =>
        {
            ("USER_ROLE_CHANGE", None, Some(role.as_str()))
        }
        _ => return Err(bad),
    };
    let row=sqlx::query_scalar::<_,Value>(r#"UPDATE "Users" SET "tokenVersion"="tokenVersion"+1,"updatedAt"=now(),role=coalesce($2,role),status=coalesce($3,status),
 "isBlocked"=CASE WHEN $3::text IS NULL THEN "isBlocked" ELSE $3<>'active' END,
 "deletedAt"=CASE WHEN $3='pending_deletion' THEN now() WHEN $3='active' THEN NULL ELSE "deletedAt" END,
 "deletedBy"=CASE WHEN $3='pending_deletion' THEN $4 WHEN $3='active' THEN NULL ELSE "deletedBy" END WHERE id=$1 RETURNING json_build_object('id',id,'status',status,'role',role)"#)
 .bind(&target).bind(new_role).bind(new_status).bind(field(u,"id")).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
    log(
        &mut tx,
        u,
        action,
        &target,
        json!({"reason":v["reason"],"role":new_role,"status":new_status}),
    )
    .await?;
    tx.commit().await.map_err(db)?;
    for s in io.within(target).sockets() {
        let _ = s.emit("force_logout", &json!({"reason":"Phiên đã bị thu hồi."}));
        let _ = s.disconnect();
    }
    Ok(data(row))
}
