use base64::Engine as _;
use ipom::{LocalWindow, PeerWindow};
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, ORIGIN, REFERER};
use reqwest::{Client, Method as HttpMethod, StatusCode};
use serde_json::{Value, json};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::watch;
use twilight_http_ratelimiting::{Endpoint, Method, RateLimitHeaders, RateLimiter};

const API_BASE: &str = "https://discord.com/api/v10";
const DISCORD_LOGIN: &str = "https://discord.com/login";
const USER_AGENT_VALUE: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
const BROWSER_VERSION: &str = "140.0.0.0";
const FALLBACK_CLIENT_BUILD_NUMBER: u64 = 681709;
const WRITE_RETRY: Duration = Duration::from_secs(2);

pub(crate) fn windows(
    token: String,
    peer_user_id: String,
    read_interval: Duration,
) -> io::Result<(DiscordLocal, DiscordPeer)> {
    let runtime = Runtime::new()?;
    let http = Client::builder()
        .user_agent(USER_AGENT_VALUE)
        .build()
        .map_err(|error| io::Error::other(describe(&error)))?;
    let limiter = runtime.block_on(async { RateLimiter::default() });
    let super_properties = discover_super_properties(&runtime, &http);
    let api = Api {
        http,
        limiter,
        authorization: authorization_value(&token)?,
        super_properties,
        peer_user_id,
        base: API_BASE.to_owned(),
    };

    let (tx, rx) = watch::channel(String::new());
    let cache = Arc::new(Mutex::new(String::new()));
    let read_interval = read_interval.max(Duration::from_millis(100));

    runtime.spawn(writer(rx, api.clone()));
    runtime.spawn(reader(api, read_interval, Arc::clone(&cache)));

    let inner = Arc::new(Inner { _runtime: runtime });
    Ok((
        DiscordLocal {
            _inner: Arc::clone(&inner),
            tx,
            last_sent: None,
        },
        DiscordPeer {
            _inner: inner,
            cache,
        },
    ))
}

pub(crate) struct DiscordLocal {
    _inner: Arc<Inner>,
    tx: watch::Sender<String>,
    last_sent: Option<String>,
}

impl LocalWindow for DiscordLocal {
    fn write(&mut self, content: &str) -> io::Result<()> {
        if self.last_sent.as_deref() == Some(content) {
            return Ok(());
        }
        self.tx.send_replace(content.to_owned());
        self.last_sent = Some(content.to_owned());
        Ok(())
    }
}

pub(crate) struct DiscordPeer {
    _inner: Arc<Inner>,
    cache: Arc<Mutex<String>>,
}

impl PeerWindow for DiscordPeer {
    fn read(&mut self) -> io::Result<String> {
        Ok(self
            .cache
            .lock()
            .map(|window| window.clone())
            .unwrap_or_default())
    }
}

struct Inner {
    _runtime: Runtime,
}

async fn writer(mut rx: watch::Receiver<String>, api: Api) {
    while rx.changed().await.is_ok() {
        loop {
            let content = rx.borrow_and_update().clone();
            match api.write_bio(&content).await {
                Ok(()) => break,
                Err(error) => {
                    eprintln!("ipod: could not write bio: {error}");
                    tokio::time::sleep(WRITE_RETRY).await;
                    if rx.has_changed().unwrap_or(true) {
                        continue;
                    }
                }
            }
        }
    }
}

async fn reader(api: Api, interval: Duration, cache: Arc<Mutex<String>>) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        match api.read_bio().await {
            Ok(bio) => {
                if let Ok(mut window) = cache.lock() {
                    *window = bio;
                }
            }
            Err(error) => eprintln!("ipod: could not read peer bio: {error}"),
        }
    }
}

#[derive(Clone)]
struct Api {
    http: Client,
    limiter: RateLimiter,
    authorization: HeaderValue,
    super_properties: String,
    peer_user_id: String,
    base: String,
}

impl Api {
    async fn write_bio(&self, content: &str) -> Result<(), String> {
        self.request(
            Method::Patch,
            "users/@me",
            &[],
            Some(json!({ "bio": content })),
        )
        .await
        .map(|_| ())
    }

    async fn read_bio(&self) -> Result<String, String> {
        let path = format!("users/{}/profile", self.peer_user_id);
        let query = [
            ("with_mutual_guilds", "false"),
            ("with_mutual_friends", "false"),
            ("with_mutual_friends_count", "false"),
        ];
        let value = self.request(Method::Get, &path, &query, None).await?;
        Ok(extract_bio(&value).unwrap_or_default().to_owned())
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<Value, String> {
        let permit = self
            .limiter
            .acquire(Endpoint {
                method,
                path: path.to_owned(),
            })
            .await;

        let http_method = match method {
            Method::Get => HttpMethod::GET,
            Method::Patch => HttpMethod::PATCH,
            _ => {
                drop(permit);
                return Err(format!("unsupported method {method:?}"));
            }
        };

        let mut request = self
            .http
            .request(http_method, format!("{}/{}", self.base, path))
            .query(query)
            .header(AUTHORIZATION, self.authorization.clone())
            .header("x-super-properties", self.super_properties.as_str())
            .header("x-discord-locale", "en-US")
            .header(ACCEPT, "*/*")
            .header(ORIGIN, "https://discord.com")
            .header(REFERER, "https://discord.com/channels/@me");
        if let Some(body) = body {
            request = request.json(&body);
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                drop(permit);
                return Err(format!("{method:?} {path}: {}", describe(&error)));
            }
        };

        let status = response.status();
        let rate_headers = parse_rate_limit_headers(response.headers());
        let text = response.text().await.unwrap_or_default();
        permit.complete(rate_headers);

        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = value
                .get("retry_after")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            tokio::time::sleep(Duration::from_secs_f64(retry_after.max(0.1))).await;
            return Err(format!(
                "{method:?} {path}: rate limited, retry after {retry_after:.2}s"
            ));
        }
        if !status.is_success() {
            return Err(format!(
                "{method:?} {path}: HTTP {status}: {}",
                snippet(&text)
            ));
        }

