use crate::manager::ClientManager;
use crate::plugins::{escape_html, CommandContext};
use grammers_client::message::{InputMessage, Message};

pub async fn cmd_save_note(ctx: &CommandContext<'_>) {
    let Some(name) = ctx.cmd.args.first() else {
        ctx.reply_html("Usage: <code>.save &lt;nama&gt; &lt;isi&gt;</code> atau balas ke pesan.")
            .await;
        return;
    };
    let content = if ctx.cmd.args.len() > 1 {
        ctx.cmd.args[1..].join(" ")
    } else if let Some(rep) = ctx.msg.get_reply().await.ok().flatten() {
        rep.text().to_string()
    } else {
        ctx.reply_html("⚠️ Berikan isi note atau balas ke pesan teks.")
            .await;
        return;
    };

    let key = name.to_ascii_lowercase();
    match ctx.mgr.db().save_text_note(ctx.user_id, &key, &content).await {
        Ok(_) => ctx.reply_html(format!("📝 Note <code>{key}</code> berhasil disimpan!")).await,
        Err(e) => ctx.reply_html(format!("❌ Gagal simpan note: <code>{e}</code>")).await,
    }
}

pub async fn cmd_get_note(ctx: &CommandContext<'_>) {
    let Some(name) = ctx.cmd.args.first() else {
        ctx.reply_html("Usage: <code>.get &lt;nama&gt;</code>").await;
        return;
    };
    let key = name.to_ascii_lowercase();
    match ctx.mgr.db().get_text_note(ctx.user_id, &key).await {
        Ok(Some(content)) => {
            // Try HTML first (supports formatted notes), fall back to plain text if note contains raw `<` / `&`!
            if ctx.msg.reply(InputMessage::new().html(&content)).await.is_err() {
                let _ = ctx.msg.reply(InputMessage::new().text(&content)).await;
            }
        }
        _ => {
            ctx.reply_html(format!(
                "⚠️ Note <code>{}</code> tidak ditemukan.",
                escape_html(&key)
            ))
            .await
        }
    }
}

pub async fn cmd_list_notes(ctx: &CommandContext<'_>) {
    let notes = ctx.mgr.db().list_notes(ctx.user_id).await.unwrap_or_default();
    if notes.is_empty() {
        ctx.reply_html("ℹ️ Belum ada note tersimpan.").await;
        return;
    }
    let body = notes
        .iter()
        .map(|n| format!("• <code>{n}</code>"))
        .collect::<Vec<_>>()
        .join("\n");
    ctx.reply_html(format!("<b>📝 Daftar Notes ({}):</b>\n{body}", notes.len()))
        .await;
}

pub async fn cmd_delete_note(ctx: &CommandContext<'_>) {
    let Some(name) = ctx.cmd.args.first() else {
        ctx.reply_html("Usage: <code>.clear &lt;nama&gt;</code>").await;
        return;
    };
    let key = name.to_ascii_lowercase();
    let _ = ctx.mgr.db().delete_note(ctx.user_id, &key).await;
    ctx.reply_html(format!("🗑️ Note <code>{key}</code> dihapus.")).await;
}

// ==================== FILTERS ====================

pub async fn cmd_save_filter(ctx: &CommandContext<'_>) {
    let Some(trigger) = ctx.cmd.args.first() else {
        ctx.reply_html("Usage: <code>.filter &lt;kata&gt; &lt;balasan&gt;</code> atau balas ke pesan.")
            .await;
        return;
    };
    let reply = if ctx.cmd.args.len() > 1 {
        ctx.cmd.args[1..].join(" ")
    } else if let Some(rep) = ctx.msg.get_reply().await.ok().flatten() {
        rep.text().to_string()
    } else {
        ctx.reply_html("⚠️ Berikan teks balasan filter atau balas ke pesan.")
            .await;
        return;
    };

    let key = trigger.to_ascii_lowercase();
    match ctx.mgr.db().save_text_filter(ctx.user_id, &key, &reply).await {
        Ok(_) => {
            ctx.mgr.hot_cache().set_filter(ctx.user_id, key.clone(), reply);
            ctx.reply_html(format!("✅ Filter <code>{key}</code> disimpan!")).await
        }
        Err(e) => ctx.reply_html(format!("❌ Gagal: <code>{e}</code>")).await,
    }
}

