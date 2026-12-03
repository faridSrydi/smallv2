use crate::polling::EditTarget;
use crate::BotManager;
use cilik_db::NoteEntry;
use cilik_plugins::command::{format_prefixes_display, parse_and_validate_prefixes};
use cilik_plugins::plugins::escape_html;
use cilik_plugins::plugins::notes_filters::{
    apply_note_placeholders, build_note_inline_keyboard, extract_note_buttons, sanitize_note_key,
};
use serde_json::{json, Value};
use std::time::Instant;
use tracing::warn;

const NOTES_PER_PAGE: usize = 10;

#[derive(Debug, Clone)]
pub(crate) enum NoteEditorState {
    AwaitNewNoteName,
    AwaitNoteContent { name: String },
    AwaitNewPrefix,
}

pub const MARKDOWN_GUIDE_HTML: &str = "<b>📝 Panduan Format &amp; Tombol Notes</b>\n\n\
<b>1. Format Teks (HTML):</b>\n\
• <b>Tebal:</b> <code>&lt;b&gt;teks&lt;/b&gt;</code>\n\
• <i>Miring:</i> <code>&lt;i&gt;teks&lt;/i&gt;</code>\n\
• <u>Garis bawah:</u> <code>&lt;u&gt;teks&lt;/u&gt;</code>\n\
• <s>Coret:</s> <code>&lt;s&gt;teks&lt;/s&gt;</code>\n\
• <code>Monospace:</code> <code>&lt;code&gt;teks&lt;/code&gt;</code>\n\
• <a href=\"https://t.me/SmallUbot\">Tautan:</a> <code>&lt;a href=\"https://...\"&gt;teks&lt;/a&gt;</code>\n\n\
<b>2. Tombol URL &amp; Sejajar (:same):</b>\n\
• 1 baris: <code>[Channel](buttonurl:https://t.me/SmallUbot)</code>\n\
• Sejajar: <code>[Kiri](buttonurl:https://a.com:same) [Kanan](buttonurl:https://b.com)</code>\n\n\
<b>3. Tombol Callback (Pindah Note / Tutup):</b>\n\
• Pindah ke note lain: <code>[Menu 2](buttonurl:#nama_note)</code>\n\
• Tutup pesan: <code>[Tutup](buttonurl:close)</code>";

pub const USER_FORMATTING_GUIDE_HTML: &str = "<b>👤 Panduan Variabel Dinamis (User Formatting)</b>\n\n\
Gunakan variabel berikut di dalam isi note agar otomatis terisi saat note dipanggil:\n\n\
• <code>{me}</code> — Nama pemilik userbot\n\
• <code>{name}</code> / <code>{first}</code> — Nama user / lawan chat\n\
• <code>{username}</code> — Username (@user)\n\
• <code>{mention}</code> — Mention klik ke profil user\n\
• <code>{id}</code> — User ID angka\n\
• <code>{date}</code> — Tanggal saat ini (WIB)\n\
• <code>{time}</code> — Jam saat ini (WIB)";

impl BotManager {
    /// Render the main Bot PM `Setting Ubot` panel (`setting_ubot`).
    pub async fn show_setting_ubot(&self, user_id: i64, target: Option<&EditTarget>, chat_id: i64) {
        let prefs = format_prefixes_display(&self.clients.get_prefixes(user_id));
        let note_count = self.db.list_notes(user_id).await.map(|v| v.len()).unwrap_or(0);
        let pm = self.clients.hot_cache().is_pmpermit_enabled(user_id);
        let (logs, spy) = self.clients.hot_cache().logs_and_spy_flags(user_id);
        let badge = |b: bool| if b { "ON ✅" } else { "OFF ❌" };

        let html = format!(
            "⚙️ <b>Setting Userbot</b>\n\n\
             • <b>Prefix:</b> <code>{}</code>\n\
             • <b>Notes:</b> <code>{note_count} tersimpan</code>\n\
             • <b>PM Permit:</b> <code>{}</code>\n\
             • <b>Logs Mention:</b> <code>{}</code>\n\
             • <b>LogDel Spy:</b> <code>{}</code>\n\n\
             <i>Pilih menu yang ingin diatur di bawah ini:</i>",
            escape_html(&prefs),
            badge(pm),
            badge(logs),
            badge(spy),
        );
        let markup = json!({
            "inline_keyboard": [
                [{"text": "⌨️ Prefix", "callback_data": "prefix_set"}],
                [
                    {"text": "📝 Notes", "callback_data": "notes_set"},
                    {"text": "🛡️ PmPermit", "callback_data": "pmpermit_set"}
                ],
                [
                    {"text": "🔔 Logger", "callback_data": "logger_set"},
                    {"text": "🎯 Filter", "callback_data": "filter_set"}
                ],
                [{"text": "🔙 Kembali", "callback_data": "saya_start"}]
            ]
        });

        if let Some(t) = target {
            self.edit_target_html(t, &html, Some(markup)).await;
        } else {
            let _ = self.send_html_with_markup(chat_id, &html, Some(markup)).await;
        }
    }

