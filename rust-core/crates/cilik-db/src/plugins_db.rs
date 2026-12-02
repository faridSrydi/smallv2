use crate::AppDatabase;
use anyhow::Result;
use bson::{doc, Document};
use chrono::Utc;
use mongodb::Collection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AfkState {
    pub since_ts: i64,
    pub reason: String,
}

impl AppDatabase {
    // ==================== AFK (`ubot.afk`) ====================

    pub async fn set_afk(&self, user_id: i64, reason: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("afk");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$set": { "afk": true, "time": Utc::now().timestamp(), "reason": reason } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn clear_afk(&self, user_id: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("afk");
        coll.delete_one(doc! { "user_id": user_id, "afk": true })
            .await?;
        Ok(())
    }

    pub async fn get_afk(&self, user_id: i64) -> Result<Option<AfkState>> {
        let coll: Collection<Document> = self.db_ubot().collection("afk");
        let Some(d) = coll.find_one(doc! { "user_id": user_id, "afk": true }).await? else {
            return Ok(None);
        };
        let since_ts = d
            .get_i64("time")
            .or_else(|_| d.get_f64("time").map(|f| f as i64))
            .or_else(|_| d.get_i32("time").map(|i| i as i64))
            .unwrap_or_else(|_| Utc::now().timestamp());
        let reason = d.get_str("reason").unwrap_or("").to_string();
        Ok(Some(AfkState { since_ts, reason }))
    }

    // ==================== GCAST BLACKLIST (`ubot.blgcast`) ====================

