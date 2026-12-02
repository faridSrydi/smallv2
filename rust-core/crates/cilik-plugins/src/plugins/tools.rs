use crate::plugins::{escape_html, parse_flood_wait_secs, CommandContext};
use grammers_client::message::InputMessage;
use grammers_client::peer::Peer;
use grammers_session::types::PeerKind;
use std::time::{Duration, Instant};

pub async fn cmd_ping(ctx: &CommandContext<'_>) {
    let started = Instant::now();
    let Ok(m) = ctx.msg.reply(InputMessage::new().html("🏓 <code>Ping...</code>")).await else {
        return;
    };
    let ms = started.elapsed().as_millis();
    let _ = m
        .edit(InputMessage::new().html(format!(
            "🏓 <b>Pong!</b> <code>{ms} ms</code>\n\
             ⚡ <b>Engine:</b> <code>Cilik v2 Rust Core</code>\n\
             👥 <b>Online Clients:</b> <code>{}</code> | <b>Active Copies:</b> <code>{}</code>",
            ctx.mgr.active_count(),
            ctx.mgr.copy_engine().active_count()
        )))
        .await;
}

pub async fn cmd_help(ctx: &CommandContext<'_>) {
    let p = ctx.cmd.prefix.as_str();
    if let Some(cat) = ctx.cmd.args.first().map(|s| s.to_ascii_lowercase()) {
        let section = match cat.as_str() {
            "copy" | "media" => format!(
                "<b>📥 Copy &amp; Media:</b>\n\
                 • <code>{p}copy &lt;link&gt;</code>, <code>{p}copyme &lt;link&gt;</code>\n\
                 • <code>{p}mcopy &lt;link&gt;</code> (Pro), <code>{p}scopy &lt;link&gt;</code> (Pro)\n\
                 • <code>{p}send</code>, <code>{p}sendme</code>, <code>{p}cancelcopy &lt;task_id&gt;</code>"
            ),
            "vc" | "voice" | "cilikai" => format!(
                "<b>🎙️ Voice Chat &amp; CilikAI:</b>\n\
                 • <code>{p}startvc</code>, <code>{p}stopvc</code>, <code>{p}vctitle</code>\n\
                 • <code>{p}joinvc</code> / <code>{p}naik</code>, <code>{p}gbut</code>, <code>{p}runyek</code>, <code>{p}leavevc</code> / <code>{p}turun</code>\n\
                 • <code>{p}cilikai on|off</code>, <code>{p}cilikai ask &lt;pertanyaan&gt;</code>"
            ),
            "dl" | "downloader" | "yt" => format!(
                "<b>⬇️ Downloader Sosmed &amp; YouTube:</b>\n\
                 • <code>{p}dl &lt;link&gt;</code> (TikTok/IG/FB/Twitter/YT)\n\
                 • <code>{p}pic &lt;query&gt;</code>, <code>{p}vid &lt;judul&gt;</code>, <code>{p}song &lt;judul&gt;</code>"
            ),
            "sticker" | "edit" | "converter" => format!(
                "<b>🎨 Stiker, Edit &amp; Converter:</b>\n\
                 • <code>{p}kang</code>, <code>{p}tosticker</code>, <code>{p}toimg</code>, <code>{p}tiny</code>, <code>{p}mmf</code>, <code>{p}stt</code>, <code>{p}packinfo</code>, <code>{p}q</code>\n\
                 • <code>{p}togif</code>, <code>{p}tomp3</code>, <code>{p}toogg</code>, <code>{p}totext</code>, <code>{p}carbon</code>, <code>{p}rmbg</code>, <code>{p}ocr</code>, <code>{p}write</code>, <code>{p}bon</code>, <code>{p}tolink</code>"
            ),
            "admin" | "gcast" | "locks" => format!(
                "<b>📢 Gcast, Admin &amp; Locks:</b>\n\
                 • <code>{p}gcast</code>, <code>{p}addbl</code>, <code>{p}delbl</code>, <code>{p}listbl</code>\n\
                 • <code>{p}ban</code>, <code>{p}unban</code>, <code>{p}mute</code>, <code>{p}unmute</code>, <code>{p}kick</code>, <code>{p}pin</code>, <code>{p}unpin</code>, <code>{p}del</code>, <code>{p}purge</code>, <code>{p}zombies</code>\n\
                 • <code>{p}lock</code>, <code>{p}unlock</code>, <code>{p}locks</code>, <code>{p}staff</code>, <code>{p}invite</code>, <code>{p}join</code>, <code>{p}leave</code>"
            ),
            _ => format!(
                "ℹ️ Kategori tersedia: <code>copy</code>, <code>vc</code>, <code>dl</code>, <code>sticker</code>, <code>admin</code>.\n\
                 Ketik <code>{p}help</code> untuk melihat semua perintah, atau <code>/help</code> di bot untuk menu tombol interaktif."
            ),
        };
        ctx.reply_html(section).await;
        return;
    }

    // Prefer interactive inline paginated menu via `@username_bot` (matches v1!), fallback to HTML text if blocked.
    if ctx.send_inline_bot_query("help").await {
        return;
    }

    let help = format!(
        "<b>🤖 Cilik SmallUbot v2 — Daftar Perintah</b>\n\n\
         <b>📥 Copy &amp; Media (Pipelined Anti-Stuck):</b>\n\
         • <code>{p}copy &lt;link&gt;</code> — Salin konten public/restricted\n\
         • <code>{p}copyme &lt;link&gt;</code> — Salin ke Saved Messages\n\
         • <code>{p}mcopy &lt;link&gt;</code> — Salin Media Group (Pro)\n\
         • <code>{p}scopy &lt;link&gt;</code> — Salin Story (Pro)\n\
         • <code>{p}send</code> / <code>{p}sendme</code> — Salin media reply/timer\n\
         • <code>{p}cancelcopy &lt;task_id&gt;</code> — Batalkan copy\n\n\
         <b>🎙️ Voice Chat (Hybrid ntgcalls):</b>\n\
         • <code>{p}startvc</code>, <code>{p}stopvc</code>, <code>{p}vctitle</code>\n\
         • <code>{p}joinvc</code> / <code>{p}naik</code>, <code>{p}leavevc</code> / <code>{p}turun</code>, <code>{p}runyek</code>\n\n\
         <b>📢 Gcast &amp; Moderasi:</b>\n\
         • <code>{p}gcast</code>, <code>{p}addbl</code>, <code>{p}delbl</code>, <code>{p}listbl</code>\n\
         • <code>{p}ban</code>, <code>{p}unban</code>, <code>{p}mute</code>, <code>{p}unmute</code>, <code>{p}kick</code>, <code>{p}pin</code>, <code>{p}unpin</code>\n\
         • <code>{p}del</code>, <code>{p}purge</code>, <code>{p}zombies</code>, <code>{p}join</code>, <code>{p}leave</code>\n\n\
         <b>🛡️ AFK, PM Permit, Notes, Filter &amp; AutoReact:</b>\n\
         • <code>{p}afk</code>, <code>{p}unafk</code>, <code>{p}pmpermit on|off</code>, <code>{p}ok</code>, <code>{p}no</code>\n\
         • <code>{p}save</code>, <code>{p}get</code>, <code>{p}notes</code>, <code>{p}clear</code>, <code>{p}filter</code>, <code>{p}filters</code>, <code>{p}stop</code>\n\
         • <code>{p}autoreact</code>, <code>{p}delreact</code>, <code>{p}listreact</code>, <code>{p}lock</code>, <code>{p}unlock</code>, <code>{p}locks</code>\n\n\
         <b>🧰 Tools, Downloader, Media, Stiker &amp; Games:</b>\n\
         • <code>{p}dl</code>, <code>{p}pic</code>, <code>{p}vid</code>, <code>{p}song</code>, <code>{p}cilikai on|off</code>\n\
         • <code>{p}kang</code>, <code>{p}tosticker</code>, <code>{p}toimg</code>, <code>{p}tiny</code>, <code>{p}mmf</code>, <code>{p}stt</code>, <code>{p}packinfo</code>, <code>{p}q</code>\n\
         • <code>{p}togif</code>, <code>{p}tomp3</code>, <code>{p}toogg</code>, <code>{p}totext</code>, <code>{p}carbon</code>, <code>{p}rmbg</code>, <code>{p}ocr</code>, <code>{p}write</code>, <code>{p}tolink</code>\n\
         • <code>{p}logs</code>, <code>{p}logdel</code>, <code>{p}setlogs</code>, <code>{p}post</code>, <code>{p}addpost</code>, <code>{p}delpost</code>, <code>{p}listpost</code>, <code>{p}msg</code>\n\
         • <code>{p}ai</code>, <code>{p}tr</code>, <code>{p}qrgen</code>, <code>{p}qrread</code>, <code>{p}font</code>, <code>{p}hitung</code>, <code>{p}tgm</code>, <code>{p}adzan</code>\n\
         • <code>{p}price</code>, <code>{p}conv</code>, <code>{p}remind</code>, <code>{p}remindme</code>, <code>{p}sremind</code> (Pro)\n\
         • <code>{p}tagall</code>, <code>{p}canceltag</code>, <code>{p}spam</code>, <code>{p}dspam</code>, <code>{p}staff</code>, <code>{p}invite</code>, <code>{p}stats</code>, <code>{p}limit</code>, <code>{p}sg</code>\n\
         • <code>{p}suit</code>, <code>{p}uno</code>, <code>{p}asupan</code>, <code>{p}ayang</code>, <code>{p}addanim</code>, <code>{p}delanim</code>, <code>{p}listanim</code>, <code>{p}love</code>, <code>{p}dino</code>, <code>{p}santet</code>\n\
         • <code>{p}id</code>, <code>{p}whois</code>, <code>{p}addsudo</code>, <code>{p}delsudo</code>, <code>{p}listsudo</code>, <code>{p}prefix</code>, <code>{p}ping</code>, <code>{p}saran</code>"
    );
    ctx.reply_html(help).await;
}

