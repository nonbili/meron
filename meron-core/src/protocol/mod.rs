pub(crate) use crate::imap::{self, Creds, MessageHeader};
pub(crate) use crate::rss;
pub(crate) use crate::secrets::Secrets;
pub(crate) use crate::smtp::AttachmentInput;
pub(crate) use crate::store::{self, AccountMeta};
pub(crate) use crate::thread_list;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub(crate) use std::path::{Component, Path};
pub(crate) use std::sync::Mutex;
pub(crate) use std::time::{SystemTime, UNIX_EPOCH};

mod accounts;
mod backup;
mod calendar;
mod feeds;
mod helpers;
mod mail;
mod mail_check;
mod media;
mod oauth;
mod prefs;
mod scheduled;
mod services;
mod tasks;

pub(crate) use accounts::*;
pub use accounts::{DiscoveredMailSettings, autodiscover_account};
pub(crate) use backup::*;
pub(crate) use calendar::*;
pub(crate) use feeds::*;
pub(crate) use helpers::*;
pub use mail::messages_still_unread;
pub(crate) use mail::*;
pub use media::StorageUsage;
pub(crate) use media::*;
pub(crate) use oauth::*;
pub(crate) use prefs::*;
pub(crate) use services::*;
pub(crate) use tasks::*;

#[cfg(test)]
mod tests;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Version of the Meron core request/response/event protocol.
///
/// Bump this on any breaking change to request, response, or event shapes. The
/// desktop Go bridge checks it on the `ready` event, and mobile hosts should
/// assert it during core startup before issuing commands.
pub const PROTOCOL_VERSION: u32 = 1;
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

pub fn ready_event() -> Value {
    json!({ "version": VERSION, "protocol": PROTOCOL_VERSION })
}

pub fn ping_response() -> Value {
    json!({ "pong": true, "version": VERSION, "protocol": PROTOCOL_VERSION })
}

