use super::*;
use account::get as field;
use axum::response::{IntoResponse, Response as Http};
use reqwest::Url;
use scraper::{Html, Selector};
use std::time::Instant;
const FEEDS: [(&str, &str, &str); 7] = [
    ("vnexpress.net/rss/thoi-su.rss", "Vietnam", "VnExpress"),
    ("dantri.com.vn/rss/thoi-su.rss", "Vietnam", "Dân trí"),
    ("vnexpress.net/rss/the-gioi.rss", "World", "VnExpress"),
    ("dantri.com.vn/rss/the-gioi.rss", "World", "Dân trí"),
    (
        "vnexpress.net/rss/khoa-hoc-cong-nghe.rss",
        "Tech_AI",
        "VnExpress",
    ),
    ("dantri.com.vn/rss/cong-nghe.rss", "Tech_AI", "Dân trí"),
    ("tinhte.vn/rss", "Tech_AI", "Tinh tế"),
];
#[derive(Default)]
pub struct Cache(tokio::sync::Mutex<Option<(Instant, Vec<Value>, bool)>>);
type A = State<Arc<App>>;
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/news", get(latest))
        .route("/api/news/", get(latest))
        .route("/api/news/{id}/content", get(content))
        .route("/api/news/image/{id}", get(image))
        .route("/api/news/{id}/images/{img}", get(article_image))
        .route("/api/gifs/search", get(gifs))
        .route("/api/chat/link-preview", get(preview))
}
async fn gifs(Query(q): Query<Args>) -> Response {
    let raw = q.q.unwrap_or_else(|| "bubu".into());
    let key = people::clean(raw.trim());
    let dict: Vec<Value> = serde_json::from_str(include_str!("gifs.json")).unwrap();
    let mut out = vec![];
    if !key.is_empty() {
        for item in dict {
            if item["keys"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .any(|k| k.contains(&key) || key.contains(k))
            {
                out.extend(item["gifs"].as_array().unwrap().iter().cloned());
            }
        }
        if out.is_empty() {
            for code in ["AC", "AM"] {
                out.push(json!({"url":format!("https://media.tenor.com/x8v1oNUOmg4AAA{code}/bubu-dudu-bubu.gif"),"alt":raw}));
            }
        }
    }
    ok(json!({"success":true,"data":out}))
}
fn hash(s: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, s.as_bytes()).as_ref()[..12]
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}
fn allowed(url: &str, hosts: &[&str]) -> bool {
    Url::parse(url).ok().is_some_and(|u| {
        u.scheme() == "https"
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
            && u.host_str().is_some_and(|h| {
                hosts
                    .iter()
                    .any(|d| h == *d || h.ends_with(&format!(".{d}")))
            })
    })
}
async fn fetch(client: &reqwest::Client, url: &str, max: usize) -> Option<Vec<u8>> {
    let mut res = client
        .get(url)
        .timeout(Duration::from_secs(9))
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let mut out = vec![];
    while let Some(chunk) = res.chunk().await.ok()? {
        if out.len() + chunk.len() > max {
            return None;
        }
        out.extend_from_slice(&chunk)
    }
    Some(out)
}
fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}
fn parse(xml: &str, cat: &str, src: &str, host: &str) -> Vec<Value> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return vec![];
    };
    doc.descendants().filter(|n|n.has_tag_name("item")).take(40).filter_map(|n|{
 let value=|key:&str|n.children().find(|c|c.has_tag_name(key)).and_then(|c|c.text()).unwrap_or("").trim();
 let link=value("link");
 if !allowed(link,&[host]){return None}
 let title=value("title");if title.is_empty(){return None}
 let fragment=Html::parse_fragment(value("description"));
 let img=fragment.select(&sel("img")).find_map(|e|e.attr("src")).filter(|s|allowed(s,&["vnecdn.net","dantri.com.vn","tinhte.vn"]));
 let text=fragment.root_element().text().collect::<Vec<_>>().join(" ");
 let time=chrono::DateTime::parse_from_rfc2822(value("pubDate")).map(|d|d.to_utc().to_rfc3339()).unwrap_or_else(|_|sqlx_time());
 Some(json!({"id":hash(&format!("{cat}|{link}")),"link":link,"title":title,"content":text.trim().chars().take(360).collect::<String>(),"category":cat,"source":src,"createdAt":time,"imageUrl":img}))
 }).collect()
}
async fn entries(a: &App) -> (Vec<Value>, bool) {
    let mut cache = a.news.0.lock().await;
    if let Some((when, rows, stale)) = cache.as_ref() {
        if when.elapsed().as_secs() < 300 {
            return (rows.clone(), *stale);
        }
    }
    let parts =
        futures_util::future::join_all(FEEDS.into_iter().map(|(path, cat, source)| async move {
            let Some(bytes) = fetch(&a.http, &format!("https://{path}"), 2_000_000).await else {
                return vec![];
            };
            parse(
                &String::from_utf8_lossy(&bytes),
                cat,
                source,
                path.split('/').next().unwrap(),
            )
        }))
        .await;
    let stale = parts.iter().any(Vec::is_empty);
    let mut rows: Vec<_> = parts.into_iter().flatten().collect();
    if stale {
        if let Some((_, old, _)) = cache.as_ref() {
            for item in old {
                if !rows.iter().any(|v| v["id"] == item["id"]) {
                    rows.push(item.clone())
                }
            }
        }
    }
    rows.sort_by_cached_key(|v| std::cmp::Reverse(field(v, "createdAt")));
    rows.truncate(240);
    *cache = Some((Instant::now(), rows.clone(), stale));
    (rows, stale)
}
async fn latest(State(a): A, Query(q): Query<Value>) -> Response {
    let (mut rows, stale) = entries(&a).await;
    let cat = field(&q, "category");
    if !cat.is_empty() && cat != "all" {
        rows.retain(|v| v["category"] == cat)
    }
    let missing: Vec<_> = ["Vietnam", "World", "Tech_AI"]
        .into_iter()
        .filter(|c| !rows.iter().any(|r| r["category"] == *c))
        .collect();
    ok(
        json!({"success":!rows.is_empty(),"data":rows,"stale":stale,"updatedAt":sqlx_time(),"missingCategories":missing}),
    )
}
fn extract(html: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let mut out = vec![];
    let Some(article) = doc
        .select(&sel(
            ".fck_detail,.singular-content,.article-content,.bbWrapper,.xfBody,article",
        ))
        .next()
    else {
        return out;
    };
    for item in article.select(&sel("p,h2,h3,img,figcaption")).take(400) {
        if item.value().name() == "img" {
            if let Some(url) = item
                .attr("data-src")
                .or(item.attr("src"))
                .filter(|url| allowed(url, &["vnecdn.net", "dantri.com.vn", "tinhte.vn"]))
            {
                out.push(json!({"type":"image","imageId":hash(url),"alt":item.attr("alt").unwrap_or(""),"url":url}))
            }
        } else {
            let text = item.text().collect::<Vec<_>>().join(" ");
            let text = text.trim();
            if !text.is_empty() {
                out.push(json!({"type":match item.value().name(){"h2"|"h3"=>"heading","figcaption"=>"caption",_=>"paragraph"},"text":text.chars().take(10000).collect::<String>()}))
            }
        }
    }
    out
}
async fn article(a: &App, id: &str, full: bool) -> R<Value> {
    let mut row = entries(a)
        .await
        .0
        .into_iter()
        .find(|v| v["id"] == id)
        .ok_or(StatusCode::NOT_FOUND)?;
    if full {
        let blocks = fetch(&a.http, &field(&row, "link"), 3_000_000)
            .await
            .map(|bytes| extract(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default();
        row["available"] = json!(!blocks.is_empty());
        row["blocks"] = json!(blocks);
    }
    Ok(row)
}
async fn content(State(a): A, Path(id): Path<String>) -> Response {
    match article(&a, &id, true).await {
        Ok(row) => ok(json!({"success":true,"data":row})),
        Err(e) => fail(e),
    }
}
async fn image(State(a): A, Path(id): Path<String>) -> Http {
    let row = article(&a, &id, false).await.unwrap_or_default();
    picture(&a, &field(&row, "imageUrl")).await
}
async fn article_image(State(a): A, Path((id, img)): Path<(String, String)>) -> Http {
    let row = article(&a, &id, true).await.unwrap_or_default();
    let url = row["blocks"]
        .as_array()
        .and_then(|v| v.iter().find(|b| b["imageId"] == img))
        .and_then(|b| b["url"].as_str())
        .unwrap_or("");
    picture(&a, url).await
}
async fn picture(a: &App, url: &str) -> Http {
    if !allowed(url, &["vnecdn.net", "dantri.com.vn", "tinhte.vn"]) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(b) = fetch(&a.http, url, 12000000).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let mime = if b.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if b.starts_with(b"\x89PNG") {
        "image/png"
    } else if b.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    };
    (
        [
            ("content-type", mime),
            ("cache-control", "public, max-age=3600"),
            ("x-content-type-options", "nosniff"),
        ],
        b,
    )
        .into_response()
}
async fn preview(State(a): A, h: HeaderMap, Query(q): Query<Value>) -> Response {
    if let Err(e) = account::identity(&a, &h).await {
        return fail(e);
    }
    let raw = field(&q, "url");
    let Ok(url) = Url::parse(&raw) else {
        return fail(StatusCode::BAD_REQUEST);
    };
    let Some(host) = url.domain() else {
        return fail(StatusCode::BAD_REQUEST);
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return fail(StatusCode::BAD_REQUEST);
    }
    let Ok(mut addrs) = tokio::net::lookup_host((host, 443)).await else {
        return fail(StatusCode::BAD_REQUEST);
    };
    let Some(addr) = addrs.find(|addr| match addr.ip() {
        std::net::IpAddr::V4(ip) => {
            let [x, y, _, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && x > 0
                && x < 224
                && !(x == 100 && (64..128).contains(&y))
                && !(x == 198 && (18..20).contains(&y))
                && !(x == 192 && y == 0)
        }
        _ => false,
    }) else {
        return fail(StatusCode::BAD_REQUEST);
    };
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .resolve(host, addr)
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return fail(StatusCode::BAD_GATEWAY);
    };
    let Some(bytes) = fetch(&client, &raw, 2_000_000).await else {
        return fail(StatusCode::BAD_GATEWAY);
    };
    let html = Html::parse_document(&String::from_utf8_lossy(&bytes));
    let meta = |key: &str| {
        html.select(&sel(&format!(
            "meta[property='og:{key}'],meta[name='{key}']"
        )))
        .find_map(|n| n.attr("content"))
        .unwrap_or("")
        .to_string()
    };
    let mut title = meta("title");
    if title.is_empty() {
        title = html
            .select(&sel("title"))
            .next()
            .map(|n| n.text().collect::<String>())
            .unwrap_or_default()
    }
    ok(
        json!({"success":true,"data":{"title":title,"description":meta("description"),"image":meta("image"),"siteName":meta("site_name"),"url":raw}}),
    )
}
#[test]
fn only_trusted_news_sources() {
    let rows=parse("<rss><item><title>Test</title><link>https://vnexpress.net/test</link><description><![CDATA[<p>News</p>]]></description></item><item><title>Other</title><link>https://example.org/</link></item></rss>","Vietnam","test","vnexpress.net");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["content"], "News");
    assert_eq!(
        extract("<article><p>Text</p><img src='http://localhost/x'></article>").len(),
        1
    );
}