pub async fn cmd_prefix(ctx: &CommandContext<'_>) {
    if ctx.cmd.args.is_empty() {
        let cur = escape_html(&ctx.mgr.get_prefixes(ctx.user_id).join(" "));
        ctx.reply_html(format!("⚙️ Prefix aktif: <code>{cur}</code>")).await;
        return;
    }
    if ctx.cmd.args.len() > 5 {
        ctx.reply_html("⚠️ Maksimal 5 prefix sekaligus.").await;
        return;
    }
    for p in &ctx.cmd.args {
        let char_count = p.chars().count();
        if char_count == 0 || char_count > 2 || p.chars().all(|c| c.is_alphanumeric()) {
            ctx.reply_html(
                "⚠️ Setiap prefix harus berupa 1–2 karakter simbol (contoh: <code>. - ! ^ /</code>), bukan huruf/angka biasa.",
            )
            .await;
            return;
        }
    }
    let new_prefs = ctx.cmd.args.clone();
    match ctx.mgr.db().set_prefixes(ctx.user_id, &new_prefs).await {
        Ok(_) => {
            ctx.mgr.set_prefixes_cache(ctx.user_id, new_prefs.clone());
            let joined = escape_html(&new_prefs.join(" "));
            ctx.reply_html(format!("✅ Prefix diperbarui: <code>{joined}</code>"))
                .await;
        }
        Err(e) => ctx.reply_html(format!("❌ Gagal simpan prefix: <code>{}</code>", escape_html(&e.to_string()))).await,
    }
}

