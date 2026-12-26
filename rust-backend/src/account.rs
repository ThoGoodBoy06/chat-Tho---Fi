use super::*;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use std::time::{SystemTime, UNIX_EPOCH};

const PROFILE: &str = r#"json_build_object('id',id,'username',username,'fullName',"fullName",'email',email,'phone',phone,'role',role,'status',status,'bio',bio,'tokenVersion',"tokenVersion",'isBlocked',"isBlocked",'isOnline',"isOnline",'lastActive',"lastActive" AT TIME ZONE 'UTC','createdAt',"createdAt" AT TIME ZONE 'UTC','updatedAt',"updatedAt" AT TIME ZONE 'UTC','avatar',CASE WHEN trim(coalesce(avatar,''))<>'' THEN '/api/users/'||id||'/avatar?v='||coalesce(floor(extract(epoch from "updatedAt")*1000)::bigint,0) END,'coverPhoto',CASE WHEN trim(coalesce("coverPhoto",''))<>'' THEN '/api/users/'||id||'/cover?v='||coalesce(floor(extract(epoch from "updatedAt")*1000)::bigint,0) END)"#;
pub fn get(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").trim().to_owned()
}
pub async fn identity(app: &App, h: &HeaderMap) -> R<Value> {
    let t = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("")
        .trim()
        .trim_matches('"');
    let v = decode::<Value>(
        t,
        &DecodingKey::from_secret(app.secret.as_bytes()),
        &Validation::default(),
    )
    .map_err(|_| StatusCode::UNAUTHORIZED)?
    .claims;
    let u: Value = sqlx::query_scalar(&format!("SELECT {PROFILE} FROM \"Users\" WHERE id=$1"))
        .bind(get(&v, "id"))
        .persistent(false)
        .fetch_optional(&app.pool)
        .await
        .map_err(db)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if u["tokenVersion"].as_i64() != Some(v["tokenVersion"].as_i64().unwrap_or(0)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    active(&u)?;
    Ok(u)
}
fn active(v: &Value) -> R<()> {
    if v["isBlocked"] == true || v["status"] != "active" {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}
pub async fn me(State(a): State<Arc<App>>, h: HeaderMap) -> Response {
    match identity(&a, &h).await {
        Ok(u) => ok(json!({"success":true,"data":u})),
        Err(e) => fail(e),
    }
}
pub(super) async fn hash(a: &App, p: String) -> R<String> {
    let _permit = a
        .bcrypt
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    tokio::task::spawn_blocking(move || bcrypt::hash(p, 10))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}
async fn execute(a: &App, action: &str, v: Value) -> R<Response> {
    let p = v[if action == "reset-password" {
        "newPassword"
    } else {
        "password"
    }]
    .as_str()
    .unwrap_or("")
    .to_owned();
    if p.is_empty() || p.len() > 72 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let u = match action {
        "login" => {
            let ident = get(&v, "identifier");
            if ident.is_empty() {
                return Err(StatusCode::BAD_REQUEST);
            }
            let (u,stored):(Value,String)=sqlx::query_as(&format!(r#"SELECT {PROFILE},password FROM "Users" WHERE lower(username)=lower($1) OR lower(email)=lower($1) OR phone=$1 LIMIT 1"#)).bind(ident).persistent(false).fetch_optional(&a.pool).await.map_err(db)?.ok_or(StatusCode::UNAUTHORIZED)?;
            let _permit = a
                .bcrypt
                .try_acquire()
                .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
            if !tokio::task::spawn_blocking(move || bcrypt::verify(p, &stored).unwrap_or(false))
                .await
                .unwrap_or(false)
            {
                return Err(StatusCode::UNAUTHORIZED);
            }
            active(&u)?;
            u
        }
        "register" => {
            let name = get(&v, "username");
            let full = get(&v, "fullName");
            if name.is_empty() || full.is_empty() {
                return Err(StatusCode::BAD_REQUEST);
            }
            let pwd = hash(a, p).await?;
            let mut tx = a.pool.begin().await.map_err(db)?;
            let id = uuid::Uuid::new_v4().to_string();
            let invite = get(&v, "inviteToken");
            let (role, email) = if !invite.is_empty() {
                sqlx::query_as::<_,(String,Option<String>)>(r#"UPDATE "UserInvites" SET "usedAt"=now(),"usedBy"=$1 WHERE token=$2 AND "usedAt" IS NULL AND "expiresAt">now() RETURNING role,email"#).bind(&id).bind(invite).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?.ok_or(StatusCode::BAD_REQUEST)?
            } else {
                ("USER".to_owned(), None)
            };
            sqlx::query("SELECT pg_advisory_xact_lock(hashtext(lower($1)))")
                .bind(&name)
                .persistent(false)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            let u=sqlx::query_scalar::<_,Value>(&format!(r#"INSERT INTO "Users"(id,username,"fullName",password,email,phone,role,status,"tokenVersion","isBlocked","updatedAt") SELECT $1,$2,$3,$4,$5,$6,$7,'active',0,false,now() WHERE NOT EXISTS (SELECT 1 FROM "Users" WHERE lower(username)=lower($2)) RETURNING {PROFILE}"#)).bind(id).bind(&name).bind(full).bind(pwd).bind(email.unwrap_or_else(||format!("{name}@zalo.clone"))).bind(format!("+84-{name}")).bind(role).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?.ok_or(StatusCode::CONFLICT)?;
            tx.commit().await.map_err(db)?;
            u
        }
        "reset-password" => {
            let token = get(&v, "token");
            if token.is_empty() {
                return Err(StatusCode::BAD_REQUEST);
            }
            let pwd = hash(a, p).await?;
            let n=sqlx::query(r#"WITH used AS (UPDATE "PasswordResets" SET "usedAt"=now() WHERE token=$1 AND "usedAt" IS NULL AND "expiresAt">now() RETURNING "userId") UPDATE "Users" SET password=$2,"tokenVersion"="tokenVersion"+1,"updatedAt"=now() WHERE id IN (SELECT "userId" FROM used)"#).bind(token).bind(pwd).persistent(false).execute(&a.pool).await.map_err(db)?.rows_affected();
            if n != 1 {
                return Err(StatusCode::BAD_REQUEST);
            }
            return Ok(ok(json!({"success":true,"message":"Đã đổi mật khẩu."})));
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({"id":u["id"],"username":u["username"],"role":u["role"],"tokenVersion":u["tokenVersion"],"iat":now,"exp":now+604800});
    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(a.secret.as_bytes()),
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        if action == "register" {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(json!({"success":true,"data":u,"token":token})),
    ))
}
pub async fn auth(
    State(a): State<Arc<App>>,
    Path(action): Path<String>,
    Json(v): Json<Value>,
) -> Response {
    execute(&a, &action, v).await.unwrap_or_else(fail)
}
