use crate::{Error, Result};
use ash_cloud_protocol::MIB;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Chat {
    pub version: u8,
    pub title: String,
    pub messages: Vec<Message>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Note {
    pub title: String,
    pub text: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Message {
    pub role: String,
    pub text: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Page {
    pub path: String,
    pub content_type: String,
    pub content: String,
}

pub struct Snapshot {
    pub(crate) bytes: Vec<u8>,
    pub(crate) title: String,
    pub(crate) kind: &'static str,
}
static PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[a-z0-9][a-z0-9-]{0,63}/)?index\.html$").unwrap());
static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(?:script|iframe|frame|object|embed|base|link|form|input|button|audio|video|applet|portal|noscript)\b").unwrap()
});
static META: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)<meta\\b").unwrap());

pub fn parse(content_type: &str, body: &[u8], private: bool) -> Result<Snapshot> {
    if body.len() > crate::MAX_SNAPSHOT {
        return Err(Error::TooLarge);
    }
    let invalid = || Error::InvalidSnapshot;
    if !private && content_type == "application/vnd.ash.note+json" {
        if body.len() > MIB {
            return Err(Error::TooLarge);
        }
        let note: Note = serde_json::from_slice(body).map_err(|_| invalid())?;
        if note.title.trim().is_empty()
            || note.title.encode_utf16().count() > 256
            || note.text.trim().is_empty()
        {
            return Err(invalid());
        }
        Ok(Snapshot {
            bytes: serde_json::to_vec(&note).unwrap(),
            title: note.title,
            kind: "note",
        })
    } else if content_type == "application/vnd.ash.chat+json" {
        if body.len() > MIB {
            return Err(Error::TooLarge);
        }
        let chat: Chat = serde_json::from_slice(body).map_err(|_| invalid())?;
        if chat.version != 1
            || chat.title.trim().is_empty()
            || chat.title.encode_utf16().count() > 256
            || !(1..=2000).contains(&chat.messages.len())
            || chat.messages.iter().any(|m| {
                !matches!(m.role.as_str(), "assistant" | "user") || m.text.trim().is_empty()
            })
        {
            return Err(invalid());
        }
        Ok(Snapshot {
            bytes: serde_json::to_vec(&chat).unwrap(),
            title: chat.title,
            kind: "chat",
        })
    } else if !private && content_type == "application/json" {
        let pages: Vec<Page> = serde_json::from_slice(body).map_err(|_| invalid())?;
        if !(1..=64).contains(&pages.len()) {
            return Err(invalid());
        }
        let mut paths = HashSet::new();
        for p in &pages {
            if !PATH.is_match(&p.path)
                || !paths.insert(p.path.as_str())
                || p.content_type != "text/html"
                || !p.content.starts_with("<!doctype html>")
                || !p.content.contains("<svg")
                || UNSAFE.is_match(&p.content)
                || META.find_iter(&p.content).any(|m| {
                    let rest = &p.content[m.end()..];
                    !rest.starts_with(" charset=\"utf-8\">")
                        && !rest.starts_with(
                            " name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
                        )
                })
            {
                return Err(invalid());
            }
        }
        if !paths.contains("index.html") {
            return Err(invalid());
        }
        Ok(Snapshot {
            bytes: serde_json::to_vec(&pages).unwrap(),
            title: "Ash artifact".into(),
            kind: "pages",
        })
    } else {
        Err(Error::Unsupported)
    }
}