pub async fn cmd_id(ctx: &CommandContext<'_>) {
    let chat_id = ctx.chat_id_signed();
    let mut text = format!(
        "<b>🆔 Informasi ID</b>\n• <b>Chat ID:</b> <code>{chat_id}</code>\n• <b>Your ID:</b> <code>{}</code>\n• <b>Message ID:</b> <code>{}</code>",
        ctx.user_id,
        ctx.msg.id()
    );
    if let Some(rep) = ctx.msg.get_reply().await.ok().flatten() {
        if let Some(sid) = rep.sender_id() {
            text.push_str(&format!("\n• <b>Replied User ID:</b> <code>{}</code>", sid.bare_id_unchecked()));
        }
        text.push_str(&format!("\n• <b>Replied Msg ID:</b> <code>{}</code>", rep.id()));
    }
    ctx.reply_html(text).await;
}

pub async fn cmd_whois(ctx: &CommandContext<'_>) {
    let peer_opt = if let Some(rep) = ctx.msg.get_reply().await.ok().flatten() {
        rep.sender().cloned()
    } else if let Some(arg) = ctx.cmd.args.first() {
        ctx.client
            .resolve_username(arg.trim_start_matches('@'))
            .await
            .ok()
            .flatten()
    } else {
        ctx.msg.sender().cloned()
    };

    let Some(Peer::User(u)) = peer_opt else {
        ctx.reply_html("⚠️ Balas ke pesan user atau berikan <code>@username</code>.")
            .await;
        return;
    };

    let uid = u.id().bare_id_unchecked();
    let full_name = u.full_name();
    let uname = u
        .username()
        .map(|s| format!("@{s}"))
        .unwrap_or_else(|| "-".to_string());
    let flags = format!(
        "{}{}",
        if u.is_bot() { "Bot" } else { "User" },
        if u.verified() { " ✓" } else { "" }
    );
    let inline_q = format!(
        "info_user {uid}|{uname}|{flags}|{}",
        full_name.replace('|', " ")
    );
    if ctx.send_inline_bot_query(&inline_q).await {
        return;
    }

    let safe_name = escape_html(&full_name);
    let safe_uname = escape_html(&uname);
    let text = format!(
        "<b>👤 User Info</b>\n\n\
         • <b>ID:</b> <code>{uid}</code>\n\
         • <b>Nama:</b> {safe_name}\n\
         • <b>Username:</b> <code>{safe_uname}</code>\n\
         • <b>Bot:</b> <code>{}</code>\n\
         • <b>Verified:</b> <code>{}</code>",
        u.is_bot(),
        u.verified()
    );
    ctx.reply_html(text).await;
}