    /// Render the paginated Bot PM Notes Manager (`notes_set` / `cb_notes_page <page>`).
    pub async fn show_notes_manager(&self, user_id: i64, page: usize, target: Option<&EditTarget>, chat_id: i64) {
        let notes = self.db.list_rich_notes(user_id).await.unwrap_or_default();
        let total = notes.len();
        let max_pages = ((total.max(1) - 1) / NOTES_PER_PAGE) + 1;
        let cur_page = page.min(max_pages.saturating_sub(1));
        let start = cur_page * NOTES_PER_PAGE;
        let slice = notes.iter().skip(start).take(NOTES_PER_PAGE);

        let mut rows: Vec<Vec<Value>> = Vec::new();
        let mut pair: Vec<Value> = Vec::new();
        for (key, entry) in slice {
            let icon = if entry.has_media() {
                "🖼️"
            } else if entry.has_buttons() {
                "🔘"
            } else {
                "📝"
            };
            pair.push(json!({
                "text": format!("{icon} {key}"),
                "callback_data": format!("aturkatakuncinotes {key}")
            }));
            if pair.len() == 2 {
                rows.push(std::mem::take(&mut pair));
            }
        }
        if !pair.is_empty() {
            rows.push(pair);
        }

        if max_pages > 1 {
            let prev_page = if cur_page == 0 { max_pages - 1 } else { cur_page - 1 };
            let next_page = (cur_page + 1) % max_pages;
            rows.push(vec![
                json!({"text": "«", "callback_data": format!("cb_notes_page {prev_page}")}),
                json!({"text": format!("{}/{max_pages}", cur_page + 1), "callback_data": "ignore"}),
                json!({"text": "»", "callback_data": format!("cb_notes_page {next_page}")}),
            ]);
        }

        let mut action_row = vec![json!({"text": "➕ Tambah", "callback_data": "cb_tambah_notes"})];
        if total > 0 {
            action_row.push(json!({"text": "🗑 Hapus semua", "callback_data": "deleteall_katakuci_notes"}));
        }
        rows.push(action_row);
        rows.push(vec![
            json!({"text": "📖 Panduan Tombol", "callback_data": "notes_guide"}),
            json!({"text": "🔙 Kembali", "callback_data": "setting_ubot"}),
        ]);

        let html = if total == 0 {
            "📝 <b>Setting Notes</b>\n\n\
             Belum ada note tersimpan.\n\
             Tekan <b>➕ Tambah</b> untuk membuat note teks, media (foto/video/file), tombol URL, atau tombol callback (<code>#nama_note</code>)."
                .to_string()
        } else {
            format!(
                "📝 <b>Setting Notes</b> (Total: <code>{total}</code>)\n\n\
                 • 📝 = teks biasa | 🔘 = tombol | 🖼️ = media\n\
                 • Panggil di chat manapun: <code>.get &lt;nama&gt;</code> atau <code>.sget &lt;nama&gt;</code>\n\n\
                 <i>Pilih kata kunci note untuk Edit, Lihat preview, atau Hapus:</i>"
            )
        };
        let markup = json!({ "inline_keyboard": rows });

        if let Some(t) = target {
            self.edit_target_html(t, &html, Some(markup)).await;
        } else {
            let _ = self.send_html_with_markup(chat_id, &html, Some(markup)).await;
        }
    }

    /// Show single-note management screen (`aturkatakuncinotes <key>`).
    pub async fn show_note_detail(&self, user_id: i64, key: &str, target: &EditTarget) {
        let Some(note) = self.db.get_rich_note(user_id, key).await.ok().flatten() else {
            self.show_notes_manager(user_id, 0, Some(target), 0).await;
            return;
        };
        let safe_key = escape_html(key);
        let preview_raw = if note.content.is_empty() {
            "(tanpa teks/caption)".to_string()
        } else {
            let mut s: String = note.content.chars().take(280).collect();
            if note.content.chars().count() > 280 {
                s.push_str("...");
            }
            s
        };
        let btn_summary = if note.buttons.is_empty() {
            "Tidak ada".to_string()
        } else {
            format!("{} tombol", note.buttons.len())
        };
        let html = format!(
            "📝 <b>Detail Note:</b> <code>{safe_key}</code>\n\n\
             • <b>Tipe:</b> <code>{}</code>\n\
             • <b>Tombol:</b> <code>{btn_summary}</code>\n\
             • <b>Panggil:</b> <code>.get {safe_key}</code> / <code>.sget {safe_key}</code>\n\n\
             <b>Isi:</b>\n<code>{}</code>",
            note.type_label(),
            escape_html(&preview_raw),
        );
        let markup = json!({
            "inline_keyboard": [
                [
                    {"text": "📨 Edit", "callback_data": format!("cbaddpesannotes {key}")},
                    {"text": "👀 Lihat", "callback_data": format!("cblihatnotes {key}")}
                ],
                [
                    {"text": "🗑️ Hapus", "callback_data": format!("cbrmpesannotesyesno {key}")}
                ],
                [
                    {"text": "🔙 Kembali", "callback_data": "notes_set"}
                ]
            ]
        });
        self.edit_target_html(target, &html, Some(markup)).await;
    }

    /// Send a live preview of a saved note (with real buttons & media!) in Bot PM (`cblihatnotes <key>`).
    pub async fn send_note_preview_in_pm(
        &self,
        chat_id: i64,
        owner_uid: i64,
        viewer_name: &str,
        viewer_uname: &str,
        key: &str,
    ) {
        let Some(note) = self.db.get_rich_note(owner_uid, key).await.ok().flatten() else {
            let _ = self
                .send_html(
                    chat_id,
                    &format!("⚠️ Note <code>{}</code> tidak ditemukan.", escape_html(key)),
                )
                .await;
            return;
        };
        let rendered = apply_note_placeholders(&note.content, viewer_name, viewer_name, viewer_uname, owner_uid);
        let kb = build_note_inline_keyboard(&note.buttons, owner_uid, 0, 0);

        if let (Some(mt), Some(fid)) = (note.media_type.as_deref(), note.file_id.as_deref()) {
            self.send_cached_media_note(chat_id, mt, fid, &rendered, kb).await;
            return;
        }
        if self
            .send_html_with_markup_checked(chat_id, &rendered, kb.clone())
            .await
            .is_err()
        {
            // Fallback to plain text if user wrote unescaped `<` / `&`
            let mut payload = json!({
                "chat_id": chat_id,
                "text": rendered,
                "disable_web_page_preview": true
            });
            if let Some(rm) = kb {
                payload["reply_markup"] = rm;
            }
            let _ = self
                .http
                .post(self.api_url("sendMessage"))
                .json(&payload)
                .send()
                .await;
        }
    }

