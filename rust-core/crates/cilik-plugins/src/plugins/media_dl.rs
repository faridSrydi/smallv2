use crate::plugins::{escape_html, CommandContext};
use grammers_client::media::Attribute;
use grammers_client::message::InputMessage;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const NAZE_BASE: &str = "https://api.naze.biz.id";
const MAX_VIDEO_DL_BYTES: usize = 150 * 1024 * 1024; // 150 MiB
const MAX_IMAGE_DL_BYTES: usize = 25 * 1024 * 1024; // 25 MiB
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
const ANDROID_VR_UA: &str = "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip";
const IOS_YT_UA: &str = "com.google.ios.youtube/19.45.4 (iPhone16,2; U; CPU iOS 18_1_0 like Mac OS X;)";

#[derive(Debug, Clone)]
pub struct ImageSearchItem {
    /// Guaranteed Telegram-compatible JPEG URL (`image/jpeg`, <= 5MB, CDN-backed) for inline `photo_url`.
    pub photo_url: String,
    /// Fast JPEG thumbnail URL for inline `thumbnail_url`.
    pub thumb_url: String,
    /// Original full-res source URL (used first by `.pic`, falling back to `photo_url`).
    pub full_url: String,
}

#[derive(Debug, Clone)]
pub struct YouTubeSearchItem {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub duration: String,
    pub thumbnail: String,
}

#[derive(Debug, Clone)]
pub struct YouTubeStreamInfo {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub duration_secs: u64,
    pub thumbnail: String,
    pub video_url: Option<String>,
    pub audio_url: Option<String>,
    pub user_agent: String,
}

/// Extract an 11-character YouTube video ID from any standard YouTube URL format.
pub fn extract_youtube_video_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.len() == 11
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None; // Plain 11-char word should still be treated as search query, not ID
    }
    let low = trimmed.to_ascii_lowercase();
    if !low.contains("youtube.com") && !low.contains("youtu.be") {
        return None;
    }

    let take_id = |s: &str| -> Option<String> {
        let id: String = s
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if id.len() == 11 {
            Some(id)
        } else {
            None
        }
    };

    for marker in ["v=", "youtu.be/", "/shorts/", "/live/", "/embed/"] {
        if let Some(pos) = low.find(marker) {
            let after = &trimmed[pos + marker.len()..];
            if let Some(id) = take_id(after) {
                return Some(id);
            }
        }
    }
    None
}

/// Parse high-res direct image URLs (`murl`) from Bing Images search HTML.
pub fn extract_bing_image_urls(html: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    for (prefix, end_delim) in [
        ("murl&quot;:&quot;", "&quot;"),
        ("\"murl\":\"", "\""),
    ] {
        let mut rest = html;
        while let Some(pos) = rest.find(prefix) {
            let after = &rest[pos + prefix.len()..];
            let Some(end) = after.find(end_delim) else {
                break;
            };
            let raw = after[..end]
                .replace("&amp;", "&")
                .replace("\\/", "/")
                .replace("\\u0026", "&");
            let low = raw.to_ascii_lowercase();
            let valid = raw.starts_with("https://")
                && raw.len() <= 450
                && !low.contains(".svg")
                && !low.contains(".gif")
                && !low.contains("data:image")
                && (low.contains(".jpg")
                    || low.contains(".jpeg")
                    || low.contains(".png")
                    || low.contains(".webp")
                    || low.contains("pinimg.com")
                    || low.contains("bing.net")
                    || low.contains("unsplash.com"));
            if valid && !out.contains(&raw) {
                out.push(raw);
                if out.len() >= limit {
                    return out;
                }
            }
            rest = &after[end + end_delim.len()..];
        }
    }
    out
}

/// Upgrade a Bing thumbnail URL (`https://ts1.mm.bing.net/th?id=OIP...&pid=15.1`) to HD JPEG (`w=1080`).
pub fn upgrade_bing_turl_hd(turl: &str) -> String {
    let base = turl.split("&pid=").next().unwrap_or(turl);
    let base = base.split("&w=").next().unwrap_or(base);
    if base.contains('?') {
        format!("{base}&w=1080&h=1080&rs=1&pid=ImgDetMain")
    } else {
        format!("{base}?w=1080&h=1080&rs=1&pid=ImgDetMain")
    }
}