pub async fn cmd_tagall(ctx: &CommandContext<'_>) {
    let Some(chat) = ctx.current_peer_ref().await else {
        return;
    };
    if chat.id.kind() == PeerKind::User {
        ctx.reply_html("⚠️ Perintah <code>.tagall</code> hanya untuk grup.")
            .await;
        return;
    }
    let chat_id = ctx.chat_id_signed();
    let cancel = ctx.mgr.register_tagall(ctx.user_id, chat_id);
    let client_cancel = ctx.cancel_token();
    let note = escape_html(if ctx.cmd.args_raw.is_empty() {
        "Halo semuanya!"
    } else {
        &ctx.cmd.args_raw
    });

    let mut iter = ctx.client.iter_participants(chat);
    let mut batch = Vec::with_capacity(5);

    while let Ok(Some(part)) = iter.next().await {
        if cancel.is_cancelled() || client_cancel.is_cancelled() {
            break;
        }
        if part.user.deleted() || part.user.is_bot() {
            continue;
        }
        let uid = part.user.id().bare_id_unchecked();
        let name = escape_html(part.user.first_name().unwrap_or("User"));
        batch.push(format!("<a href=\"tg://user?id={uid}\">{name}</a>"));

        if batch.len() >= 5 {
            let text = format!("{note}\n\n{}", batch.join(" • "));
            if let Err(e) = ctx
                .client
                .send_message(chat, InputMessage::new().html(text))
                .await
            {
                if let Some(secs) = parse_flood_wait_secs(&e.to_string()) {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = client_cancel.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_secs(secs.min(30))) => {}
                    }
                }
            }
            batch.clear();
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = client_cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
        }
    }

    if !batch.is_empty() && !cancel.is_cancelled() && !client_cancel.is_cancelled() {
        let text = format!("{note}\n\n{}", batch.join(" • "));
        let _ = ctx
            .client
            .send_message(chat, InputMessage::new().html(text))
            .await;
    }

    ctx.mgr.clear_tagall(ctx.user_id, chat_id);
}

pub async fn cmd_canceltag(ctx: &CommandContext<'_>) {
    let chat_id = ctx.chat_id_signed();
    if ctx.mgr.cancel_tagall(ctx.user_id, chat_id) {
        ctx.reply_html("🛑 <b>TagAll dihentikan!</b>").await;
    } else {
        ctx.reply_html("ℹ️ Tidak ada proses TagAll yang sedang berjalan di grup ini.")
            .await;
    }
}

