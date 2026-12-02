use crate::manager::ClientManager;
use crate::plugins::{escape_html, CommandContext};
use chrono::Utc;
use grammers_client::message::{InputMessage, Message};
use grammers_client::Client;
use grammers_session::types::PeerKind;
use grammers_tl_types as tl;
use std::time::Duration;

const PASSIVE_REPLY_COOLDOWN: Duration = Duration::from_secs(8);
const MAX_PM_WARNS: u32 = 5;

pub async fn cmd_afk(ctx: &CommandContext<'_>) {
    let reason = if ctx.cmd.args_raw.is_empty() {
        "Tidak ada alasan".to_string()
    } else {
        ctx.cmd.args_raw.clone()
    };
    match ctx.mgr.db().set_afk(ctx.user_id, &reason).await {
        Ok(_) => {
            ctx.mgr.hot_cache().set_afk(
                ctx.user_id,
                Some(cilik_db::AfkState {
                    since_ts: Utc::now().timestamp(),
                    reason: reason.clone(),
                }),
            );
            let safe_reason = escape_html(&reason);
            ctx.edit_or_reply_html(format!(
                "💤 <b>AFK Aktif!</b>\n<b>Alasan:</b> <code>{safe_reason}</code>"
            ))
            .await
        }
        Err(e) => ctx.reply_html(format!("❌ Gagal set AFK: <code>{}</code>", escape_html(&e.to_string()))).await,
    }
}

pub async fn cmd_unafk(ctx: &CommandContext<'_>) {
    ctx.mgr.hot_cache().set_afk(ctx.user_id, None);
    let _ = ctx.mgr.db().clear_afk(ctx.user_id).await;
    ctx.edit_or_reply_html("👋 <b>AFK dinonaktifkan.</b> Selamat datang kembali!").await;
}

pub async fn cmd_pmpermit(ctx: &CommandContext<'_>) {
    let arg = ctx
        .cmd
        .args
        .first()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match arg.as_str() {
        "on" | "1" | "true" => {
            ctx.mgr.hot_cache().set_pmpermit_enabled(ctx.user_id, true);
            let _ = ctx.mgr.db().set_pmpermit_enabled(ctx.user_id, true).await;
            ctx.reply_html("🛡️ <b>PM Permit AKTIF!</b> Pesan pribadi tak dikenal akan diperingatkan.")
                .await;
        }
        "off" | "0" | "false" => {
            ctx.mgr.hot_cache().set_pmpermit_enabled(ctx.user_id, false);
            let _ = ctx.mgr.db().set_pmpermit_enabled(ctx.user_id, false).await;
            ctx.reply_html("🔓 <b>PM Permit NONAKTIF.</b>").await;
        }
        _ => {
            let cur = ctx.mgr.hot_cache().is_pmpermit_enabled(ctx.user_id);
            ctx.reply_html(format!(
                "🛡️ Status PM Permit: <b>{}</b>\nGunakan <code>.pmpermit on</code> atau <code>.pmpermit off</code>.",
                if cur { "AKTIF" } else { "NONAKTIF" }
            ))
            .await;
        }
    }
}

pub async fn cmd_approve(ctx: &CommandContext<'_>, approve: bool) {
    if ctx.msg.peer_id().kind() != PeerKind::User {
        ctx.reply_html("⚠️ Gunakan perintah ini di chat pribadi (PM) pengguna target.")
            .await;
        return;
    }
    let peer_uid = ctx.msg.peer_id().bare_id_unchecked();
    if approve {
        ctx.mgr.hot_cache().set_pm_approved(ctx.user_id, peer_uid, true);
        let _ = ctx.mgr.db().approve_pm_user(ctx.user_id, peer_uid).await;
        ctx.mgr.reset_pm_warns(ctx.user_id, peer_uid);
        ctx.reply_html(format!("✅ User <code>{peer_uid}</code> disetujui untuk mengirim PM."))
            .await;
    } else {
        ctx.mgr.hot_cache().set_pm_approved(ctx.user_id, peer_uid, false);
        let _ = ctx.mgr.db().disapprove_pm_user(ctx.user_id, peer_uid).await;
        ctx.reply_html(format!("🚫 Persetujuan PM user <code>{peer_uid}</code> dicabut."))
            .await;
    }
}

