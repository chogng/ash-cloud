use crate::{ApiError, MIB, Result};
use axum::{
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Response},
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};
use url::Url;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Chat {
    version: u8,
    title: String,
    messages: Vec<Message>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    title: String,
    text: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    role: String,
    text: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Page {
    path: String,
    content_type: String,
    content: String,
}

pub(super) struct Snapshot {
    pub bytes: Vec<u8>,
    pub title: String,
    pub kind: &'static str,
}
static PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[a-z0-9][a-z0-9-]{0,63}/)?index\.html$").unwrap());
static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(?:script|iframe|frame|object|embed|base|link|form|input|button|audio|video|applet|portal|noscript)\b").unwrap()
});
static META: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)<meta\\b").unwrap());

pub(super) fn parse(content_type: &str, body: &[u8], private: bool) -> Result<Snapshot> {
    let invalid = || ApiError::bad("Invalid Ash snapshot");
    if !private && content_type == "application/vnd.ash.note+json" {
        if body.len() > MIB {
            return Err(ApiError::large());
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
            return Err(ApiError::large());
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
        Err(ApiError(
            axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Unsupported share format",
        ))
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn markdown(text: &str, out: &mut String) {
    let mut links = Vec::new();
    let parser = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH);
    let safe = parser.filter_map(|event| match event {
        Event::Html(t) | Event::InlineHtml(t) => Some(Event::Text(t)),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        Event::Start(Tag::Link { ref dest_url, .. }) => {
            let allow = Url::parse(dest_url).is_ok_and(|url| {
                matches!(url.scheme(), "https" | "http")
                    && url.username().is_empty()
                    && url.password().is_none()
            });
            links.push(allow);
            allow.then_some(event)
        }
        Event::End(TagEnd::Link) => links.pop().unwrap_or(false).then_some(event),
        Event::SoftBreak => Some(Event::HardBreak),
        e => Some(e),
    });
    html::push_html(out, safe);
}

fn render(title: &str, messages: &[Message], note: Option<&str>, chinese: bool) -> String {
    let (lang, label, user, assistant) = if chinese {
        ("zh-CN", "由 Ash 分享的只读聊天", "用户", "助手")
    } else {
        ("en", "Read-only chat shared from Ash", "User", "Assistant")
    };
    let label = match (note.is_some(), chinese) {
        (true, true) => "Ash · 只读分享",
        (true, false) => "Ash · Shared note",
        _ => label,
    };
    let title = escape(title);
    let css = include_str!("../web/chat.css");
    let mut out = format!(
        r#"<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} · Ash</title><style>{css}</style></head><body><main><small>{label}</small><h1>{title}</h1>"#
    );
    if let Some(text) = note {
        out.push_str("<article>");
        markdown(text, &mut out);
        out.push_str("</article>");
    }
    for m in messages {
        let role = if m.role == "user" { user } else { assistant };
        out.push_str(&format!("<article><header>{role}</header>"));
        markdown(&m.text, &mut out);
        out.push_str("</article>");
    }
    out.push_str("</main></body></html>");
    out
}

pub(super) fn page(kind: &str, data: Vec<u8>, path: &str, headers: &HeaderMap) -> Result<Response> {
    let html = if matches!(kind, "chat" | "note") {
        if path != "index.html" {
            return Err(ApiError::missing());
        }
        let chinese = headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| s.to_lowercase().starts_with("zh"));
        if kind == "chat" {
            let chat: Chat = serde_json::from_slice(&data).map_err(|_| ApiError::internal())?;
            render(&chat.title, &chat.messages, None, chinese)
        } else {
            let note: Note = serde_json::from_slice(&data).map_err(|_| ApiError::internal())?;
            render(&note.title, &[], Some(&note.text), chinese)
        }
    } else {
        let pages: Vec<Page> = serde_json::from_slice(&data).map_err(|_| ApiError::internal())?;
        pages
            .into_iter()
            .find(|p| p.path == path)
            .ok_or(ApiError::missing())?
            .content
    };
    let policy = "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; frame-ancestors 'none'; form-action 'none'; base-uri 'none'";
    Ok(([(header::CONTENT_SECURITY_POLICY, policy)], Html(html)).into_response())
}