pub fn dispatch_protocol_request(req: &Request) -> Result<Value, String> {
    match req.method.as_str() {
        "ping" => Ok(ping_response()),
        "app.constants" => Ok(crate::app::constants().clone()),
        "account.list" => Ok(json!({ "accounts": [] })),
        "account.autodiscover" => autodiscover_account(&req.params),
        "oauth.authorizeUrl" => mobile_oauth_authorize_url(&req.params),
        "oauth.configure" => configure_mobile_oauth(&req.params),
        "oauth.exchangeCode" => exchange_mobile_service_code(&req.params),
        "account.addOAuth" => Ok(json!({ "account": Value::Null })),
        "account.exchangeOAuthCode" => Ok(json!({ "account": Value::Null })),
        "account.updateOAuthToken" => Ok(json!({ "ok": true, "account": Value::Null })),
        "account.addRss" | "account.addRSS" => Ok(json!({ "account": Value::Null })),
        "account.remove" => Ok(json!({ "ok": true })),
        "account.setName" => Ok(json!({ "ok": true })),
        "account.setSenderName" => Ok(json!({ "ok": true })),
        "account.setAvatar" => Ok(json!({ "ok": true })),
        "account.writeAvatarFile" => Ok(json!({ "url": "" })),
        "account.setChatWallpaper" => Ok(json!({ "ok": true })),
        "account.setColor" => Ok(json!({ "ok": true })),
        "account.writeChatWallpaperFile" => Ok(json!({ "url": "" })),
        "account.setImages" => Ok(json!({ "ok": true })),
        "account.setConversationHtml" => Ok(json!({ "ok": true })),
        "account.setUnified" => Ok(json!({ "ok": true })),
        "account.setMuted" => Ok(json!({ "ok": true })),
        "account.setPaused" => Ok(json!({ "ok": true })),
        "account.setSaveSentCopy" => Ok(json!({ "ok": true })),
        "account.setInviteCalendar" => Ok(json!({ "ok": true })),
        "account.setComposeDefaults" => Ok(json!({ "ok": true })),
        "account.setRSSSyncInterval" => Ok(json!({ "ok": true })),
        "account.setRSSRetention" => Ok(json!({ "ok": true, "removed": 0 })),
        "account.setAliases" => Ok(json!({ "ok": true })),
        "account.setProxy" => Ok(json!({ "ok": true })),
        "app.prefsGet" => Ok(json!({ "prefs": {} })),
        "app.prefsSet" => Ok(json!({ "ok": true })),
        "app.proxyGet" => Ok(json!({ "proxy": Value::Null })),
        "app.proxySet" => Ok(json!({ "ok": true })),
        "account.reorder" => Ok(json!({ "ok": true })),
        "contacts.suggest" | "mail.suggestContacts" => Ok(json!({ "contacts": [] })),
        "contacts.threads" | "mail.contactThreads" => {
            Ok(json!({ "threads": [], "next_cursor": null }))
        }
        "feed.settings" => Ok(json!(rss::FeedSettings::default())),
        "feed.add" | "rss.addFeed" => Ok(json!({ "ok": true })),
        "feed.remove" | "rss.removeFeed" => Ok(json!({ "ok": true })),
        "feed.move" | "rss.moveFeed" => Ok(json!({ "ok": true, "moved": 0 })),
        "feed.rename" | "rss.renameFeed" => Ok(json!({ "ok": true, "title": "" })),
        "feed.setFolder" | "rss.setFeedFolder" => Ok(json!({ "ok": true, "folder": "" })),
        "backup.export" => Ok(json!(crate::backup::BackupExport::document(String::new()))),
        "backup.import" => Ok(json!(crate::backup::ImportSummary::default())),
        "rss.exportOpml" => Ok(json!({ "opml": "" })),
        "rss.importOpml" => Ok(json!({ "imported": 0 })),
        "mail.folderList" => Ok(json!({ "folders": [] })),
        "mail.folderCreate" => Ok(json!({ "folders": [] })),
        "mail.folderDelete" => Ok(json!({ "ok": true, "deleted": 0, "folders": [] })),
        "mail.folderRename" => Ok(json!({ "ok": true, "renamed": [], "folders": [] })),
        "mail.folderSetNotify" => Ok(json!({ "folders": [] })),
        "mail.threadList" => Ok(json!({ "threads": [] })),
        "mail.threadRead" => Ok(json!({ "messages": [] })),
        "mail.people" => Ok(json!({ "people": [], "unread": 0, "more": false })),
        "mail.personMessages" => Ok(json!({ "messages": [], "accounts": [], "next_cursor": null })),
        "mail.markPeopleRead" => Ok(json!({ "ok": true, "updated": 0, "failures": [] })),
        "mail.movePerson" => Ok(json!({ "ok": true, "moved": 0, "moves": [], "failures": [] })),
        "mail.attachmentRead" | "mail.readAttachment" => Ok(json!({ "data": "" })),
        "storage.usage" => Ok(json!(StorageUsage::default())),
        "storage.clearCache" => Ok(json!(StorageUsage::default())),
        "mail.starredItems" => Ok(json!(crate::mail_model::StarredPage::default())),
        "mail.allocateIdentity" => Ok(json!({ "message_id": "" })),
        "mail.send" => Ok(json!({ "ok": true })),
        "mail.react" => Ok(json!({ "ok": true })),
        "invite.respond" => Ok(json!({ "ok": true })),
        "mail.saveDraft" => Ok(json!({ "ok": true })),
        "mail.discardDraft" => Ok(json!({ "ok": true, "deleted": 0, "permanent": true })),
        "mail.archive" => Ok(json!({ "ok": true, "moved": 0 })),
        "mail.delete" => Ok(json!({ "ok": true, "deleted": 0 })),
        "mail.move" => Ok(json!({ "ok": true, "moved": 0 })),
        "mail.copy" => Ok(json!({ "ok": true, "copied": 0 })),
        "mail.markRead" => Ok(json!({ "ok": true })),
        "mail.markAllRead" => Ok(json!({ "ok": true })),
        "mail.emptyFolder" => Ok(json!({ "ok": true, "deleted": 0, "expunged": 0 })),
        "mail.markStarred" => Ok(json!({ "ok": true })),
        "mail.setTags" => Ok(json!({ "ok": true })),
        "mail.setMuted" => Ok(json!({ "ok": true })),
        "mail.tagList" => Ok(json!({ "tags": [] })),
        "mail.replaceTag" => Ok(json!({ "ok": true, "rules": [], "queries": [] })),
        "mail.rules" | "mail.setRules" => Ok(json!(store::RuleList::default())),
        "mail.parseRule" => {
            let source = req_str(&req.params, "source")?;
            let rule = store::parse_rule_source(&source).map_err(|err| err.to_string())?;
            Ok(json!(store::RuleList::new(vec![rule])))
        }
        "mail.ruleSource" => {
            let rule = serde_json::from_value(req.params.get("rule").cloned().unwrap_or_default())
                .map_err(|err| err.to_string())?;
            let source = store::rule_source(&rule).map_err(|err| err.to_string())?;
            Ok(json!(store::RuleSource { source }))
        }
        "mail.ruleMatches" | "mail.runRule" => Ok(json!(store::RuleCount::default())),
        "mail.ruleStatus" => Ok(json!(store::RuleStatus::default())),
        "mail.stopRule" => Ok(json!({ "ok": true })),
        "rss.thread" => Ok(json!({ "messages": [] })),
        "rss.markRead" => Ok(json!({ "ok": true })),
        "rss.markStarred" => Ok(json!({ "ok": true })),
        method => match stub_mobile_tasks(method)
            .or_else(|| stub_mobile_calendar(method))
            .or_else(|| stub_mobile_services(method))
        {
            Some(value) => Ok(value),
            None => Err(format!("unknown method: {method}")),
        },
    }
}