    pub async fn add_gcast_blacklist(&self, user_id: i64, chat_id: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("blgcast");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$addToSet": { "gbl": chat_id } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn remove_gcast_blacklist(&self, user_id: i64, chat_id: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("blgcast");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$pull": { "gbl": chat_id } },
        )
        .await?;
        Ok(())
    }

    // ==================== SUDO USERS (`ubot.vars`) ====================

    pub async fn add_sudo_user(&self, owner_uid: i64, sudo_uid: i64) -> Result<()> {
        let mut list = self.get_sudo_users(owner_uid).await.unwrap_or_default();
        if !list.contains(&sudo_uid) {
            list.push(sudo_uid);
        }
        let joined = list
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let coll: Collection<Document> = self.db_ubot().collection("vars");
        coll.update_one(
            doc! { "_id": owner_uid },
            doc! { "$set": { "vars.SUDO_USERS": joined } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn remove_sudo_user(&self, owner_uid: i64, sudo_uid: i64) -> Result<()> {
        let mut list = self.get_sudo_users(owner_uid).await.unwrap_or_default();
        list.retain(|&id| id != sudo_uid);
        let joined = list
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let coll: Collection<Document> = self.db_ubot().collection("vars");
        coll.update_one(
            doc! { "_id": owner_uid },
            doc! { "$set": { "vars.SUDO_USERS": joined } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    // ==================== PM PERMIT (`ubot.pmpermit`, `ubot.approv`) ====================

    pub async fn is_pmpermit_enabled(&self, user_id: i64) -> Result<bool> {
        let coll: Collection<Document> = self.db_ubot().collection("pmpermit");
        let found = coll.find_one(doc! { "user_id": user_id }).await?;
        Ok(found
            .and_then(|d| d.get_bool("pmpermit").ok())
            .unwrap_or(false))
    }

    pub async fn set_pmpermit_enabled(&self, user_id: i64, enabled: bool) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("pmpermit");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$set": { "pmpermit": enabled } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn is_pm_approved(&self, owner_uid: i64, peer_uid: i64) -> Result<bool> {
        let coll: Collection<Document> = self.db_ubot().collection("approv");
        let found = coll.find_one(doc! { "user_id": owner_uid }).await?;
        let Some(d) = found else {
            return Ok(false);
        };
        let Ok(arr) = d.get_array("approved") else {
            return Ok(false);
        };
        Ok(arr.iter().any(|v| v.as_i64() == Some(peer_uid)))
    }

    pub async fn approve_pm_user(&self, owner_uid: i64, peer_uid: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("approv");
        coll.update_one(
            doc! { "user_id": owner_uid },
            doc! { "$addToSet": { "approved": peer_uid } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn disapprove_pm_user(&self, owner_uid: i64, peer_uid: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("approv");
        coll.update_one(
            doc! { "user_id": owner_uid },
            doc! { "$pull": { "approved": peer_uid } },
        )
        .await?;
        Ok(())
    }

    // ==================== NOTES (`bot.notestextsample`) ====================

    pub async fn save_text_note(&self, user_id: i64, name: &str, text: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_bot().collection("notestextsample");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$set": { format!("notes.{name}"): text } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn get_text_note(&self, user_id: i64, name: &str) -> Result<Option<String>> {
        let coll: Collection<Document> = self.db_bot().collection("notestextsample");
        let Some(d) = coll.find_one(doc! { "user_id": user_id }).await? else {
            return Ok(None);
        };
        let Ok(notes) = d.get_document("notes") else {
            return Ok(None);
        };
        if let Ok(s) = notes.get_str(name) {
            return Ok(Some(s.to_string()));
        }
        Ok(None)
    }

    pub async fn list_notes(&self, user_id: i64) -> Result<Vec<String>> {
        let coll: Collection<Document> = self.db_bot().collection("notestextsample");
        let Some(d) = coll.find_one(doc! { "user_id": user_id }).await? else {
            return Ok(vec![]);
        };
        let Ok(notes) = d.get_document("notes") else {
            return Ok(vec![]);
        };
        Ok(notes.keys().cloned().collect())
    }

    pub async fn delete_note(&self, user_id: i64, name: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_bot().collection("notestextsample");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$unset": { format!("notes.{name}"): "" } },
        )
        .await?;
        Ok(())
    }

    // ==================== FILTERS (`bot.filtertextsample`) ====================

    pub async fn save_text_filter(&self, user_id: i64, trigger: &str, reply: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_bot().collection("filtertextsample");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$set": { format!("filter.{trigger}"): reply } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn get_all_text_filters(&self, user_id: i64) -> Result<HashMap<String, String>> {
        let coll: Collection<Document> = self.db_bot().collection("filtertextsample");
        let Some(d) = coll.find_one(doc! { "user_id": user_id }).await? else {
            return Ok(HashMap::new());
        };
        let Ok(map) = d.get_document("filter") else {
            return Ok(HashMap::new());
        };
        let mut out = HashMap::new();
        for (k, v) in map {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
        Ok(out)
    }

    pub async fn delete_filter(&self, user_id: i64, trigger: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_bot().collection("filtertextsample");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$unset": { format!("filter.{trigger}"): "" } },
        )
        .await?;
        Ok(())
    }

    // ==================== AUTOREACT (`utils.autoreact`) ====================

    pub async fn add_autoreact(&self, user_id: i64, target: &str, emojis: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_utils().collection("autoreact");
        let filter = if let Ok(id) = target.parse::<i64>() {
            doc! { "user_id": user_id, "target": id }
        } else {
            doc! { "user_id": user_id, "target": target.to_ascii_lowercase() }
        };
        coll.update_one(filter, doc! { "$set": { "emojis": emojis } })
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn remove_autoreact(&self, user_id: i64, target: &str) -> Result<bool> {
        let coll: Collection<Document> = self.db_utils().collection("autoreact");
        let filter = if let Ok(id) = target.parse::<i64>() {
            doc! { "user_id": user_id, "target": id }
        } else {
            doc! { "user_id": user_id, "target": target.to_ascii_lowercase() }
        };
        let res = coll.delete_one(filter).await?;
        Ok(res.deleted_count > 0)
    }

    pub async fn get_all_autoreacts(&self, user_id: i64) -> Result<HashMap<String, String>> {
        use futures::TryStreamExt;
        let coll: Collection<Document> = self.db_utils().collection("autoreact");
        let mut cursor = coll.find(doc! { "user_id": user_id }).await?;
        let mut out = HashMap::new();
        while let Some(d) = cursor.try_next().await? {
            let emojis = d.get_str("emojis").unwrap_or("👍").to_string();
            let target_key = if let Ok(s) = d.get_str("target") {
                s.to_ascii_lowercase()
            } else if let Ok(i) = d.get_i64("target") {
                i.to_string()
            } else if let Ok(i) = d.get_i32("target") {
                i.to_string()
            } else {
                continue;
            };
            out.insert(target_key, emojis);
        }
        Ok(out)
    }

    // ==================== CUSTOM ANIMATIONS (`utils.animasi_collection`) ====================

    pub async fn add_animation(&self, user_id: i64, name: &str, steps: &[String]) -> Result<()> {
        let coll: Collection<Document> = self.db_utils().collection("animasi_collection");
        let steps_bson: Vec<bson::Bson> = steps.iter().cloned().map(bson::Bson::String).collect();
        coll.update_one(
            doc! { "user_id": user_id, "name": name },
            doc! { "$set": { "steps": steps_bson } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn delete_animation(&self, user_id: i64, name: &str) -> Result<bool> {
        let coll: Collection<Document> = self.db_utils().collection("animasi_collection");
        let res = coll
            .delete_one(doc! { "user_id": user_id, "name": name })
            .await?;
        Ok(res.deleted_count > 0)
    }

    pub async fn get_animation(&self, user_id: i64, name: &str) -> Result<Option<Vec<String>>> {
        let coll: Collection<Document> = self.db_utils().collection("animasi_collection");
        let Some(d) = coll
            .find_one(doc! { "user_id": user_id, "name": name })
            .await?
        else {
            return Ok(None);
        };
        let Ok(arr) = d.get_array("steps") else {
            return Ok(None);
        };
        let steps: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        Ok(Some(steps))
    }

    pub async fn get_all_animations(&self, user_id: i64) -> Result<Vec<String>> {
        use futures::TryStreamExt;
        let coll: Collection<Document> = self.db_utils().collection("animasi_collection");
        let mut cursor = coll.find(doc! { "user_id": user_id }).await?;
        let mut names = Vec::new();
        while let Some(d) = cursor.try_next().await? {
            if let Ok(name) = d.get_str("name") {
                names.push(name.to_string());
            }
        }
        Ok(names)
    }

    // ==================== LOGGER & LOGDEL (`ubot.logger`, `ubot.logchat`, `ubot.spy`) ====================

    pub async fn set_user_logs(&self, user_id: i64, state: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("logger");
        coll.update_one(doc! { "_id": user_id }, doc! { "$set": { "log": state } })
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_user_logs(&self, user_id: i64) -> Result<String> {
        let coll: Collection<Document> = self.db_ubot().collection("logger");
        let found = coll.find_one(doc! { "_id": user_id }).await?;
        Ok(found
            .and_then(|d| d.get_str("log").ok().map(|s| s.to_string()))
            .unwrap_or_else(|| "off".to_string()))
    }

    pub async fn set_chat_logs(&self, user_id: i64, chat_id: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("logchat");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$set": { "log": chat_id } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn get_chat_logs(&self, user_id: i64) -> Result<Option<i64>> {
        let coll: Collection<Document> = self.db_ubot().collection("logchat");
        let Some(d) = coll.find_one(doc! { "user_id": user_id }).await? else {
            return Ok(None);
        };
        if let Ok(i) = d.get_i64("log") {
            return Ok(Some(i));
        }
        if let Ok(i) = d.get_i32("log") {
            return Ok(Some(i as i64));
        }
        if let Ok(s) = d.get_str("log") {
            return Ok(s.parse::<i64>().ok());
        }
        Ok(None)
    }

    pub async fn set_spy_mode(&self, user_id: i64, state: &str) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("spy");
        coll.update_one(doc! { "_id": user_id }, doc! { "$set": { "spy": state } })
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_spy_mode(&self, user_id: i64) -> Result<String> {
        let coll: Collection<Document> = self.db_ubot().collection("spy");
        let found = coll.find_one(doc! { "_id": user_id }).await?;
        Ok(found
            .and_then(|d| d.get_str("spy").ok().map(|s| s.to_string()))
            .unwrap_or_else(|| "off".to_string()))
    }

    // ==================== AUTO-POST CHANNELS (`ubot.post`) ====================

    pub async fn add_post_chat(&self, user_id: i64, chat_id: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("post");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$addToSet": { "post": chat_id } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn remove_post_chat(&self, user_id: i64, chat_id: i64) -> Result<()> {
        let coll: Collection<Document> = self.db_ubot().collection("post");
        coll.update_one(
            doc! { "user_id": user_id },
            doc! { "$pull": { "post": chat_id } },
        )
        .await?;
        Ok(())
    }

    pub async fn get_post_chats(&self, user_id: i64) -> Result<Vec<i64>> {
        let coll: Collection<Document> = self.db_ubot().collection("post");
        let Some(d) = coll.find_one(doc! { "user_id": user_id }).await? else {
            return Ok(vec![]);
        };
        let Ok(arr) = d.get_array("post") else {
            return Ok(vec![]);
        };
        Ok(arr
            .iter()
            .filter_map(|v| v.as_i64().or_else(|| v.as_i32().map(|i| i as i64)))
            .collect())
    }

    // ==================== SECRET MESSAGE (`bot.secretbutton`) ====================

    pub async fn save_secret_message(
        &self,
        sender_id: i64,
        recipient_key: &str,
        text: &str,
    ) -> Result<()> {
        let coll: Collection<Document> = self.db_bot().collection("secretbutton");
        coll.update_one(
            doc! { "user_id": sender_id },
            doc! { "$set": { format!("secretbutton.{recipient_key}"): text } },
        )
        .upsert(true)
        .await?;
        Ok(())
    }

    pub async fn get_secret_message(
        &self,
        sender_id: i64,
        recipient_key: &str,
    ) -> Result<Option<String>> {
        let coll: Collection<Document> = self.db_bot().collection("secretbutton");
        let Some(d) = coll.find_one(doc! { "user_id": sender_id }).await? else {
            return Ok(None);
        };
        let Ok(map) = d.get_document("secretbutton") else {
            return Ok(None);
        };
        Ok(map.get_str(recipient_key).ok().map(|s| s.to_string()))
    }
}