/// Extract guaranteed-JPEG `(photo_url, thumb_url, full_url)` items from Bing Images HTML.
pub fn extract_bing_image_items(html: &str, limit: usize) -> Vec<ImageSearchItem> {
    let mut out = Vec::new();
    let mut seen_thumbs = Vec::new();

    for (t_prefix, end_delim) in [
        ("turl&quot;:&quot;", "&quot;"),
        ("\"turl\":\"", "\""),
    ] {
        let mut rest = html;
        while let Some(pos) = rest.find(t_prefix) {
            // Check slightly before `turl` for the paired `murl` in the same Bing JSON card
            let lookback_start = pos.saturating_sub(600);
            let before = &rest[lookback_start..pos];
            let paired_murl = ["murl&quot;:&quot;", "\"murl\":\""]
                .iter()
                .find_map(|mp| {
                    let idx = before.rfind(mp)?;
                    let slice = &before[idx + mp.len()..];
                    let end = slice.find(end_delim)?;
                    let u = slice[..end]
                        .replace("&amp;", "&")
                        .replace("\\/", "/")
                        .replace("\\u0026", "&");
                    if u.starts_with("https://") && u.len() <= 450 {
                        Some(u)
                    } else {
                        None
                    }
                });

            let after = &rest[pos + t_prefix.len()..];
            let Some(end) = after.find(end_delim) else {
                break;
            };
            let turl = after[..end]
                .replace("&amp;", "&")
                .replace("\\/", "/")
                .replace("\\u0026", "&");
            if turl.starts_with("https://")
                && turl.contains("bing.net/th")
                && !seen_thumbs.iter().any(|s| s == &turl)
            {
                seen_thumbs.push(turl.clone());
                let hd_url = upgrade_bing_turl_hd(&turl);
                let full_url = paired_murl.unwrap_or_else(|| hd_url.clone());
                out.push(ImageSearchItem {
                    photo_url: hd_url,
                    thumb_url: turl,
                    full_url,
                });
                if out.len() >= limit {
                    return out;
                }
            }
            rest = &after[end + end_delim.len()..];
        }
    }

    // Fallback: if Bing HTML only returned `murl` without `turl`, keep strict JPEG URLs
    if out.is_empty() {
        for murl in extract_bing_image_urls(html, limit) {
            let low = murl.to_ascii_lowercase();
            if low.contains(".jpg") || low.contains(".jpeg") || low.contains("pinimg.com") {
                out.push(ImageSearchItem {
                    photo_url: murl.clone(),
                    thumb_url: murl.clone(),
                    full_url: murl,
                });
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

/// Search images returning guaranteed Telegram-compatible JPEG URLs + thumbnails.
/// Waterfall: Bing Images Async (HD Bing CDN JPEG) → Bing Search HTML → Openverse JSON API → Wikimedia Commons.
pub async fn search_image_items(
    http: &reqwest::Client,
    query: &str,
    limit: usize,
) -> Vec<ImageSearchItem> {
    let clean_q = query.trim();
    if clean_q.is_empty() {
        return Vec::new();
    }

    // 1. Primary: Bing Images Async (lightweight, fast, includes Microsoft Edge CDN JPEG `turl`)
    for (url, params) in [
        (
            "https://www.bing.com/images/async",
            vec![("q", clean_q), ("first", "1"), ("count", "30"), ("mmasync", "1")],
        ),
        (
            "https://www.bing.com/images/search",
            vec![("q", clean_q), ("form", "HDRSC2"), ("first", "1")],
        ),
    ] {
        if let Ok(resp) = http
            .get(url)
            .query(&params)
            .header("User-Agent", CHROME_UA)
            .header("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(html) = resp.text().await {
                    let items = extract_bing_image_items(&html, limit);
                    if !items.is_empty() {
                        return items;
                    }
                }
            }
        }
    }

    // 2. Fallback: Openverse Official Public JSON API (never blocks datacenter VPS IPs!)
    if let Ok(resp) = http
        .get("https://api.openverse.org/v1/images/")
        .query(&[("q", clean_q), ("page_size", "20")])
        .header("User-Agent", "CilikSmallUbot/2.0 (https://t.me/SmallUbot)")
        .timeout(Duration::from_secs(12))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<Value>().await {
                let mut out = Vec::new();
                if let Some(arr) = val.get("results").and_then(|v| v.as_array()) {
                    for item in arr {
                        let Some(img) = item.get("url").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let low = img.to_ascii_lowercase();
                        if !img.starts_with("https://")
                            || (!low.ends_with(".jpg") && !low.ends_with(".jpeg"))
                        {
                            continue;
                        }
                        let thumb = item
                            .get("thumbnail")
                            .and_then(|v| v.as_str())
                            .filter(|s| s.starts_with("https://"))
                            .unwrap_or(img);
                        out.push(ImageSearchItem {
                            photo_url: img.to_string(),
                            thumb_url: thumb.to_string(),
                            full_url: img.to_string(),
                        });
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
    }

    // 3. Fallback: Wikimedia Commons API (free, zero API key)
    if let Ok(resp) = http
        .get("https://commons.wikimedia.org/w/api.php")
        .query(&[
            ("action", "query"),
            ("generator", "search"),
            ("gsrsearch", clean_q),
            ("gsrnamespace", "6"),
            ("gsrlimit", "15"),
            ("prop", "imageinfo"),
            ("iiprop", "url"),
            ("format", "json"),
        ])
        .header("User-Agent", "CilikSmallUbot/2.0 (https://t.me/SmallUbot)")
        .timeout(Duration::from_secs(12))
        .send()
        .await
    {
        if let Ok(val) = resp.json::<Value>().await {
            let mut out = Vec::new();
            if let Some(pages) = val.pointer("/query/pages").and_then(|v| v.as_object()) {
                for page in pages.values() {
                    if let Some(u) = page.pointer("/imageinfo/0/url").and_then(|v| v.as_str()) {
                        let low = u.to_ascii_lowercase();
                        if u.starts_with("https://")
                            && (low.ends_with(".jpg") || low.ends_with(".jpeg"))
                        {
                            out.push(ImageSearchItem {
                                photo_url: u.to_string(),
                                thumb_url: u.to_string(),
                                full_url: u.to_string(),
                            });
                            if out.len() >= limit {
                                break;
                            }
                        }
                    }
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    Vec::new()
}

/// Search images directly via Bing Images (zero API key!) with Openverse & Wikimedia Commons fallback.
pub async fn search_images(http: &reqwest::Client, query: &str, limit: usize) -> Vec<String> {
    search_image_items(http, query, limit)
        .await
        .into_iter()
        .map(|it| it.full_url)
        .collect()
}

/// Extract balanced JSON object `{...}` starting at the first `{` of `slice`.
fn extract_balanced_json_object(slice: &str) -> Option<&str> {
    if !slice.starts_with('{') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for (idx, ch) in slice.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&slice[..=idx]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parse `videoRenderer` entries directly from YouTube search HTML (`ytInitialData`).
pub fn parse_youtube_search_html(html: &str, limit: usize) -> Vec<YouTubeSearchItem> {
    const MARKER: &str = "\"videoRenderer\":";
    let mut out = Vec::new();
    let mut seen = Vec::new();
    let mut rest = html;

    while let Some(pos) = rest.find(MARKER) {
        let after = &rest[pos + MARKER.len()..];
        if let Some(obj_str) = extract_balanced_json_object(after) {
            if let Ok(v) = serde_json::from_str::<Value>(obj_str) {
                if let Some(vid_id) = v.get("videoId").and_then(|x| x.as_str()) {
                    if vid_id.len() == 11 && !seen.iter().any(|s| s == vid_id) {
                        seen.push(vid_id.to_string());
                        let title = v
                            .pointer("/title/runs/0/text")
                            .or_else(|| v.pointer("/title/simpleText"))
                            .and_then(|x| x.as_str())
                            .unwrap_or("YouTube Video")
                            .to_string();
                        let channel = v
                            .pointer("/ownerText/runs/0/text")
                            .or_else(|| v.pointer("/longBylineText/runs/0/text"))
                            .and_then(|x| x.as_str())
                            .unwrap_or("YouTube")
                            .to_string();
                        let duration = v
                            .pointer("/lengthText/simpleText")
                            .and_then(|x| x.as_str())
                            .unwrap_or("LIVE")
                            .to_string();
                        let thumbnail = format!("https://i.ytimg.com/vi/{vid_id}/hqdefault.jpg");
                        out.push(YouTubeSearchItem {
                            video_id: vid_id.to_string(),
                            title,
                            channel,
                            duration,
                            thumbnail,
                        });
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
            rest = &after[obj_str.len()..];
        } else {
            rest = after;
        }
    }
    out
}

/// Search YouTube directly (supports both direct YouTube links and free-text search queries; zero API key!).
pub async fn search_youtube(
    http: &reqwest::Client,
    query: &str,
    limit: usize,
) -> Vec<YouTubeSearchItem> {
    let clean = query.trim();
    if clean.is_empty() {
        return Vec::new();
    }

    // 1. Direct YouTube URL → resolve metadata cleanly via oEmbed (instant!)
    if let Some(vid_id) = extract_youtube_video_id(clean) {
        let watch_url = format!("https://www.youtube.com/watch?v={vid_id}");
        let mut title = format!("YouTube Video ({vid_id})");
        let mut channel = "YouTube".to_string();
        let mut duration = String::new();
        if let Ok(resp) = http
            .get("https://www.youtube.com/oembed")
            .query(&[("url", watch_url.as_str()), ("format", "json")])
            .header("User-Agent", CHROME_UA)
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                if let Some(t) = val.get("title").and_then(|v| v.as_str()) {
                    title = t.to_string();
                }
                if let Some(a) = val.get("author_name").and_then(|v| v.as_str()) {
                    channel = a.to_string();
                }
            }
        }
        if let Ok(info) = resolve_youtube_streams(http, &vid_id).await {
            if !info.title.is_empty() {
                title = info.title;
            }
            if !info.channel.is_empty() {
                channel = info.channel;
            }
            if info.duration_secs > 0 {
                let mins = info.duration_secs / 60;
                let secs = info.duration_secs % 60;
                duration = format!("{mins}:{secs:02}");
            }
        }
        return vec![YouTubeSearchItem {
            thumbnail: format!("https://i.ytimg.com/vi/{vid_id}/hqdefault.jpg"),
            video_id: vid_id,
            title,
            channel,
            duration: if duration.is_empty() { "-".to_string() } else { duration },
        }];
    }

    // 2. Keyword search via direct YouTube HTML results
    if let Ok(resp) = http
        .get("https://www.youtube.com/results")
        .query(&[("search_query", clean)])
        .header("User-Agent", CHROME_UA)
        .header("Accept-Language", "en-US,en;q=0.9")
        .timeout(Duration::from_secs(15))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(html) = resp.text().await {
                return parse_youtube_search_html(&html, limit);
            }
        }
    }

    Vec::new()
}

/// Resolve direct downloadable video/audio streams from YouTube InnerTube API (`ANDROID_VR` → `IOS` fallback).
pub async fn resolve_youtube_streams(
    http: &reqwest::Client,
    video_id: &str,
) -> anyhow::Result<YouTubeStreamInfo> {
    let clients = [
        (
            ANDROID_VR_UA,
            serde_json::json!({
                "videoId": video_id,
                "context": {
                    "client": {
                        "clientName": "ANDROID_VR",
                        "clientVersion": "1.60.19",
                        "androidSdkVersion": 32,
                        "hl": "en",
                        "gl": "US"
                    }
                }
            }),
        ),
        (
            IOS_YT_UA,
            serde_json::json!({
                "videoId": video_id,
                "context": {
                    "client": {
                        "clientName": "IOS",
                        "clientVersion": "19.45.4",
                        "deviceMake": "Apple",
                        "deviceModel": "iPhone16,2",
                        "hl": "en",
                        "gl": "US"
                    }
                }
            }),
        ),
    ];

    let mut last_reason = String::from("Tidak dapat mengambil stream YouTube");
    for (ua, body) in clients {
        let Ok(resp) = http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("User-Agent", ua)
            .header("Content-Type", "application/json")
            .json(&body)
            .timeout(Duration::from_secs(15))
            .send()
            .await
        else {
            continue;
        };
        let Ok(val) = resp.json::<Value>().await else {
            continue;
        };
        let status = val
            .pointer("/playabilityStatus/status")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if status != "OK" {
            if let Some(reason) = val.pointer("/playabilityStatus/reason").and_then(|v| v.as_str()) {
                last_reason = reason.to_string();
            }
            continue;
        }

        let title = val
            .pointer("/videoDetails/title")
            .and_then(|v| v.as_str())
            .unwrap_or("YouTube Video")
            .to_string();
        let channel = val
            .pointer("/videoDetails/author")
            .and_then(|v| v.as_str())
            .unwrap_or("YouTube")
            .to_string();
        let duration_secs = val
            .pointer("/videoDetails/lengthSeconds")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let thumbnail = format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg");

        // Pick best muxed H.264/MP4 video stream (fits Telegram cleanly)
        let mut best_video: Option<(u64, String)> = None;
        if let Some(formats) = val.pointer("/streamingData/formats").and_then(|v| v.as_array()) {
            for f in formats {
                let Some(url) = f.get("url").and_then(|v| v.as_str()) else {
                    continue;
                };
                let mime = f.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
                if !mime.contains("video/mp4") {
                    continue;
                }
                let score = f.get("height").and_then(|v| v.as_u64()).unwrap_or(360);
                if best_video.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                    best_video = Some((score, url.to_string()));
                }
            }
        }

        // Pick best audio/mp4 stream from adaptiveFormats
        let mut best_audio: Option<(u64, String)> = None;
        if let Some(adaptive) = val
            .pointer("/streamingData/adaptiveFormats")
            .and_then(|v| v.as_array())
        {
            for f in adaptive {
                let Some(url) = f.get("url").and_then(|v| v.as_str()) else {
                    continue;
                };
                let mime = f.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
                if !mime.starts_with("audio/mp4") && !mime.starts_with("audio/webm") {
                    continue;
                }
                let mp4_bonus = if mime.starts_with("audio/mp4") { 1_000_000 } else { 0 };
                let br = f.get("bitrate").and_then(|v| v.as_u64()).unwrap_or(0);
                let score = mp4_bonus + br;
                if best_audio.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                    best_audio = Some((score, url.to_string()));
                }
            }
        }

        if best_video.is_some() || best_audio.is_some() {
            return Ok(YouTubeStreamInfo {
                video_id: video_id.to_string(),
                title,
                channel,
                duration_secs,
                thumbnail,
                video_url: best_video.map(|(_, u)| u),
                audio_url: best_audio.map(|(_, u)| u),
                user_agent: ua.to_string(),
            });
        }
    }

    anyhow::bail!("{last_reason}")
}

fn naze_api_key() -> String {
    std::env::var("NAZE_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "nz-5e3ccd8154".to_string())
}

#[derive(Debug, Default)]
pub struct ExtractedMedia {
    pub videos: Vec<String>,
    pub images: Vec<String>,
    pub audios: Vec<String>,
    pub title: String,
}

/// Recursively extract video/image/audio URLs from Naze downloader JSON payloads.
pub fn extract_media_urls(val: &Value) -> ExtractedMedia {
    let mut out = ExtractedMedia::default();
    let mut cur = val;
    for _ in 0..4 {
        if let Some(inner) = cur.get("result").or_else(|| cur.get("data")) {
            cur = inner;
        } else {
            break;
        }
    }

    if let Some(t) = cur
        .get("title")
        .or_else(|| cur.get("caption"))
        .or_else(|| cur.get("desc"))
        .and_then(|v| v.as_str())
    {
        out.title = t.to_string();
    }

    if let Some(medias) = cur.get("medias").and_then(|v| v.as_array()) {
        let mut best_video: Option<String> = None;
        for m in medias {
            if let Some(url) = m.get("url").and_then(|v| v.as_str()) {
                let mtype = m
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let ext = m
                    .get("ext")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let qual = m
                    .get("quality")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if mtype == "video" || matches!(ext.as_str(), "mp4" | "mkv" | "mov") {
                    if best_video.is_none() || (!qual.contains("watermark") && qual.contains("hd")) {
                        best_video = Some(url.to_string());
                    }
                } else if matches!(mtype.as_str(), "image" | "photo")
                    || matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp")
                {
                    out.images.push(url.to_string());
                } else if mtype == "audio" || matches!(ext.as_str(), "mp3" | "ogg" | "opus") {
                    out.audios.push(url.to_string());
                }
            }
        }
        if let Some(v) = best_video {
            out.videos.push(v);
        }
    }

    if out.videos.is_empty() && out.images.is_empty() && out.audios.is_empty() {
        let mut all = Vec::new();
        collect_urls_recursive(cur, 0, &mut all);
        for url in all {
            let low = url.to_ascii_lowercase();
            if low.contains(".mp4") || low.contains("video") {
                if !out.videos.contains(&url) {
                    out.videos.push(url);
                }
            } else if low.contains(".mp3") || low.contains(".m4a") || low.contains("audio") {
                if !out.audios.contains(&url) {
                    out.audios.push(url);
                }
            } else if low.contains(".jpg")
                || low.contains(".jpeg")
                || low.contains(".png")
                || low.contains(".webp")
            {
                if !out.images.contains(&url) {
                    out.images.push(url);
                }
            }
        }
    }
    out
}

fn collect_urls_recursive(val: &Value, depth: usize, acc: &mut Vec<String>) {
    if depth > 5 {
        return;
    }
    match val {
        Value::String(s) if s.starts_with("http://") || s.starts_with("https://") => {
            acc.push(s.clone());
        }
        Value::Array(arr) => {
            for item in arr {
                collect_urls_recursive(item, depth + 1, acc);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                if k == "thumbnail" || k == "thumb" || k == "avatar" {
                    continue;
                }
                collect_urls_recursive(v, depth + 1, acc);
            }
        }
        _ => {}
    }
}

/// Stream remote media directly to disk with a strict maximum byte cap (prevents OOM on 4 GB VPS!).
pub async fn download_url_to_temp_with_ua(
    http: &reqwest::Client,
    url: &str,
    ext: &str,
    max_bytes: usize,
    custom_ua: Option<&str>,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut req = http.get(url).timeout(Duration::from_secs(180));
    if let Some(ua) = custom_ua {
        req = req.header("User-Agent", ua);
    }
    if url.contains("tiktok") {
        req = req.header("Referer", "https://www.tiktok.com/");
    } else if url.contains("instagram") {
        req = req.header("Referer", "https://www.instagram.com/");
    } else if url.contains("youtube") || url.contains("googlevideo") {
        if custom_ua.is_none() {
            req = req.header("Referer", "https://www.youtube.com/");
        }
    }
    let mut resp = req.send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {}", resp.status());
    }
    if let Some(cl) = resp.content_length() {
        if cl as usize > max_bytes {
            anyhow::bail!(
                "Ukuran file terlalu besar ({:.1} MB, maks {} MB)",
                cl as f64 / (1024.0 * 1024.0),
                max_bytes / (1024 * 1024)
            );
        }
    }

    let tmp = tempfile::Builder::new()
        .suffix(&format!(".{ext}"))
        .tempfile()?;
    let mut f = tokio::fs::File::create(tmp.path()).await?;
    let mut total = 0usize;
    while let Some(chunk) = resp.chunk().await? {
        total = total.saturating_add(chunk.len());
        if total > max_bytes {
            anyhow::bail!(
                "Ukuran file melebihi batas maksimum ({} MB)",
                max_bytes / (1024 * 1024)
            );
        }
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    if total < 1024 {
        anyhow::bail!("File terlalu kecil/rusak ({total} bytes)");
    }
    Ok(tmp)
}

async fn download_url_to_temp(
    http: &reqwest::Client,
    url: &str,
    ext: &str,
    max_bytes: usize,
) -> anyhow::Result<tempfile::NamedTempFile> {
    download_url_to_temp_with_ua(http, url, ext, max_bytes, None).await
}

pub async fn transcode_file_to_mp3(input: &Path) -> anyhow::Result<tempfile::NamedTempFile> {
    let out = tempfile::Builder::new().suffix(".mp3").tempfile()?;
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-i",
        input.to_str().unwrap_or(""),
        "-vn",
        "-c:a",
        "libmp3lame",
        "-b:a",
        "192k",
        out.path().to_str().unwrap_or(""),
    ])
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);
    let status = tokio::time::timeout(Duration::from_secs(90), cmd.status())
        .await
        .map_err(|_| anyhow::anyhow!("Konversi audio timeout (>90 detik)"))??;
    if !status.success() {
        anyhow::bail!("ffmpeg mp3 conversion failed");
    }
    Ok(out)
}

async fn transcode_audio_to_mp3(
    ctx: &CommandContext<'_>,
    input: &Path,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let _permit = ctx.mgr.guard().acquire_ffmpeg().await?;
    transcode_file_to_mp3(input).await
}

/// `.dl <url>` — Download media from TikTok, Instagram, Twitter/X, Facebook, YouTube.
pub async fn cmd_dl(ctx: &CommandContext<'_>) {
    if !ctx.require_api_quota().await {
        return;
    }
    let Some(url) = ctx.cmd.args.first().cloned() else {
        ctx.reply_html("Usage: <code>.dl &lt;link TikTok/IG/FB/Twitter/YT&gt;</code>")
            .await;
        return;
    };
    if extract_youtube_video_id(&url).is_some() {
        cmd_youtube(ctx, false).await;
        return;
    }
    let Some(chat) = ctx.current_peer_ref().await else {
        return;
    };

    let Ok(status) = ctx
        .msg
        .reply(InputMessage::new().html("⬇️ <code>Mengambil media...</code>"))
        .await
    else {
        return;
    };

    let low = url.to_ascii_lowercase();
    let endpoints: &[&str] = if low.contains("tiktok.com") {
        &["/download/tiktok", "/download/aio2"]
    } else if low.contains("instagram.com") {
        &["/download/instagram", "/download/aio2"]
    } else if low.contains("twitter.com") || low.contains("x.com") {
        &["/download/twitter", "/download/aio2"]
    } else if low.contains("facebook.com") || low.contains("fb.watch") {
        &["/download/facebook", "/download/aio2"]
    } else if low.contains("youtube.com") || low.contains("youtu.be") {
        &["/download/youtube", "/download/aio2"]
    } else {
        &["/download/aio2"]
    };

    let http = ctx.mgr.http();
    let key = naze_api_key();
    let mut extracted = ExtractedMedia::default();

    for ep in endpoints {
        let api_url = format!("{NAZE_BASE}{ep}");
        if let Ok(resp) = http
            .get(&api_url)
            .query(&[("url", url.as_str()), ("apikey", key.as_str())])
            .timeout(Duration::from_secs(30))
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                let candidate = extract_media_urls(&val);
                if !candidate.videos.is_empty()
                    || !candidate.images.is_empty()
                    || !candidate.audios.is_empty()
                {
                    extracted = candidate;
                    break;
                }
            }
        }
    }

    if let Some(vid_url) = extracted.videos.first() {
        let _ = status
            .edit(InputMessage::new().html("📤 <code>Mengunduh &amp; mengunggah video...</code>"))
            .await;
        match download_url_to_temp(http, vid_url, "mp4", MAX_VIDEO_DL_BYTES).await {
            Ok(tmp) => match ctx.client.upload_file(tmp.path()).await {
                Ok(uploaded) => {
                    let cap = if extracted.title.is_empty() {
                        "🎬 <b>Downloaded by Cilik v2</b>".to_string()
                    } else {
                        format!("🎬 <b>{}</b>", escape_html(&extracted.title))
                    };
                    if let Err(e) = ctx
                        .client
                        .send_message(
                            chat,
                            InputMessage::new().html(cap).document(uploaded).attribute(
                                Attribute::Video {
                                    round_message: false,
                                    supports_streaming: true,
                                    duration: Duration::from_secs(0),
                                    w: 0,
                                    h: 0,
                                },
                            ),
                        )
                        .await
                    {
                        let _ = status
                            .edit(InputMessage::new().html(format!(
                                "❌ Gagal kirim video: <code>{}</code>",
                                escape_html(&e.to_string())
                            )))
                            .await;
                        return;
                    }
                    let _ = status.delete().await;
                    return;
                }
                Err(e) => {
                    let _ = status
                        .edit(InputMessage::new().html(format!(
                            "❌ Gagal upload video: <code>{}</code>",
                            escape_html(&e.to_string())
                        )))
                        .await;
                    return;
                }
            },
            Err(e) => {
                let _ = status
                    .edit(InputMessage::new().html(format!(
                        "❌ Gagal unduh video: <code>{}</code>",
                        escape_html(&e.to_string())
                    )))
                    .await;
                return;
            }
        }
    }

    if !extracted.images.is_empty() {
        let _ = status
            .edit(InputMessage::new().html("📤 <code>Mengunggah gambar...</code>"))
            .await;
        let mut sent = 0usize;
        for img_url in extracted.images.iter().take(5) {
            if let Ok(tmp) = download_url_to_temp(http, img_url, "jpg", MAX_IMAGE_DL_BYTES).await {
                if let Ok(uploaded) = ctx.client.upload_file(tmp.path()).await {
                    if ctx
                        .client
                        .send_message(chat, InputMessage::new().photo(uploaded))
                        .await
                        .is_ok()
                    {
                        sent += 1;
                    }
                }
            }
        }
        if sent > 0 {
            let _ = status.delete().await;
        } else {
            let _ = status
                .edit(InputMessage::new().html("❌ Gagal mengunduh gambar dari tautan tersebut."))
                .await;
        }
        return;
    }

    if let Some(aud_url) = extracted.audios.first() {
        if let Ok(tmp) = download_url_to_temp(http, aud_url, "mp3", MAX_VIDEO_DL_BYTES).await {
            if let Ok(uploaded) = ctx.client.upload_file(tmp.path()).await {
                if ctx
                    .client
                    .send_message(chat, InputMessage::new().document(uploaded))
                    .await
                    .is_ok()
                {
                    let _ = status.delete().await;
                    return;
                }
            }
        }
    }

    let _ = status
        .edit(InputMessage::new().html("❌ Tidak dapat mengekstrak media dari link tersebut."))
        .await;
}

/// `.pic <query>` — Search & send images directly (Bing Images + Wikimedia fallback; zero external API key).
pub async fn cmd_pic(ctx: &CommandContext<'_>) {
    if !ctx.require_api_quota().await {
        return;
    }
    if ctx.cmd.args_raw.is_empty() {
        ctx.reply_html("Usage: <code>.pic lion digital art</code>").await;
        return;
    }
    let Some(chat) = ctx.current_peer_ref().await else {
        return;
    };
    let Ok(status) = ctx
        .msg
        .reply(InputMessage::new().html("🔎 <code>Mencari gambar...</code>"))
        .await
    else {
        return;
    };

    let http = ctx.mgr.http();
    let imgs = search_image_items(http, ctx.cmd.args_raw.trim(), 12).await;
    if imgs.is_empty() {
        let _ = status
            .edit(InputMessage::new().html("⚠️ Gambar tidak ditemukan."))
            .await;
        return;
    }

    let mut sent = 0usize;
    for item in imgs {
        if sent >= 3 {
            break;
        }
        // Try full-res source first, fall back to Microsoft Bing HD JPEG CDN if hotlink-blocked!
        let tmp_res = match download_url_to_temp_with_ua(
            http,
            &item.full_url,
            "jpg",
            MAX_IMAGE_DL_BYTES,
            Some(CHROME_UA),
        )
        .await
        {
            Ok(t) => Ok(t),
            Err(_) if item.photo_url != item.full_url => {
                download_url_to_temp_with_ua(
                    http,
                    &item.photo_url,
                    "jpg",
                    MAX_IMAGE_DL_BYTES,
                    Some(CHROME_UA),
                )
                .await
            }
            Err(e) => Err(e),
        };
        if let Ok(tmp) = tmp_res {
            if let Ok(uploaded) = ctx.client.upload_file(tmp.path()).await {
                if ctx
                    .client
                    .send_message(chat, InputMessage::new().photo(uploaded))
                    .await
                    .is_ok()
                {
                    sent += 1;
                }
            }
        }
    }
    if sent > 0 {
        let _ = status.delete().await;
    } else {
        let _ = status
            .edit(InputMessage::new().html("❌ Semua gambar gagal diunduh dari server sumber."))
            .await;
    }
}

/// `.vid` / `.video <query>` & `.song` / `.lagu <query>` — Direct YouTube Search + InnerTube Downloader.
pub async fn cmd_youtube(ctx: &CommandContext<'_>, audio_only: bool) {
    if !ctx.require_api_quota().await {
        return;
    }
    if ctx.cmd.args_raw.is_empty() {
        let cmd = if audio_only { ".song" } else { ".vid" };
        ctx.reply_html(format!(
            "Usage: <code>{cmd} &lt;judul lagu/video atau link YouTube&gt;</code>"
        ))
        .await;
        return;
    }
    let Some(chat) = ctx.current_peer_ref().await else {
        return;
    };

    let Ok(status) = ctx
        .msg
        .reply(InputMessage::new().html("🔎 <code>Mencari di YouTube...</code>"))
        .await
    else {
        return;
    };

    let http = ctx.mgr.http();
    let query = ctx.cmd.args_raw.trim();

    let (vid_id, title_fallback) = if let Some(id) = extract_youtube_video_id(query) {
        (id, "YouTube Media".to_string())
    } else {
        let items = search_youtube(http, query, 3).await;
        let Some(first) = items.into_iter().next() else {
            let _ = status
                .edit(InputMessage::new().html("⚠️ Video YouTube tidak ditemukan."))
                .await;
            return;
        };
        (first.video_id, first.title)
    };

    let yt_link = format!("https://youtu.be/{vid_id}");
    let _ = status
        .edit(InputMessage::new().html("⬇️ <code>Mengunduh media YouTube...</code>"))
        .await;

    let stream = match resolve_youtube_streams(http, &vid_id).await {
        Ok(s) => s,
        Err(e) => {
            let _ = status
                .edit(InputMessage::new().html(format!(
                    "❌ Gagal mengambil stream YouTube: <code>{}</code>",
                    escape_html(&e.to_string())
                )))
                .await;
            return;
        }
    };

    let title = if stream.title.is_empty() {
        title_fallback
    } else {
        stream.title
    };
    let safe_title = escape_html(&title);
    let safe_link = escape_html(&yt_link);

    if audio_only {
        let Some(dl_url) = stream.audio_url.or(stream.video_url) else {
            let _ = status
                .edit(InputMessage::new().html("❌ Gagal mendapatkan tautan audio."))
                .await;
            return;
        };
        let raw_tmp = match download_url_to_temp_with_ua(
            http,
            &dl_url,
            "m4a",
            MAX_VIDEO_DL_BYTES,
            Some(&stream.user_agent),
        )
        .await
        {
            Ok(t) => t,
            Err(e) => {
                let _ = status
                    .edit(InputMessage::new().html(format!(
                        "❌ Gagal mengunduh file audio: <code>{}</code>",
                        escape_html(&e.to_string())
                    )))
                    .await;
                return;
            }
        };
        let mp3_tmp = match transcode_audio_to_mp3(ctx, raw_tmp.path()).await {
            Ok(t) => t,
            Err(e) => {
                let _ = status
                    .edit(InputMessage::new().html(format!(
                        "❌ Gagal mengonversi ke MP3: <code>{}</code>",
                        escape_html(&e.to_string())
                    )))
                    .await;
                return;
            }
        };
        if let Ok(uploaded) = ctx.client.upload_file(mp3_tmp.path()).await {
            if ctx
                .client
                .send_message(
                    chat,
                    InputMessage::new()
                        .html(format!(
                            "🎵 <b>{safe_title}</b>\n🔗 <a href=\"{safe_link}\">YouTube</a>"
                        ))
                        .document(uploaded)
                        .attribute(Attribute::Audio {
                            duration: Duration::from_secs(stream.duration_secs),
                            title: Some(title),
                            performer: Some(stream.channel),
                        }),
                )
                .await
                .is_ok()
            {
                let _ = status.delete().await;
                return;
            }
        }
    } else if let Some(vid_url) = stream.video_url {
        match download_url_to_temp_with_ua(
            http,
            &vid_url,
            "mp4",
            MAX_VIDEO_DL_BYTES,
            Some(&stream.user_agent),
        )
        .await
        {
            Ok(tmp) => {
                if let Ok(uploaded) = ctx.client.upload_file(tmp.path()).await {
                    if ctx
                        .client
                        .send_message(
                            chat,
                            InputMessage::new()
                                .html(format!(
                                    "🎬 <b>{safe_title}</b>\n🔗 <a href=\"{safe_link}\">YouTube</a>"
                                ))
                                .document(uploaded)
                                .attribute(Attribute::Video {
                                    round_message: false,
                                    supports_streaming: true,
                                    duration: Duration::from_secs(stream.duration_secs),
                                    w: 0,
                                    h: 0,
                                }),
                        )
                        .await
                        .is_ok()
                    {
                        let _ = status.delete().await;
                        return;
                    }
                }
            }
            Err(e) => {
                let _ = status
                    .edit(InputMessage::new().html(format!(
                        "❌ Gagal unduh video YouTube: <code>{}</code>",
                        escape_html(&e.to_string())
                    )))
                    .await;
                return;
            }
        }
    }

    let _ = status
        .edit(InputMessage::new().html("❌ Gagal mengunduh atau mengunggah media YouTube."))
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_youtube_video_ids_and_bing_image_urls() {
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/sF80I-TQiW0?si=abc"),
            Some("sF80I-TQiW0".to_string())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtube.com/shorts/CLeZyIID9Bo"),
            Some("CLeZyIID9Bo".to_string())
        );
        assert_eq!(extract_youtube_video_id("lofi chill beats"), None);

        let bing_html = r#"foo murl&quot;:&quot;https://i.pinimg.com/736x/ab/cd.jpg&quot;,&quot;turl&quot;:&quot;https://ts1.mm.bing.net/th?id=OIP.abc123&amp;pid=15.1&quot; bar murl&quot;:&quot;https://example.com/icon.svg&quot; baz"#;
        let urls = extract_bing_image_urls(bing_html, 5);
        assert_eq!(urls, vec!["https://i.pinimg.com/736x/ab/cd.jpg"]);
        let items = extract_bing_image_items(bing_html, 5);
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].photo_url,
            "https://ts1.mm.bing.net/th?id=OIP.abc123&w=1080&h=1080&rs=1&pid=ImgDetMain"
        );
        assert_eq!(
            items[0].thumb_url,
            "https://ts1.mm.bing.net/th?id=OIP.abc123&pid=15.1"
        );
        assert_eq!(items[0].full_url, "https://i.pinimg.com/736x/ab/cd.jpg");

        let yt_html = r#"prefix "videoRenderer":{"videoId":"sF80I-TQiW0","title":{"runs":[{"text":"Lofi Hip Hop"}]},"ownerText":{"runs":[{"text":"Lofi Girl"}]},"lengthText":{"simpleText":"1:02:03"}} suffix"#;
        let vids = parse_youtube_search_html(yt_html, 5);
        assert_eq!(vids.len(), 1);
        assert_eq!(vids[0].video_id, "sF80I-TQiW0");
        assert_eq!(vids[0].title, "Lofi Hip Hop");
        assert_eq!(vids[0].channel, "Lofi Girl");
        assert_eq!(vids[0].duration, "1:02:03");
    }

    #[test]
    fn extracts_best_video_from_naze_medias() {
        let sample = serde_json::json!({
            "success": true,
            "result": {
                "title": "Demo Clip",
                "medias": [
                    { "type": "video", "ext": "mp4", "quality": "watermark", "url": "https://cdn.example/wm.mp4" },
                    { "type": "video", "ext": "mp4", "quality": "hd", "url": "https://cdn.example/hd.mp4" },
                    { "type": "audio", "ext": "mp3", "url": "https://cdn.example/sound.mp3" }
                ]
            }
        });
        let extracted = extract_media_urls(&sample);
        assert_eq!(extracted.title, "Demo Clip");
        assert_eq!(extracted.videos, vec!["https://cdn.example/hd.mp4"]);
        assert_eq!(extracted.audios, vec!["https://cdn.example/sound.mp3"]);
    }
}