    async fn send_cached_media_note(
        &self,
        chat_id: i64,
        media_type: &str,
        file_id: &str,
        caption_html: &str,
        markup: Option<Value>,
    ) {
        let (method, field) = match media_type {
            "photo" => ("sendPhoto", "photo"),
            "video" => ("sendVideo", "video"),
            "animation" => ("sendAnimation", "animation"),
            "sticker" => ("sendSticker", "sticker"),
            _ => ("sendDocument", "document"),
        };
        let mut payload = json!({
            "chat_id": chat_id,
            field: file_id,
        });
        if media_type != "sticker" && !caption_html.trim().is_empty() {
            payload["caption"] = json!(caption_html);
            payload["parse_mode"] = json!("HTML");
        }
        if let Some(rm) = markup {
            payload["reply_markup"] = rm;
        }
        let resp = self.http.post(self.api_url(method)).json(&payload).send().await;
        if let Ok(r) = resp {
            if !r.status().is_success() {
                // Retry without parse_mode in case caption had invalid HTML
                payload.as_object_mut().map(|m| m.remove("parse_mode"));
                let _ = self.http.post(self.api_url(method)).json(&payload).send().await;
            }
        }
    }

    /// Build Telegram Bot API InlineQueryResult for `notes_buttonsample ...`!
    pub async fn build_inline_note_result(
        &self,
        owner_uid: i64,
        me_name: &str,
        rest: &str,
    ) -> Vec<Value> {
        // Format: `notes_buttonsample <key>|<orig_mid>|<chat_id>|<peer_id>|<peer_uname>|<peer_name>`
        let parts: Vec<&str> = rest.splitn(6, '|').collect();
        let key = parts.first().copied().unwrap_or("").trim().to_ascii_lowercase();
        let orig_mid = parts.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        let chat_id = parts.get(2).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        let peer_id = parts.get(3).and_then(|s| s.parse::<i64>().ok()).unwrap_or(owner_uid);
        let peer_uname = parts.get(4).copied().unwrap_or("-");
        let peer_name = parts.get(5).copied().unwrap_or(me_name);

        let Some(note) = self.db.get_rich_note(owner_uid, &key).await.ok().flatten() else {
            return vec![];
        };

        let rendered = apply_note_placeholders(&note.content, me_name, peer_name, peer_uname, peer_id);
        let kb = build_note_inline_keyboard(&note.buttons, owner_uid, orig_mid, chat_id);

        if let (Some(mt), Some(fid)) = (note.media_type.as_deref(), note.file_id.as_deref()) {
            let mut item = match mt {
                "photo" => json!({
                    "type": "photo",
                    "id": format!("note_p_{key}"),
                    "photo_file_id": fid,
                    "title": format!("Note: {key}"),
                    "caption": rendered,
                    "parse_mode": "HTML"
                }),
                "video" => json!({
                    "type": "video",
                    "id": format!("note_v_{key}"),
                    "video_file_id": fid,
                    "title": format!("Note: {key}"),
                    "caption": rendered,
                    "parse_mode": "HTML"
                }),
                "animation" => json!({
                    "type": "mpeg4_gif",
                    "id": format!("note_g_{key}"),
                    "mpeg4_file_id": fid,
                    "title": format!("Note: {key}"),
                    "caption": rendered,
                    "parse_mode": "HTML"
                }),
                "sticker" => json!({
                    "type": "sticker",
                    "id": format!("note_s_{key}"),
                    "sticker_file_id": fid
                }),
                _ => json!({
                    "type": "document",
                    "id": format!("note_d_{key}"),
                    "document_file_id": fid,
                    "title": format!("Note: {key}"),
                    "caption": rendered,
                    "parse_mode": "HTML"
                }),
            };
            if let Some(rm) = kb {
                item["reply_markup"] = rm;
            }
            return vec![item];
        }

        let mut art = json!({
            "type": "article",
            "id": format!("note_t_{key}"),
            "title": format!("📝 Note: {key}"),
            "description": note.type_label(),
            "input_message_content": {
                "message_text": if rendered.trim().is_empty() { format!("📝 {key}") } else { rendered },
                "parse_mode": "HTML",
                "disable_web_page_preview": true
            }
        });
        if let Some(rm) = kb {
            art["reply_markup"] = rm;
        }
        vec![art]
    }