pub async fn cmd_spam(ctx: &CommandContext<'_>, delayed: bool) {
    let Some(chat) = ctx.current_peer_ref().await else {
        return;
    };

    let (delay_ms, count, text) = if delayed {
        if ctx.cmd.args.len() < 3 {
            ctx.reply_html("Usage: <code>.dspam &lt;detik&gt; &lt;jumlah&gt; &lt;teks&gt;</code>")
                .await;
            return;
        }
        let secs: f64 = ctx.cmd.args[0].parse::<f64>().unwrap_or(1.0).clamp(0.5, 60.0);
        let cnt: usize = ctx.cmd.args[1].parse().unwrap_or(1).min(50);
        ((secs * 1000.0) as u64, cnt, ctx.cmd.args[2..].join(" "))
    } else {
        if ctx.cmd.args.len() < 2 {
            ctx.reply_html("Usage: <code>.spam &lt;jumlah&gt; &lt;teks&gt;</code>")
                .await;
            return;
        }
        let cnt: usize = ctx.cmd.args[0].parse().unwrap_or(1).min(30);
        (350u64, cnt, ctx.cmd.args[1..].join(" "))
    };

    let cancel = ctx.cancel_token();
    let _ = ctx.msg.delete().await;
    for _ in 0..count {
        if cancel.is_cancelled() {
            break;
        }
        if let Err(e) = ctx
            .client
            .send_message(chat, InputMessage::new().text(&text))
            .await
        {
            if let Some(secs) = parse_flood_wait_secs(&e.to_string()) {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(secs.min(30))) => {}
                }
            }
        }
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
        }
    }
}

/// `.tr <lang> <text or reply>` — Lightweight async Google Translate via shared reqwest pool.
pub async fn cmd_translate(ctx: &CommandContext<'_>) {
    let lang = ctx
        .cmd
        .args
        .first()
        .map(|s| s.as_str())
        .unwrap_or("id");
    let source_text = if ctx.cmd.args.len() > 1 {
        ctx.cmd.args[1..].join(" ")
    } else if let Some(rep) = ctx.msg.get_reply().await.ok().flatten() {
        rep.text().to_string()
    } else {
        ctx.reply_html("Usage: <code>.tr id hello world</code> atau balas ke pesan.")
            .await;
        return;
    };

    let client = ctx.mgr.http();
    let res = client
        .get("https://translate.googleapis.com/translate_a/single")
        .query(&[
            ("client", "gtx"),
            ("sl", "auto"),
            ("tl", lang),
            ("dt", "t"),
            ("q", source_text.as_str()),
        ])
        .timeout(Duration::from_secs(10))
        .send()
        .await;

    let Ok(resp) = res else {
        ctx.reply_html("❌ Gagal menghubungi layanan Google Translate.")
            .await;
        return;
    };
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        ctx.reply_html("❌ Respons terjemahan tidak valid.").await;
        return;
    };

    let translated: String = val
        .get(0)
        .and_then(|arr| arr.as_array())
        .map(|chunks| {
            chunks
                .iter()
                .filter_map(|c| c.get(0).and_then(|s| s.as_str()))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();

    if translated.is_empty() {
        ctx.reply_html("⚠️ Tidak ada hasil terjemahan.").await;
    } else {
        ctx.reply_html(format!(
            "🌐 <b>Terjemahan ({}):</b>\n{}",
            escape_html(lang),
            escape_html(&translated)
        ))
        .await;
    }
}

pub async fn cmd_saran(ctx: &CommandContext<'_>) {
    if ctx.cmd.args_raw.is_empty() {
        ctx.reply_html("Usage: <code>.saran isi saran Anda</code>").await;
        return;
    }
    match ctx
        .mgr
        .db()
        .add_suggestion(&ctx.cmd.args_raw, Some(ctx.user_id), "Userbot", None)
        .await
    {
        Ok(ticket) => {
            ctx.reply_html(format!(
                "✅ Saran terkirim dengan nomor tiket <b>#{ticket}</b>."
            ))
            .await
        }
        Err(e) => ctx.reply_html(format!("❌ Gagal kirim saran: <code>{e}</code>")).await,
    }
}