/// Passive incoming message handler for AFK auto-reply & PM Permit guard (O(1) RAM hot-path + anti-spam cooldown!).
pub async fn handle_incoming_afk_and_pm(
    mgr: &ClientManager,
    client: &Client,
    owner_uid: i64,
    msg: &Message,
) {
    let is_private = msg.peer_id().kind() == PeerKind::User;
    let peer_key = msg.peer_id().bare_id_unchecked();

    // 1. AFK Auto-Reply when mentioned or messaged in PM (zero MongoDB hits + 8s cooldown!)
    if msg.mentioned() || is_private {
        if let Some(afk) = mgr.hot_cache().get_afk(owner_uid) {
            if mgr.check_and_set_cooldown(owner_uid, peer_key, "afk", PASSIVE_REPLY_COOLDOWN) {
                let elapsed = (Utc::now().timestamp() - afk.since_ts).max(0);
                let mins = elapsed / 60;
                let hrs = mins / 60;
                let dur_str = if hrs > 0 {
                    format!("{hrs} jam {} menit", mins % 60)
                } else {
                    format!("{mins} menit")
                };
                let safe_reason = escape_html(&afk.reason);
                let _ = msg
                    .reply(InputMessage::new().html(format!(
                        "💤 <b>Saya sedang AFK</b> (sejak <code>{dur_str}</code> lalu)\n<b>Alasan:</b> <code>{safe_reason}</code>"
                    )))
                    .await;
            }
        }
    }

    // 2. PM Permit Guard for unapproved private messages (O(1) RAM + 8s cooldown + auto-block at 5/5!)
    if is_private && mgr.hot_cache().is_pmpermit_enabled(owner_uid) {
        let sender_uid = msg.peer_id().bare_id_unchecked();
        if sender_uid == owner_uid
            || sender_uid == 777000
            || mgr.config().is_admin(sender_uid)
            || mgr.hot_cache().is_pm_approved_cached(owner_uid, sender_uid)
        {
            return;
        }
        // Lazy fallback check to MongoDB once per unseen PM peer
        if mgr
            .db()
            .is_pm_approved(owner_uid, sender_uid)
            .await
            .unwrap_or(false)
        {
            mgr.hot_cache().set_pm_approved(owner_uid, sender_uid, true);
            return;
        }
        if !mgr.check_and_set_cooldown(owner_uid, sender_uid, "pm", PASSIVE_REPLY_COOLDOWN) {
            return;
        }
        let warns = mgr.increment_pm_warns(owner_uid, sender_uid);
        if warns >= MAX_PM_WARNS {
            let _ = msg
                .reply(InputMessage::new().html(
                    "🚫 <b>Batas peringatan PM Security tercapai (5/5).</b> Anda telah diblokir otomatis.",
                ))
                .await;
            if let Ok(Some(peer_ref)) = msg.peer_ref().await {
                let _ = client
                    .invoke(&tl::functions::contacts::Block {
                        my_stories_from: false,
                        id: peer_ref.into(),
                    })
                    .await;
            }
            mgr.reset_pm_warns(owner_uid, sender_uid);
            return;
        }

        let sent_inline = if let Ok(Some(peer_ref)) = msg.peer_ref().await {
            crate::plugins::send_inline_to_peer(
                mgr,
                client,
                owner_uid,
                peer_ref,
                &format!("pmpermit {owner_uid} {warns}"),
            )
            .await
        } else {
            false
        };
        if !sent_inline {
            let _ = msg
                .reply(InputMessage::new().html(format!(
                    "🛡️ <b>PM Security</b> (Peringatan <code>{warns}/{MAX_PM_WARNS}</code>)\n\n\
                     Mohon tunggu persetujuan pemilik akun dan jangan spam."
                )))
                .await;
        }
    }
}