    /// Handle live callback note switching (`call_notes_sample <owner_uid> <target_key> [orig_mid] [chat_id]`)!
    pub async fn handle_call_notes_sample(
        &self,
        cb_id: &str,
        actor_id: i64,
        actor_name: &str,
        actor_uname: &str,
        rest: &str,
        target: &EditTarget,
    ) {
        let segs: Vec<&str> = rest.split_whitespace().collect();
        let Some(owner_uid) = segs.first().and_then(|s| s.parse::<i64>().ok()) else {
            self.answer_callback(cb_id, "⚠️ Callback note tidak valid.", true).await;
            return;
        };
        let Some(raw_target) = segs.get(1) else {
            self.answer_callback(cb_id, "⚠️ Target note kosong.", true).await;
            return;
        };
        let orig_mid = segs.get(2).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        let orig_cid = segs.get(3).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        let target_key = raw_target.trim_start_matches('#').to_ascii_lowercase();

        let Some(note) = self.db.get_rich_note(owner_uid, &target_key).await.ok().flatten() else {
            self.answer_callback(
                cb_id,
                &format!("⚠️ Note '{target_key}' tidak ditemukan!"),
                true,
            )
            .await;
            return;
        };

        self.answer_callback(cb_id, "", false).await;

        let rendered = apply_note_placeholders(
            &note.content,
            actor_name,
            actor_name,
            actor_uname,
            actor_id,
        );
        let kb = build_note_inline_keyboard(&note.buttons, owner_uid, orig_mid, orig_cid);

        // If target note is media (photo/video/document/animation), use `editMessageMedia`!
        if let (Some(mt), Some(fid)) = (note.media_type.as_deref(), note.file_id.as_deref()) {
            if mt != "sticker" {
                let mut media_obj = json!({
                    "type": mt,
                    "media": fid,
                    "caption": rendered,
                    "parse_mode": "HTML"
                });
                let mut payload = match target {
                    EditTarget::Chat { chat_id, message_id } => json!({
                        "chat_id": chat_id,
                        "message_id": message_id,
                        "media": media_obj
                    }),
                    EditTarget::Inline(inline_id) => json!({
                        "inline_message_id": inline_id,
                        "media": media_obj
                    }),
                };
                if let Some(rm) = &kb {
                    payload["reply_markup"] = rm.clone();
                }
                let ok = self
                    .http
                    .post(self.api_url("editMessageMedia"))
                    .json(&payload)
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false);
                if ok {
                    return;
                }
                // Retry without parse_mode if caption had unescaped HTML
                media_obj.as_object_mut().map(|m| m.remove("parse_mode"));
                payload["media"] = media_obj;
                let _ = self
                    .http
                    .post(self.api_url("editMessageMedia"))
                    .json(&payload)
                    .send()
                    .await;
                return;
            }
        }