pub async fn cmd_list_filters(ctx: &CommandContext<'_>) {
    let map = ctx
        .mgr
        .db()
        .get_all_text_filters(ctx.user_id)
        .await
        .unwrap_or_default();
    if map.is_empty() {
        ctx.reply_html("ℹ️ Belum ada filter aktif.").await;
        return;
    }
    let body = map
        .keys()
        .map(|k| format!("• <code>{k}</code>"))
        .collect::<Vec<_>>()
        .join("\n");
    ctx.reply_html(format!("<b>🎯 Daftar Filter ({}):</b>\n{body}", map.len()))
        .await;
}

pub async fn cmd_delete_filter(ctx: &CommandContext<'_>) {
    let Some(trigger) = ctx.cmd.args.first() else {
        ctx.reply_html("Usage: <code>.stop &lt;kata&gt;</code>").await;
        return;
    };
    let key = trigger.to_ascii_lowercase();
    ctx.mgr.hot_cache().remove_filter(ctx.user_id, &key);
    let _ = ctx.mgr.db().delete_filter(ctx.user_id, &key).await;
    ctx.reply_html(format!("🗑️ Filter <code>{key}</code> dihapus.")).await;
}

/// Passive incoming message filter matcher (O(1) RAM lookup — zero MongoDB hits!).
pub async fn handle_incoming_filters(mgr: &ClientManager, owner_uid: i64, msg: &Message) {
    let text = msg.text().trim();
    if text.is_empty() {
        return;
    }
    let lower = text.to_ascii_lowercase();
    if let Some(reply_text) = mgr.hot_cache().match_filter(owner_uid, &lower) {
        let _ = msg.reply(InputMessage::new().text(reply_text)).await;
    }
}

// ==================== SUDO USERS ====================

pub async fn cmd_sudo(ctx: &CommandContext<'_>, add: bool) {
    if !ctx.msg.outgoing() {
        ctx.reply_html("⛔ Hanya pemilik akun yang bisa mengubah daftar SUDO.")
            .await;
        return;
    }
    let target_uid = if let Some(rep) = ctx.msg.get_reply().await.ok().flatten() {
        rep.sender_id().map(|p| p.bare_id_unchecked())
    } else {
        ctx.cmd.args.first().and_then(|s| s.parse::<i64>().ok())
    };
    let Some(uid) = target_uid else {
        ctx.reply_html("<b>Balas ke pesan user atau berikan user_id angka!</b>")
            .await;
        return;
    };

    if add {
        ctx.mgr.hot_cache().add_sudo(ctx.user_id, uid);
        let _ = ctx.mgr.db().add_sudo_user(ctx.user_id, uid).await;
        ctx.reply_html(format!("✅ User <code>{uid}</code> ditambahkan ke SUDO."))
            .await;
    } else {
        ctx.mgr.hot_cache().remove_sudo(ctx.user_id, uid);
        let _ = ctx.mgr.db().remove_sudo_user(ctx.user_id, uid).await;
        ctx.reply_html(format!("🗑️ User <code>{uid}</code> dihapus dari SUDO."))
            .await;
    }
}

pub async fn cmd_list_sudo(ctx: &CommandContext<'_>) {
    let list = ctx
        .mgr
        .db()
        .get_sudo_users(ctx.user_id)
        .await
        .unwrap_or_default();
    if list.is_empty() {
        ctx.reply_html("ℹ️ Daftar SUDO kosong.").await;
        return;
    }
    let body = list
        .iter()
        .map(|id| format!("• <code>{id}</code>"))
        .collect::<Vec<_>>()
        .join("\n");
    ctx.reply_html(format!("<b>👑 Daftar SUDO ({}):</b>\n{body}", list.len()))
        .await;
}

/// Interactive Markdown / HTML formatting guide via inline bot (with HTML fallback).
pub async fn cmd_mdhelp(ctx: &CommandContext<'_>) {
    if ctx.send_inline_bot_query("markdown_help").await {
        let _ = ctx.msg.delete().await;
        return;
    }
    ctx.reply_html(
        "<b>📝 Panduan Format Pesan</b>\n\n\
         • <b>Tebal:</b> <code>&lt;b&gt;teks&lt;/b&gt;</code>\n\
         • <i>Miring:</i> <code>&lt;i&gt;teks&lt;/i&gt;</code>\n\
         • <code>Monospace:</code> <code>&lt;code&gt;teks&lt;/code&gt;</code>\n\
         • <u>Garis bawah:</u> <code>&lt;u&gt;teks&lt;/u&gt;</code>\n\
         • <s>Coret:</s> <code>&lt;s&gt;teks&lt;/s&gt;</code>\n\
         • <a href=\"https://t.me/ciliksmallbot\">Tautan:</a> <code>&lt;a href=\"url\"&gt;teks&lt;/a&gt;</code>",
    )
    .await;
}
