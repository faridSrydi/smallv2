use crate::manager::ClientManager;
use crate::plugins::notes_filters::apply_note_placeholders;
use crate::plugins::{escape_html, CommandContext};
use chrono::Utc;
use grammers_client::message::{InputMessage, Message};
use grammers_client::peer::Peer;
use grammers_client::Client;
use grammers_session::types::PeerKind;
use grammers_tl_types as tl;
use std::time::Duration;

const AFK_REPLY_COOLDOWN: Duration = Duration::from_secs(8);
pub const MAX_PM_WARNS: u32 = 5;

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
        Err(e) => {
            ctx.reply_html(format!(
                "❌ Gagal set AFK: <code>{}</code>",
                escape_html(&e.to_string())
            ))
            .await
        }
    }
}

pub async fn cmd_unafk(ctx: &CommandContext<'_>) {
    ctx.mgr.hot_cache().set_afk(ctx.user_id, None);
    let _ = ctx.mgr.db().clear_afk(ctx.user_id).await;
    ctx.edit_or_reply_html("👋 <b>AFK dinonaktifkan.</b> Selamat datang kembali!")
        .await;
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
                "🛡️ Status PM Permit: <b>{}</b>\n\
                 Gunakan <code>.pmpermit on</code> atau <code>.pmpermit off</code>.\n\
                 Atur teks, media &amp; tombol PM Permit di Bot PM → <code>/setting</code> → <b>PmPermit</b>.",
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

        // Clean up ALL previous PM Permit warning messages in this PM chat!
        if let Some(peer_ref) = ctx.current_peer_ref().await {
            let mut ids_to_delete = ctx.mgr.take_pm_warn_msgs(ctx.user_id, peer_uid);
            // Also scan recent outgoing bot-inline / PM Security messages so cleanup still works even after a VPS restart!
            let bot_uid = ctx
                .mgr
                .get_cached_inline_bot(ctx.user_id)
                .map(|b| b.id.bare_id_unchecked());
            let mut iter = ctx.client.iter_messages(peer_ref).limit(25);
            while let Ok(Some(m)) = iter.next().await {
                if !m.outgoing() || m.id() == ctx.msg.id() {
                    continue;
                }
                let is_via_our_bot = m.via_bot_id().is_some_and(|vb| {
                    bot_uid.map(|bid| vb == bid).unwrap_or(true)
                });
                let looks_like_pm_warn =
                    m.text().contains("PM Security") || m.text().contains("Peringatan ");
                if (is_via_our_bot || looks_like_pm_warn) && !ids_to_delete.contains(&m.id()) {
                    ids_to_delete.push(m.id());
                }
            }
            if !ids_to_delete.is_empty() {
                let _ = ctx.client.delete_messages(peer_ref, &ids_to_delete).await;
            }
        }

        ctx.edit_or_reply_html(format!(
            "✅ User <code>{peer_uid}</code> disetujui untuk mengirim PM."
        ))
        .await;
    } else {
        ctx.mgr.hot_cache().set_pm_approved(ctx.user_id, peer_uid, false);
        let _ = ctx.mgr.db().disapprove_pm_user(ctx.user_id, peer_uid).await;
        ctx.edit_or_reply_html(format!(
            "🚫 Persetujuan PM user <code>{peer_uid}</code> dicabut."
        ))
        .await;
    }
}

