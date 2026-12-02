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
async fn download_url_to_temp(
    http: &reqwest::Client,
    url: &str,
    ext: &str,
    max_bytes: usize,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut req = http.get(url).timeout(Duration::from_secs(180));
    if url.contains("tiktok") {
        req = req.header("Referer", "https://www.tiktok.com/");
    } else if url.contains("instagram") {
        req = req.header("Referer", "https://www.instagram.com/");
    } else if url.contains("youtube") || url.contains("googlevideo") {
        req = req.header("Referer", "https://www.youtube.com/");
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

async fn transcode_audio_to_mp3(
    ctx: &CommandContext<'_>,
    input: &Path,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let _permit = ctx.mgr.guard().acquire_ffmpeg().await?;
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

/// `.pic <query>` — Search & send images from Pinterest via Naze search API.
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
    let key = naze_api_key();
    let Ok(resp) = http
        .get(format!("{NAZE_BASE}/search/pinterest"))
        .query(&[("query", ctx.cmd.args_raw.as_str()), ("apikey", key.as_str())])
        .timeout(Duration::from_secs(20))
        .send()
        .await
    else {
        let _ = status.edit(InputMessage::new().html("❌ Gagal menghubungi API pencarian gambar.")).await;
        return;
    };
    let Ok(val) = resp.json::<Value>().await else {
        let _ = status.edit(InputMessage::new().html("❌ Respons pencarian tidak valid.")).await;
        return;
    };

    let mut urls = Vec::new();
    collect_urls_recursive(&val, 0, &mut urls);
    let imgs: Vec<String> = urls
        .into_iter()
        .filter(|u| {
            let l = u.to_ascii_lowercase();
            l.contains(".jpg") || l.contains(".jpeg") || l.contains(".png") || l.contains("pinimg.com")
        })
        .take(3)
        .collect();

    if imgs.is_empty() {
        let _ = status.edit(InputMessage::new().html("⚠️ Gambar tidak ditemukan.")).await;
        return;
    }

    let mut sent = 0usize;
    for img_url in imgs {
        if let Ok(tmp) = download_url_to_temp(http, &img_url, "jpg", MAX_IMAGE_DL_BYTES).await {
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

/// `.vid` / `.video <query>` & `.song` / `.lagu <query>` — YouTube Video & Audio Downloader.
pub async fn cmd_youtube(ctx: &CommandContext<'_>, audio_only: bool) {
    if !ctx.require_api_quota().await {
        return;
    }
    if ctx.cmd.args_raw.is_empty() {
        let cmd = if audio_only { ".song" } else { ".vid" };
        ctx.reply_html(format!("Usage: <code>{cmd} &lt;judul lagu/video atau link YouTube&gt;</code>"))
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
    let key = naze_api_key();
    let query = ctx.cmd.args_raw.trim();

    let (yt_link, title_fallback) = if query.contains("youtu.be/") || query.contains("youtube.com/") {
        (query.to_string(), "YouTube Media".to_string())
    } else {
        let Ok(resp) = http
            .get(format!("{NAZE_BASE}/search/youtube"))
            .query(&[("query", query), ("apikey", key.as_str())])
            .timeout(Duration::from_secs(20))
            .send()
            .await
        else {
            let _ = status.edit(InputMessage::new().html("❌ Gagal mencari di YouTube.")).await;
            return;
        };
        let Ok(val) = resp.json::<Value>().await else {
            let _ = status.edit(InputMessage::new().html("❌ Respons pencarian YouTube tidak valid.")).await;
            return;
        };
        let vid_id = val
            .pointer("/result/items/0/id/videoId")
            .or_else(|| val.pointer("/result/0/videoId"))
            .or_else(|| val.pointer("/result/0/id"))
            .and_then(|v| v.as_str());
        let title = val
            .pointer("/result/items/0/snippet/title")
            .or_else(|| val.pointer("/result/0/title"))
            .and_then(|v| v.as_str())
            .unwrap_or(query)
            .to_string();
        let Some(id) = vid_id else {
            let _ = status.edit(InputMessage::new().html("⚠️ Video YouTube tidak ditemukan.")).await;
            return;
        };
        (format!("https://youtu.be/{id}"), title)
    };

    let _ = status
        .edit(InputMessage::new().html("⬇️ <code>Mengunduh media YouTube...</code>"))
        .await;

    let mut extracted = ExtractedMedia::default();
    for ep in ["/download/youtube", "/download/aio2"] {
        if let Ok(resp) = http
            .get(format!("{NAZE_BASE}{ep}"))
            .query(&[("url", yt_link.as_str()), ("apikey", key.as_str())])
            .timeout(Duration::from_secs(30))
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                let candidate = extract_media_urls(&val);
                if !candidate.videos.is_empty() || !candidate.audios.is_empty() {
                    extracted = candidate;
                    break;
                }
            }
        }
    }

    let title = if extracted.title.is_empty() {
        title_fallback
    } else {
        extracted.title
    };
    let safe_title = escape_html(&title);
    let safe_link = escape_html(&yt_link);

    if audio_only {
        let src_url = extracted
            .audios
            .first()
            .or_else(|| extracted.videos.first())
            .cloned();
        let Some(dl_url) = src_url else {
            let _ = status.edit(InputMessage::new().html("❌ Gagal mendapatkan tautan audio.")).await;
            return;
        };
        let raw_tmp = match download_url_to_temp(http, &dl_url, "mp4", MAX_VIDEO_DL_BYTES).await {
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
                        .html(format!("🎵 <b>{safe_title}</b>\n🔗 <a href=\"{safe_link}\">YouTube</a>"))
                        .document(uploaded)
                        .attribute(Attribute::Audio {
                            duration: Duration::from_secs(0),
                            title: Some(title),
                            performer: Some("Cilik SmallUbot v2".to_string()),
                        }),
                )
                .await
                .is_ok()
            {
                let _ = status.delete().await;
                return;
            }
        }
    } else if let Some(vid_url) = extracted.videos.first() {
        match download_url_to_temp(http, vid_url, "mp4", MAX_VIDEO_DL_BYTES).await {
            Ok(tmp) => {
                if let Ok(uploaded) = ctx.client.upload_file(tmp.path()).await {
                    if ctx
                        .client
                        .send_message(
                            chat,
                            InputMessage::new()
                                .html(format!("🎬 <b>{safe_title}</b>\n🔗 <a href=\"{safe_link}\">YouTube</a>"))
                                .document(uploaded)
                                .attribute(Attribute::Video {
                                    round_message: false,
                                    supports_streaming: true,
                                    duration: Duration::from_secs(0),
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