        // Text note target: try `editMessageText` first; if current message is a media message, fall back to `editMessageCaption`!
        let text_body = if rendered.trim().is_empty() {
            format!("📝 {target_key}")
        } else {
            rendered
        };
        if self
            .edit_target_html_checked(target, &text_body, kb.clone())
            .await
            .is_err()
        {
            // Try plain text edit (in case note had raw `<` / `&`)
            let mut plain_payload = match target {
                EditTarget::Chat { chat_id, message_id } => json!({
                    "chat_id": chat_id,
                    "message_id": message_id,
                    "text": text_body,
                    "disable_web_page_preview": true
                }),
                EditTarget::Inline(inline_id) => json!({
                    "inline_message_id": inline_id,
                    "text": text_body,
                    "disable_web_page_preview": true
                }),
            };
            if let Some(rm) = &kb {
                plain_payload["reply_markup"] = rm.clone();
            }
            let ok = self
                .http
                .post(self.api_url("editMessageText"))
                .json(&plain_payload)
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if !ok {
                // Fallback for media message → text note: update its caption + keyboard
                let mut cap_payload = match target {
                    EditTarget::Chat { chat_id, message_id } => json!({
                        "chat_id": chat_id,
                        "message_id": message_id,
                        "caption": text_body,
                        "parse_mode": "HTML"
                    }),
                    EditTarget::Inline(inline_id) => json!({
                        "inline_message_id": inline_id,
                        "caption": text_body,
                        "parse_mode": "HTML"
                    }),
                };
                if let Some(rm) = kb {
                    cap_payload["reply_markup"] = rm;
                }
                let _ = self
                    .http
                    .post(self.api_url("editMessageCaption"))
                    .json(&cap_payload)
                    .send()
                    .await;
            }
        }
    }

    /// Handle Bot PM stateful interactive messages (new note name, note content/media, prefix input).
    /// Returns `true` if the message was consumed by the interactive state machine.
    pub async fn handle_note_editor_message(&self, msg: &Value, chat_id: i64, user_id: i64) -> bool {
        let Some(state) = self.note_editor_states.get(&user_id).map(|e| e.0.clone()) else {
            return false;
        };

        let text_opt = msg.get("text").and_then(|v| v.as_str());
        if let Some(t) = text_opt {
            let trimmed = t.trim();
            if trimmed.eq_ignore_ascii_case("/cancel") || trimmed.eq_ignore_ascii_case("batal") {
                self.note_editor_states.remove(&user_id);
                let _ = self.send_html(chat_id, "❌ Aksi dibatalkan.").await;
                self.show_notes_manager(user_id, 0, None, chat_id).await;
                return true;
            }
            // If user starts a different slash command, exit editor cleanly so command still executes
            if trimmed.starts_with('/') {
                self.note_editor_states.remove(&user_id);
                return false;
            }
        }

        match state {
            NoteEditorState::AwaitNewNoteName => {
                let Some(raw) = text_opt else {
                    let _ = self
                        .send_html(chat_id, "⚠️ Kirim 1 kata sebagai nama note (atau ketik <code>/cancel</code>).")
                        .await;
                    return true;
                };
                let key = match sanitize_note_key(raw) {
                    Ok(k) => k,
                    Err(e) => {
                        let _ = self.send_html(chat_id, &format!("⚠️ {e}\nCoba kirim nama lain atau <code>/cancel</code>.")).await;
                        return true;
                    }
                };
                self.note_editor_states.insert(
                    user_id,
                    (NoteEditorState::AwaitNoteContent { name: key.clone() }, Instant::now()),
                );
                let markup = json!({
                    "inline_keyboard": [[{"text": "❌ Batal", "callback_data": "notes_cancel_input"}]]
                });
                let _ = self
                    .send_html_with_markup(
                        chat_id,
                        &format!(
                            "📝 Kata kunci: <code>{}</code>\n\n\
                             Sekarang kirim <b>isi note</b> (teks, foto, video, GIF, dokumen, atau stiker).\n\n\
                             💡 <b>Cara tambah tombol:</b>\n\
                             • URL: <code>[Channel](buttonurl:https://t.me/SmallUbot)</code>\n\
                             • Sejajar: <code>[Kiri](buttonurl:https://a.com:same) [Kanan](buttonurl:https://b.com)</code>\n\
                             • Callback ke note lain: <code>[Menu 2](buttonurl:#menu2)</code>\n\
                             • Tombol tutup: <code>[Tutup](buttonurl:close)</code>",
                            escape_html(&key)
                        ),
                        Some(markup),
                    )
                    .await;
                true
            }

            NoteEditorState::AwaitNoteContent { name } => {
                let (media_type, file_id) = extract_bot_api_media(msg);
                let raw_text = msg
                    .get("text")
                    .or_else(|| msg.get("caption"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                if raw_text.trim().is_empty() && file_id.is_none() {
                    let _ = self
                        .send_html(chat_id, "⚠️ Kirim teks atau media (foto/video/file/stiker) untuk isi note.")
                        .await;
                    return true;
                }

                let (body, buttons) = extract_note_buttons(raw_text);
                let entry = NoteEntry {
                    content: body,
                    buttons,
                    media_type,
                    file_id,
                };

                self.note_editor_states.remove(&user_id);

                match self.db.save_rich_note(user_id, &name, &entry).await {
                    Ok(_) => {
                        let safe_name = escape_html(&name);
                        let markup = json!({
                            "inline_keyboard": [
                                [
                                    {"text": "👀 Lihat Preview", "callback_data": format!("cblihatnotes {name}")},
                                    {"text": "📨 Edit Lagi", "callback_data": format!("cbaddpesannotes {name}")}
                                ],
                                [
                                    {"text": "📋 Daftar Notes", "callback_data": "notes_set"}
                                ]
                            ]
                        });
                        let _ = self
                            .send_html_with_markup(
                                chat_id,
                                &format!(
                                    "✅ Note <code>{safe_name}</code> berhasil disimpan!\n\n\
                                     • <b>Tipe:</b> <code>{}</code>\n\
                                     • <b>Jumlah Tombol:</b> <code>{}</code>\n\
                                     • Panggil di chat: <code>.get {safe_name}</code> atau <code>.sget {safe_name}</code>",
                                    entry.type_label(),
                                    entry.buttons.len()
                                ),
                                Some(markup),
                            )
                            .await;
                    }
                    Err(e) => {
                        warn!("Failed saving rich note from Bot PM: {e}");
                        let _ = self
                            .send_html(
                                chat_id,
                                &format!("❌ Gagal menyimpan note: <code>{}</code>", escape_html(&e.to_string())),
                            )
                            .await;
                    }
                }
                true
            }

            NoteEditorState::AwaitNewPrefix => {
                let Some(raw) = text_opt else {
                    let _ = self
                        .send_html(chat_id, "⚠️ Kirim simbol prefix (contoh: <code>. - ! ^</code> atau <code>none</code>).")
                        .await;
                    return true;
                };
                let tokens: Vec<&str> = raw.split_whitespace().collect();
                let prefs = match parse_and_validate_prefixes(&tokens) {
                    Ok(p) => p,
                    Err(msg) => {
                        let _ = self.send_html(chat_id, &format!("⚠️ {msg}")).await;
                        return true;
                    }
                };
                self.note_editor_states.remove(&user_id);
                let _ = self.db.set_prefixes(user_id, &prefs).await;
                self.clients.set_prefixes_cache(user_id, prefs.clone());
                let markup = json!({
                    "inline_keyboard": [[{"text": "🔙 Kembali ke Setting", "callback_data": "setting_ubot"}]]
                });
                let _ = self
                    .send_html_with_markup(
                        chat_id,
                        &format!(
                            "✅ Prefix diperbarui: <code>{}</code>",
                            escape_html(&format_prefixes_display(&prefs))
                        ),
                        Some(markup),
                    )
                    .await;
                true
            }
        }
    }

    /// Route all Bot PM Settings, Notes Manager, Callback Note Switching, & Markdown Help callbacks.
    /// Returns `true` if handled.
    pub async fn handle_notes_and_settings_callback(
        &self,
        cb_id: &str,
        data: &str,
        actor_id: i64,
        actor_name: &str,
        actor_uname: &str,
        chat_id: i64,
        target: &EditTarget,
    ) -> bool {
        // 1. Live callback note switching (`call_notes_sample ...`) — works in ANY group/PM/inline message!
        if let Some(rest) = data.strip_prefix("call_notes_sample ") {
            self.handle_call_notes_sample(cb_id, actor_id, actor_name, actor_uname, rest, target)
                .await;
            return true;
        }

        // 2. Markdown Help formatting toggle (`mrkdwn_user` / `mrkdwn_back`)
        if let Some(rest) = data.strip_prefix("mrkdwn_user") {
            let close_cb = rest.trim();
            let close_btn = if close_cb.is_empty() {
                format!("close {actor_id}")
            } else {
                format!("close {close_cb}")
            };
            let markup = json!({
                "inline_keyboard": [
                    [{"text": "📝 Markdown & Tombol", "callback_data": format!("mrkdwn_back {close_cb}").trim().to_string()}],
                    [{"text": "Close", "callback_data": close_btn}]
                ]
            });
            self.answer_callback(cb_id, "", false).await;
            self.edit_target_html(target, USER_FORMATTING_GUIDE_HTML, Some(markup)).await;
            return true;
        }
        if let Some(rest) = data.strip_prefix("mrkdwn_back") {
            let close_cb = rest.trim();
            let close_btn = if close_cb.is_empty() {
                format!("close {actor_id}")
            } else {
                format!("close {close_cb}")
            };
            let markup = json!({
                "inline_keyboard": [
                    [{"text": "👤 User Formatting", "callback_data": format!("mrkdwn_user {close_cb}").trim().to_string()}],
                    [{"text": "Close", "callback_data": close_btn}]
                ]
            });
            self.answer_callback(cb_id, "", false).await;
            self.edit_target_html(target, MARKDOWN_GUIDE_HTML, Some(markup)).await;
            return true;
        }

        // 3. Bot PM Setting Ubot panel & sub-panels
        match data {
            "setting_ubot" => {
                self.note_editor_states.remove(&actor_id);
                self.answer_callback(cb_id, "", false).await;
                self.show_setting_ubot(actor_id, Some(target), chat_id).await;
                return true;
            }
            "prefix_set" | "prefix_set_none" | "prefix_reset_default" => {
                if data == "prefix_set_none" {
                    let prefs = vec![String::new()];
                    let _ = self.db.set_prefixes(actor_id, &prefs).await;
                    self.clients.set_prefixes_cache(actor_id, prefs);
                    self.answer_callback(cb_id, "✅ Mode Non-Prefix (None) diaktifkan!", false)
                        .await;
                } else if data == "prefix_reset_default" {
                    let prefs = vec![".".into(), "-".into(), "!".into(), "^".into()];
                    let _ = self.db.set_prefixes(actor_id, &prefs).await;
                    self.clients.set_prefixes_cache(actor_id, prefs);
                    self.answer_callback(cb_id, "✅ Prefix direset ke . - ! ^", false).await;
                } else {
                    self.answer_callback(cb_id, "", false).await;
                }
                let cur = format_prefixes_display(&self.clients.get_prefixes(actor_id));
                let html = format!(
                    "⌨️ <b>Setting Prefix</b>\n\n\
                     • <b>Prefix Aktif:</b> <code>{}</code>\n\n\
                     Tekan <b>✏️ Ubah Prefix</b> untuk mengganti simbol prefix (atau ketik <code>none</code> untuk tanpa prefix).\n\
                     Atau lewat userbot: <code>.setprefix none</code> / <code>setprefix . - ! ^</code>.",
                    escape_html(&cur)
                );
                let markup = json!({
                    "inline_keyboard": [
                        [{"text": "✏️ Ubah Prefix", "callback_data": "prefix_edit"}],
                        [
                            {"text": "🚫 Non-Prefix (None)", "callback_data": "prefix_set_none"},
                            {"text": "🔄 Reset (. - ! ^)", "callback_data": "prefix_reset_default"}
                        ],
                        [{"text": "🔙 Kembali", "callback_data": "setting_ubot"}]
                    ]
                });
                self.edit_target_html(target, &html, Some(markup)).await;
                return true;
            }
            "prefix_edit" => {
                self.note_editor_states
                    .insert(actor_id, (NoteEditorState::AwaitNewPrefix, Instant::now()));
                let markup = json!({
                    "inline_keyboard": [[{"text": "❌ Batal", "callback_data": "setting_ubot"}]]
                });
                self.answer_callback(cb_id, "", false).await;
                self.edit_target_html(
                    target,
                    "⌨️ <b>Ubah Prefix</b>\n\nKirim simbol prefix baru dipisahkan spasi (maks 5, contoh: <code>. - ! ^</code>) atau kirim <code>none</code> untuk tanpa prefix.\nKetik <code>/cancel</code> untuk batal.",
                    Some(markup),
                )
                .await;
                return true;
            }
            "pmpermit_set" | "pmpermit_toggle_pm" => {
                if data == "pmpermit_toggle_pm" {
                    let next = !self.clients.hot_cache().is_pmpermit_enabled(actor_id);
                    self.clients.hot_cache().set_pmpermit_enabled(actor_id, next);
                    let _ = self.db.set_pmpermit_enabled(actor_id, next).await;
                    self.answer_callback(
                        cb_id,
                        if next { "🛡️ PM Permit diaktifkan!" } else { "🛡️ PM Permit dimatikan!" },
                        false,
                    )
                    .await;
                } else {
                    self.answer_callback(cb_id, "", false).await;
                }
                let on = self.clients.hot_cache().is_pmpermit_enabled(actor_id);
                let html = format!(
                    "🛡️ <b>Setting PM Permit</b>\n\n\
                     • <b>Status:</b> <code>{}</code>\n\
                     • User yang mengirim PM tanpa izin akan diberi peringatan hingga 5x lalu otomatis diblokir.\n\
                     • Gunakan <code>.ok</code> / <code>.no</code> di chat PM untuk approve/disapprove.",
                    if on { "AKTIF ✅" } else { "NONAKTIF ❌" }
                );
                let markup = json!({
                    "inline_keyboard": [
                        [{"text": if on { "❌ Matikan PM Permit" } else { "✅ Aktifkan PM Permit" }, "callback_data": "pmpermit_toggle_pm"}],
                        [{"text": "🔙 Kembali", "callback_data": "setting_ubot"}]
                    ]
                });
                self.edit_target_html(target, &html, Some(markup)).await;
                return true;
            }
            "logger_set" | "logger_toggle_logs" | "logger_toggle_spy" => {
                if data == "logger_toggle_logs" {
                    let (cur, _) = self.clients.hot_cache().logs_and_spy_flags(actor_id);
                    let next = !cur;
                    self.clients.hot_cache().set_logs_enabled(actor_id, next);
                    let _ = self.db.set_user_logs(actor_id, if next { "on" } else { "off" }).await;
                    self.answer_callback(cb_id, "✅ Logs Mention diperbarui!", false).await;
                } else if data == "logger_toggle_spy" {
                    let (_, cur) = self.clients.hot_cache().logs_and_spy_flags(actor_id);
                    let next = !cur;
                    self.clients.hot_cache().set_spy_enabled(actor_id, next);
                    let _ = self.db.set_spy_mode(actor_id, if next { "on" } else { "off" }).await;
                    self.answer_callback(cb_id, "✅ LogDel Spy diperbarui!", false).await;
                } else {
                    self.answer_callback(cb_id, "", false).await;
                }
                let (logs, spy) = self.clients.hot_cache().logs_and_spy_flags(actor_id);
                let html = format!(
                    "🔔 <b>Setting Logger</b>\n\n\
                     • <b>Tag/Mention Logs:</b> <code>{}</code>\n\
                     • <b>LogDel / TTL Spy:</b> <code>{}</code>\n\n\
                     Gunakan <code>.setlogs &lt;group_id&gt;</code> untuk menentukan grup tujuan log.",
                    if logs { "ON ✅" } else { "OFF ❌" },
                    if spy { "ON ✅" } else { "OFF ❌" }
                );
                let markup = json!({
                    "inline_keyboard": [
                        [{"text": format!("🔔 Logs Mention: {}", if logs { "ON ✅" } else { "OFF ❌" }), "callback_data": "logger_toggle_logs"}],
                        [{"text": format!("🕵️ LogDel Spy: {}", if spy { "ON ✅" } else { "OFF ❌" }), "callback_data": "logger_toggle_spy"}],
                        [{"text": "🔙 Kembali", "callback_data": "setting_ubot"}]
                    ]
                });
                self.edit_target_html(target, &html, Some(markup)).await;
                return true;
            }
            "filter_set" => {
                let filters = self.db.get_all_text_filters(actor_id).await.unwrap_or_default();
                let list = if filters.is_empty() {
                    "<i>Belum ada filter aktif.</i>".to_string()
                } else {
                    let mut keys: Vec<&String> = filters.keys().collect();
                    keys.sort();
                    keys.into_iter()
                        .take(20)
                        .map(|k| format!("• <code>{}</code>", escape_html(k)))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let html = format!(
                    "🎯 <b>Setting Filter</b> (Total: <code>{}</code>)\n\n\
                     {list}\n\n\
                     Kelola via userbot:\n\
                     • <code>.filter &lt;kata&gt; &lt;balasan&gt;</code> — Tambah\n\
                     • <code>.stop &lt;kata&gt;</code> — Hapus",
                    filters.len()
                );
                let markup = json!({
                    "inline_keyboard": [[{"text": "🔙 Kembali", "callback_data": "setting_ubot"}]]
                });
                self.answer_callback(cb_id, "", false).await;
                self.edit_target_html(target, &html, Some(markup)).await;
                return true;
            }
            "notes_set" | "notes_cancel_input" => {
                self.note_editor_states.remove(&actor_id);
                self.answer_callback(cb_id, "", false).await;
                self.show_notes_manager(actor_id, 0, Some(target), chat_id).await;
                return true;
            }
            "notes_guide" => {
                let markup = json!({
                    "inline_keyboard": [[{"text": "🔙 Kembali ke Notes", "callback_data": "notes_set"}]]
                });
                self.answer_callback(cb_id, "", false).await;
                self.edit_target_html(
                    target,
                    &format!("{MARKDOWN_GUIDE_HTML}\n\n{USER_FORMATTING_GUIDE_HTML}"),
                    Some(markup),
                )
                .await;
                return true;
            }
            "cb_tambah_notes" => {
                self.note_editor_states
                    .insert(actor_id, (NoteEditorState::AwaitNewNoteName, Instant::now()));
                let markup = json!({
                    "inline_keyboard": [[{"text": "❌ Batal", "callback_data": "notes_cancel_input"}]]
                });
                self.answer_callback(cb_id, "", false).await;
                self.edit_target_html(
                    target,
                    "➕ <b>Tambah Note Baru</b>\n\n\
                     Kirim <b>1 kata</b> sebagai kata kunci note (contoh: <code>pricelist</code> atau <code>menu</code>).\n\
                     <i>Ketik <code>/cancel</code> atau tekan Batal untuk membatalkan.</i>",
                    Some(markup),
                )
                .await;
                return true;
            }
            "deleteall_katakuci_notes" => {
                let markup = json!({
                    "inline_keyboard": [
                        [
                            {"text": "✅ Ya, Hapus Semua", "callback_data": "deleteall_notes_confirm"},
                            {"text": "❌ Batal", "callback_data": "notes_set"}
                        ]
                    ]
                });
                self.answer_callback(cb_id, "", false).await;
                self.edit_target_html(
                    target,
                    "⚠️ <b>Konfirmasi Hapus Semua Notes</b>\n\nApakah Anda yakin ingin menghapus <b>seluruh</b> note Anda?",
                    Some(markup),
                )
                .await;
                return true;
            }
            "deleteall_notes_confirm" => {
                let _ = self.db.delete_all_notes(actor_id).await;
                self.answer_callback(cb_id, "🗑️ Semua note telah dihapus!", false).await;
                self.show_notes_manager(actor_id, 0, Some(target), chat_id).await;
                return true;
            }
            _ => {}
        }

        if let Some(page_str) = data.strip_prefix("cb_notes_page ") {
            let page = page_str.trim().parse::<usize>().unwrap_or(0);
            self.answer_callback(cb_id, "", false).await;
            self.show_notes_manager(actor_id, page, Some(target), chat_id).await;
            return true;
        }
        if let Some(key) = data.strip_prefix("aturkatakuncinotes ") {
            self.answer_callback(cb_id, "", false).await;
            self.show_note_detail(actor_id, key.trim(), target).await;
            return true;
        }
        if let Some(key) = data.strip_prefix("cbaddpesannotes ") {
            let clean_key = key.trim().to_string();
            self.note_editor_states.insert(
                actor_id,
                (NoteEditorState::AwaitNoteContent { name: clean_key.clone() }, Instant::now()),
            );
            let markup = json!({
                "inline_keyboard": [[{"text": "❌ Batal", "callback_data": "notes_cancel_input"}]]
            });
            self.answer_callback(cb_id, "", false).await;
            self.edit_target_html(
                target,
                &format!(
                    "📨 <b>Edit Note:</b> <code>{}</code>\n\n\
                     Kirim isi baru (teks, foto, video, GIF, dokumen, atau stiker).\n\n\
                     💡 <b>Contoh tombol:</b>\n\
                     <code>[Order](buttonurl:https://t.me/SmallUbot:same) [Menu 2](buttonurl:#menu2)</code>\n\
                     <code>[Tutup](buttonurl:close)</code>",
                    escape_html(&clean_key)
                ),
                Some(markup),
            )
            .await;
            return true;
        }
        if let Some(key) = data.strip_prefix("cblihatnotes ") {
            self.answer_callback(cb_id, "👀 Mengirim preview note...", false).await;
            if chat_id != 0 {
                self.send_note_preview_in_pm(chat_id, actor_id, actor_name, actor_uname, key.trim())
                    .await;
            }
            return true;
        }
        if let Some(key) = data.strip_prefix("cbrmpesannotesyesno ") {
            let k = key.trim();
            let markup = json!({
                "inline_keyboard": [
                    [
                        {"text": "✅ Ya, Hapus", "callback_data": format!("cbrmpesannotes {k}")},
                        {"text": "❌ Batal", "callback_data": format!("aturkatakuncinotes {k}")}
                    ]
                ]
            });
            self.answer_callback(cb_id, "", false).await;
            self.edit_target_html(
                target,
                &format!("⚠️ Yakin ingin menghapus note <code>{}</code>?", escape_html(k)),
                Some(markup),
            )
            .await;
            return true;
        }
        if let Some(key) = data.strip_prefix("cbrmpesannotes ") {
            let _ = self.db.delete_note(actor_id, key.trim()).await;
            self.answer_callback(cb_id, "🗑️ Note dihapus!", false).await;
            self.show_notes_manager(actor_id, 0, Some(target), chat_id).await;
            return true;
        }

        false
    }

    async fn send_html_with_markup_checked(
        &self,
        chat_id: i64,
        html: &str,
        reply_markup: Option<Value>,
    ) -> anyhow::Result<()> {
        let mut payload = json!({
            "chat_id": chat_id,
            "text": html,
            "parse_mode": "HTML",
            "disable_web_page_preview": true
        });
        if let Some(rm) = reply_markup {
            payload["reply_markup"] = rm;
        }
        let resp = self
            .http
            .post(self.api_url("sendMessage"))
            .json(&payload)
            .send()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("sendMessage failed: {}", resp.status());
        }
        Ok(())
    }

    async fn edit_target_html_checked(
        &self,
        target: &EditTarget,
        html: &str,
        markup: Option<Value>,
    ) -> anyhow::Result<()> {
        let mut payload = match target {
            EditTarget::Chat { chat_id, message_id } => json!({
                "chat_id": chat_id,
                "message_id": message_id,
                "text": html,
                "parse_mode": "HTML",
                "disable_web_page_preview": true
            }),
            EditTarget::Inline(inline_id) => json!({
                "inline_message_id": inline_id,
                "text": html,
                "parse_mode": "HTML",
                "disable_web_page_preview": true
            }),
        };
        if let Some(rm) = markup {
            payload["reply_markup"] = rm;
        }
        let resp = self
            .http
            .post(self.api_url("editMessageText"))
            .json(&payload)
            .send()
            .await?;
        if !resp.status().is_success() {
            anyhow::bail!("editMessageText failed: {}", resp.status());
        }
        Ok(())
    }
}

/// Extract `(media_type, file_id)` from a Bot API `message` JSON object.
fn extract_bot_api_media(msg: &Value) -> (Option<String>, Option<String>) {
    if let Some(photos) = msg.get("photo").and_then(|v| v.as_array()) {
        if let Some(fid) = photos.last().and_then(|p| p.get("file_id")).and_then(|v| v.as_str()) {
            return (Some("photo".to_string()), Some(fid.to_string()));
        }
    }
    if let Some(fid) = msg.pointer("/video/file_id").and_then(|v| v.as_str()) {
        return (Some("video".to_string()), Some(fid.to_string()));
    }
    if let Some(fid) = msg.pointer("/animation/file_id").and_then(|v| v.as_str()) {
        return (Some("animation".to_string()), Some(fid.to_string()));
    }
    if let Some(fid) = msg.pointer("/document/file_id").and_then(|v| v.as_str()) {
        return (Some("document".to_string()), Some(fid.to_string()));
    }
    if let Some(fid) = msg.pointer("/sticker/file_id").and_then(|v| v.as_str()) {
        return (Some("sticker".to_string()), Some(fid.to_string()));
    }
    (None, None)
}