        Ok(value)
    }
}

fn extract_bio(value: &Value) -> Option<&str> {
    value
        .get("bio")
        .and_then(Value::as_str)
        .or_else(|| value.pointer("/user/bio").and_then(Value::as_str))
        .or_else(|| value.pointer("/user_profile/bio").and_then(Value::as_str))
        .or_else(|| value.pointer("/profile/bio").and_then(Value::as_str))
}

fn parse_rate_limit_headers(headers: &HeaderMap) -> Option<RateLimitHeaders> {
    let bucket = headers
        .get(RateLimitHeaders::BUCKET)?
        .to_str()
        .ok()?
        .as_bytes()
        .to_vec();
    let limit = headers
        .get(RateLimitHeaders::LIMIT)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    let remaining = headers
        .get(RateLimitHeaders::REMAINING)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    let reset_after: f64 = headers
        .get(RateLimitHeaders::RESET_AFTER)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;

    Some(RateLimitHeaders {
        bucket,
        limit,
        remaining,
        reset_at: Instant::now() + Duration::from_secs_f64(reset_after.max(0.0)),
    })
}

fn discover_super_properties(runtime: &Runtime, http: &Client) -> String {
    if let Ok(value) = std::env::var("DISCORD_SUPER_PROPERTIES") {
        let value = value.trim();
        if !value.is_empty() {
            return value.to_owned();
        }
    }

    let build_number = std::env::var("DISCORD_CLIENT_BUILD_NUMBER")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .or_else(|| runtime.block_on(fetch_build_number(http)))
        .unwrap_or(FALLBACK_CLIENT_BUILD_NUMBER);

    let properties = json!({
        "os": "Windows",
        "browser": "Chrome",
        "device": "",
        "system_locale": "en-US",
        "browser_user_agent": USER_AGENT_VALUE,
        "browser_version": BROWSER_VERSION,
        "os_version": "10",
        "referrer": "",
        "referring_domain": "",
        "referrer_current": "",
        "referring_domain_current": "",
        "release_channel": "stable",
        "client_build_number": build_number,
        "client_event_source": serde_json::Value::Null,
    });

    base64::engine::general_purpose::STANDARD.encode(properties.to_string())
}

async fn fetch_build_number(http: &Client) -> Option<u64> {
    let response = http
        .get(DISCORD_LOGIN)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    let body = response.text().await.ok()?;
    scrape_build_number(&body)
}

fn scrape_build_number(body: &str) -> Option<u64> {
    for needle in ["BUILD_NUMBER\":\"", "\"buildNumber\":"] {
        let Some(start) = body.find(needle) else {
            continue;
        };
        let rest = &body[start + needle.len()..];
        let digits: String = rest
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .collect();
        if let Ok(number) = digits.parse() {
            return Some(number);
        }
    }
    None
}

fn authorization_value(token: &str) -> io::Result<HeaderValue> {
    let token: String = token
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    HeaderValue::from_str(&token).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("DISCORD_TOKEN is not a valid authorization header value: {error}"),
        )
    })
}

fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

fn snippet(text: &str) -> String {
    const LIMIT: usize = 300;
    let mut out: String = text.chars().take(LIMIT).collect();
    if text.chars().count() > LIMIT {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_bio_from_user_object() {
        let value = json!({ "id": "1", "bio": "hello" });
        assert_eq!(extract_bio(&value), Some("hello"));
    }

    #[test]
    fn extracts_bio_from_profile_response() {
        let value = json!({
            "user": { "id": "1" },
            "user_profile": { "bio": "profile bio" }
        });
        assert_eq!(extract_bio(&value), Some("profile bio"));
    }

    #[test]
    fn missing_bio_is_none() {
        let value = json!({ "id": "1" });
        assert_eq!(extract_bio(&value), None);
    }

    #[test]
    fn parses_rate_limit_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(RateLimitHeaders::BUCKET, "abc".parse().unwrap());
        headers.insert(RateLimitHeaders::LIMIT, "5".parse().unwrap());
        headers.insert(RateLimitHeaders::REMAINING, "4".parse().unwrap());
        headers.insert(RateLimitHeaders::RESET_AFTER, "1.5".parse().unwrap());

        let parsed = parse_rate_limit_headers(&headers).unwrap();
        assert_eq!(parsed.bucket, b"abc");
        assert_eq!(parsed.limit, 5);
        assert_eq!(parsed.remaining, 4);
        assert!(parsed.reset_at > Instant::now());
    }

    #[test]
    fn missing_rate_limit_headers_is_none() {
        assert!(parse_rate_limit_headers(&HeaderMap::new()).is_none());
    }

    #[test]
    fn scrapes_build_number() {
        assert_eq!(
            scrape_build_number(r#"{"BUILD_NUMBER":"681709"}"#),
            Some(681709)
        );
        assert_eq!(
            scrape_build_number(r#"{"buildNumber":681710}"#),
            Some(681710)
        );
        assert_eq!(scrape_build_number("nothing here"), None);
    }
}