/// Passive incoming message handler for AFK auto-reply & PM Permit guard.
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
            if mgr.check_and_set_cooldown(owner_uid, peer_key, "afk", AFK_REPLY_COOLDOWN) {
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

    // 2. PM Permit Guard for unapproved private messages (counts EVERY message 1/5 → 5/5 + auto-block + cleanup on `.ok`!)
    if is_private && mgr.hot_cache().is_pmpermit_enabled(owner_uid) {
        let sender_uid = msg.peer_id().bare_id_unchecked();
        let own_bot_uid = mgr
            .config()
            .bot_token
            .split(':')
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if sender_uid == owner_uid
            || sender_uid == 777000
            || (own_bot_uid > 0 && sender_uid == own_bot_uid)
            || mgr.is_known_bot(sender_uid)
            || mgr.config().is_admin(sender_uid)
            || mgr.hot_cache().is_pm_approved_cached(owner_uid, sender_uid)
        {
            return;
        }

        // Ignore ALL bots & Telegram support accounts in PM (check both `msg.sender()` and `msg.peer()`!)
        let known_user = match msg.sender() {
            Some(Peer::User(u)) => Some(u),
            _ => match msg.peer() {
                Some(Peer::User(u)) => Some(u),
                _ => None,
            },
        };
        if let Some(u) = known_user {
            if u.is_bot() || u.support() {
                mgr.mark_known_bot(sender_uid);
                return;
            }
        }

        let peer_ref_opt = msg.peer_ref().await.ok().flatten();
        let mut resolved_name_uname: Option<(String, String)> = None;

        // If `UpdateShortMessage` omitted the User entity, resolve it via `users.getUsers` so bots NEVER slip through!
        if known_user.is_none() {
            if let Some(peer_ref) = peer_ref_opt {
                if let Ok(users) = client
                    .invoke(&tl::functions::users::GetUsers {
                        id: vec![peer_ref.into()],
                    })
                    .await
                {
                    if let Some(tl::enums::User::User(u)) = users.into_iter().next() {
                        if u.bot || u.support {
                            mgr.mark_known_bot(sender_uid);
                            return;
                        }
                        let mut full = u.first_name.unwrap_or_default();
                        if let Some(last) = u.last_name {
                            if !last.is_empty() {
                                if !full.is_empty() {
                                    full.push(' ');
                                }
                                full.push_str(&last);
                            }
                        }
                        let uname = u.username.unwrap_or_else(|| "-".to_string());
                        resolved_name_uname = Some((
                            if full.is_empty() {
                                "User".to_string()
                            } else {
                                full.replace('|', " ")
                            },
                            uname.replace('|', ""),
                        ));
                    }
                }
            }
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

        if let Some(peer_ref) = peer_ref_opt {
            mgr.cache_inline_peer(owner_uid, sender_uid, peer_ref);
        }

        let warns = mgr.increment_pm_warns(owner_uid, sender_uid);

        // Delete previous PM Permit warning before sending the updated count (clean chat, exact v1 behavior!)
        if let Some(peer_ref) = peer_ref_opt {
            let old_ids = mgr.take_pm_warn_msgs(owner_uid, sender_uid);
            if !old_ids.is_empty() {
                let _ = client.delete_messages(peer_ref, &old_ids).await;
            }
        }

        if warns >= MAX_PM_WARNS {
            let _ = msg
                .reply(InputMessage::new().html(format!(
                    "🚫 <b>Batas peringatan PM Security tercapai ({warns}/{MAX_PM_WARNS}).</b> Anda telah diblokir otomatis."
                )))
                .await;
            if let Some(peer_ref) = peer_ref_opt {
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

        let (peer_name, peer_uname) = if let Some(u) = known_user {
            (
                u.full_name().replace('|', " "),
                u.username().unwrap_or("-").replace('|', ""),
            )
        } else if let Some(pair) = resolved_name_uname {
            pair
        } else {
            ("User".to_string(), "-".to_string())
        };

        let inline_q = format!(
            "pmpermit {owner_uid}|{warns}|{MAX_PM_WARNS}|{sender_uid}|{peer_uname}|{peer_name}"
        );

        let sent_inline_id = if let Some(peer_ref) = peer_ref_opt {
            crate::plugins::send_inline_to_peer_returning_id(
                mgr,
                client,
                owner_uid,
                peer_ref,
                &inline_q,
                Some(msg.id()),
            )
            .await
        } else {
            None
        };

        if let Some(mid) = sent_inline_id {
            if mid > 0 {
                mgr.record_pm_warn_msg(owner_uid, sender_uid, mid);
            }
            return;
        }

        // Plain text fallback if inline bot is unavailable (supports custom text template too!)
        let me_name = client
            .get_me()
            .await
            .map(|m| m.full_name())
            .unwrap_or_else(|_| "Owner".to_string());
        let custom_text = mgr
            .db()
            .get_pmpermit_entry(owner_uid)
            .await
            .ok()
            .flatten()
            .map(|e| e.content)
            .filter(|s| !s.trim().is_empty());

        let fallback_html = if let Some(tpl) = custom_text {
            let mut rendered =
                apply_note_placeholders(&tpl, &me_name, &peer_name, &peer_uname, sender_uid)
                    .replace("{warn}", &format!("{warns}/{MAX_PM_WARNS}"))
                    .replace("{warns}", &format!("{warns}/{MAX_PM_WARNS}"));
            if !tpl.contains("{warn}") && !tpl.contains("{warns}") {
                rendered.push_str(&format!("\n\n<i>Peringatan {warns}/{MAX_PM_WARNS}</i>"));
            }
            rendered
        } else {
            format!(
                "🛡️ <b>PM Security</b> (Peringatan <code>{warns}/{MAX_PM_WARNS}</code>)\n\n\
                 Halo {peer_name}, mohon tunggu persetujuan pemilik akun dan jangan spam."
            )
        };

        let sent_msg = match msg.reply(InputMessage::new().html(&fallback_html)).await {
            Ok(m) => Some(m),
            Err(_) => msg.reply(InputMessage::new().text(&fallback_html)).await.ok(),
        };
        if let Some(m) = sent_msg {
            mgr.record_pm_warn_msg(owner_uid, sender_uid, m.id());
        }
    }
}