pub fn dispatch_mobile_protocol_request(req: &Request, data_dir: &str) -> Result<Value, String> {
    if let Some(result) = dispatch_mobile_services(data_dir, &req.method, &req.params) {
        return result;
    }
    if req.method.starts_with("pgp.") {
        let engine = crate::ffi::engine_for(data_dir)?;
        return crate::openpgp::commands::dispatch(&engine, &req.method, &req.params)
            .map_err(|err| format!("{err:#}"));
    }
    match req.method.as_str() {
        "reminders.list" | "reminders.claim" | "reminders.skipPast" | "reminders.acknowledge" => {
            with_mobile_db(data_dir, |conn| {
                crate::reminders::dispatch(&conn, &req.method, &req.params)
                    .map_err(|err| format!("{err:#}"))
            })
        }
        "search.parse" | "search.build" => {
            crate::search_query::handle_request(&req.method, &req.params)
                .ok_or_else(|| format!("bad {} request", req.method))
        }
        "avatar.resolve" => {
            serde_json::to_value(crate::avatar::resolve(&req.params)).map_err(|err| err.to_string())
        }
        "changelog.fetch" => {
            let variant = crate::changelog::Variant::parse(
                req.params
                    .get("variant")
                    .and_then(Value::as_str)
                    .unwrap_or("android"),
            );
            crate::changelog::fetch(variant).map_err(|err| format!("{err:#}"))
        }
        "account.list" => list_mobile_accounts(data_dir),
        "account.addPassword" => add_mobile_password_account(data_dir, &req.params),
        "account.probeCert" => probe_mobile_cert(&req.params),
        "account.setCertPin" => set_mobile_account_cert_pin(data_dir, &req.params),
        "account.autodiscover" => autodiscover_account(&req.params),
        "oauth.authorizeUrl" => mobile_oauth_authorize_url(&req.params),
        "oauth.configure" => configure_mobile_oauth(&req.params),
        "oauth.exchangeCode" => exchange_mobile_service_code(&req.params),
        "account.addOAuth" => add_mobile_oauth_account(data_dir, &req.params),
        "account.exchangeOAuthCode" => exchange_mobile_oauth_code(data_dir, &req.params),
        "account.updateOAuthToken" => update_mobile_oauth_token(data_dir, &req.params),
        "account.addRss" | "account.addRSS" => add_mobile_rss_account(data_dir, &req.params),
        "account.remove" => remove_mobile_account(data_dir, &req.params),
        "account.setName" => set_mobile_account_name(data_dir, &req.params),
        "account.setSenderName" => set_mobile_account_sender_name(data_dir, &req.params),
        "account.setAvatar" => set_mobile_account_avatar(data_dir, &req.params),
        "account.writeAvatarFile" => {
            write_mobile_account_media_file(data_dir, &req.params, "avatars")
        }
        "account.setChatWallpaper" => set_mobile_account_chat_wallpaper(data_dir, &req.params),
        "account.setColor" => set_mobile_account_color(data_dir, &req.params),
        "account.writeChatWallpaperFile" => {
            write_mobile_account_media_file(data_dir, &req.params, "wallpapers")
        }
        "account.setImages" => set_mobile_account_images(data_dir, &req.params),
        "account.setSignature" => set_mobile_account_signature(data_dir, &req.params),
        "account.setConversationHtml" => {
            set_mobile_account_bool_pref(data_dir, &req.params, "conversation_html")
        }
        "account.setUnified" => {
            set_mobile_account_bool_pref(data_dir, &req.params, "included_in_unified")
        }
        "account.setMuted" => set_mobile_account_bool_pref(data_dir, &req.params, "muted"),
        "account.setPaused" => set_mobile_account_bool_pref(data_dir, &req.params, "paused"),
        "account.setSaveSentCopy" => set_mobile_account_save_sent_copy(data_dir, &req.params),
        "account.setInviteCalendar" => set_mobile_account_invite_calendar(data_dir, &req.params),
        "account.setComposeDefaults" => set_mobile_account_compose_defaults(data_dir, &req.params),
        "account.setRSSSyncInterval" => set_mobile_account_rss_sync_interval(data_dir, &req.params),
        "account.setRSSRetention" => set_mobile_account_rss_retention(data_dir, &req.params),
        "account.setAliases" => set_mobile_account_aliases(data_dir, &req.params),
        "account.setProxy" => set_mobile_account_proxy(data_dir, &req.params),
        "app.prefsGet" => get_mobile_prefs(data_dir, &req.params),
        "app.prefsSet" => set_mobile_pref(data_dir, &req.params),
        "app.proxyGet" => get_mobile_proxy(data_dir),
        "app.proxySet" => set_mobile_proxy(data_dir, &req.params),
        "account.reorder" => reorder_mobile_accounts(data_dir, &req.params),
        "contacts.suggest" | "mail.suggestContacts" => {
            suggest_mobile_contacts(data_dir, &req.params)
        }
        // Typed by the shared command already.
        "contacts.threads" | "mail.contactThreads" => {
            list_mobile_contact_threads(data_dir, &req.params)
        }
        "feed.settings" => with_mobile_db(data_dir, |conn| {
            rss::feed_settings(&conn, &req.params).map_err(|err| format!("{err:#}"))
        }),
        "feed.add" | "rss.addFeed" => add_mobile_rss_feed(data_dir, &req.params),
        "feed.remove" | "rss.removeFeed" => remove_mobile_rss_feed(data_dir, &req.params),
        "feed.move" | "rss.moveFeed" => move_mobile_rss_feed(data_dir, &req.params),
        "feed.rename" | "rss.renameFeed" => rename_mobile_rss_feed(data_dir, &req.params),
        "feed.setFolder" | "rss.setFeedFolder" => set_mobile_rss_feed_folder(data_dir, &req.params),
        "backup.export" => export_mobile_backup(data_dir, &req.params),
        "backup.import" => import_mobile_backup(data_dir, &req.params),
        "rss.exportOpml" => export_mobile_opml(data_dir, &req.params),
        "rss.importOpml" => import_mobile_opml(data_dir, &req.params),
        "mail.folderList" => list_mobile_folders(data_dir, &req.params),
        "mail.folderCreate" => create_mobile_folder(data_dir, &req.params),
        "mail.folderDelete" => delete_mobile_folder(data_dir, &req.params),
        "mail.folderRename" => rename_mobile_folder(data_dir, &req.params),
        "mail.folderSetNotify" => set_mobile_folder_notify(data_dir, &req.params),
        "mail.threadList" => {
            list_mobile_threads(data_dir, &req.params).map(crate::thread_list::typed_page)
        }
        "mail.threadRead" => read_mobile_thread(data_dir, &req.params),
        "mail.people" | "mail.personMessages" | "mail.markPeopleRead" | "mail.movePerson" => {
            run_mobile_people(data_dir, &req.method, &req.params)
        }
        "mail.messageSource" => read_mobile_message_source(data_dir, &req.params),
        "mail.attachmentRead" | "mail.readAttachment" => {
            read_mobile_attachment_file(data_dir, &req.params)
        }
        "storage.usage" => mobile_storage_usage(data_dir),
        "storage.clearCache" => clear_mobile_storage_cache(data_dir),
        "mail.starredItems" => list_mobile_starred_items(data_dir, &req.params),
        "mail.stillUnread" => mobile_messages_still_unread(data_dir, &req.params),
        "mail.allocateIdentity" => {
            let account_id = req
                .params
                .get("account_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let draft = req
                .params
                .get("draft")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(json!({ "message_id": crate::mail_model::allocate_message_id(account_id, draft) }))
        }
        "mail.sync" | "messages.sync" => sync_mobile_mail(data_dir, &req.params),
        "mail.send" => send_mobile_message(data_dir, &req.params),
        "scheduled.create"
        | "scheduled.list"
        | "scheduled.read"
        | "scheduled.reschedule"
        | "scheduled.sendNow"
        | "scheduled.cancel"
        | "scheduled.dismiss"
        | "scheduled.next"
        | "scheduled.run" => scheduled::dispatch(data_dir, &req.method, &req.params),
        "mail.react" => send_mobile_reaction(data_dir, &req.params),
        "invite.respond" => respond_mobile_invite(data_dir, &req.params),
        "mail.saveDraft" => save_mobile_draft(data_dir, &req.params),
        "mail.discardDraft" => discard_mobile_draft(data_dir, &req.params),
        "mail.archive" => archive_mobile_thread(data_dir, &req.params),
        "mail.delete" => delete_mobile_thread(data_dir, &req.params),
        "mail.move" => move_mobile_thread(data_dir, &req.params),
        "mail.copy" => copy_mobile_thread(data_dir, &req.params),
        "mail.markRead" => mark_mobile_thread_read(data_dir, &req.params),
        "mail.markAllRead" => mark_mobile_folder_all_read(data_dir, &req.params),
        "mail.emptyFolder" => empty_mobile_folder(data_dir, &req.params),
        "mail.markStarred" => mark_mobile_thread_starred(data_dir, &req.params),
        "mail.setTags" => set_mobile_thread_tags(data_dir, &req.params),
        "mail.setMuted" => set_mobile_thread_muted(data_dir, &req.params),
        "mail.tagList" => list_mobile_tags(data_dir),
        "mail.replaceTag" => replace_mobile_tag(data_dir, &req.params),
        "mail.rules" => mobile_rules(data_dir),
        "mail.setRules" => set_mobile_rules(data_dir, &req.params),
        "mail.ruleMatches" => mobile_rule_matches(data_dir, &req.params),
        "mail.runRule" => run_mobile_rule(data_dir, &req.params),
        "mail.ruleStatus" => mobile_rule_status(data_dir),
        "mail.stopRule" => stop_mobile_rule(data_dir, &req.params),
        "rss.sync" => sync_mobile_rss(data_dir, &req.params),
        "rss.thread" => read_mobile_rss_thread(data_dir, &req.params),
        "rss.markRead" => mark_mobile_rss_thread_read(data_dir, &req.params),
        "rss.markStarred" => mark_mobile_rss_thread_starred(data_dir, &req.params),
        method => match dispatch_mobile_tasks(data_dir, method, &req.params)
            .or_else(|| dispatch_mobile_calendar(data_dir, method, &req.params))
        {
            Some(result) => result,
            None => dispatch_protocol_request(req),
        },
    }
}

pub fn invoke_protocol_json(request_json: &str) -> Value {
    match serde_json::from_str::<Request>(request_json) {
        Ok(req) => match dispatch_protocol_request(&req) {
            Ok(result) => json!({ "id": req.id, "result": result }),
            Err(message) => json!({ "id": req.id, "error": { "message": message } }),
        },
        Err(err) => json!({ "error": { "message": format!("bad request: {err}") } }),
    }
}

pub fn invoke_mobile_protocol_json(request_json: &str, data_dir: Option<&str>) -> Value {
    match serde_json::from_str::<Request>(request_json) {
        Ok(req) => {
            let result = match data_dir {
                Some(data_dir) => dispatch_mobile_protocol_request(&req, data_dir),
                None => dispatch_protocol_request(&req),
            };
            match result {
                Ok(result) => json!({ "id": req.id, "result": result }),
                Err(message) => json!({ "id": req.id, "error": { "message": message } }),
            }
        }
        Err(err) => json!({ "error": { "message": format!("bad request: {err}") } }),
    }
}
