use super::snapshot::{Chat, Message, Note, Page};
use crate::{Error, Result};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use url::Url;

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
    let css = include_str!("chat.css");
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

pub fn page(kind: &str, data: &[u8], path: &str, chinese: bool) -> Result<String> {
    let html = if matches!(kind, "chat" | "note") {
        if path != "index.html" {
            return Err(Error::Missing);
        }
        if kind == "chat" {
            let chat: Chat = serde_json::from_slice(data).map_err(|_| Error::Corrupt)?;
            render(&chat.title, &chat.messages, None, chinese)
        } else {
            let note: Note = serde_json::from_slice(data).map_err(|_| Error::Corrupt)?;
            render(&note.title, &[], Some(&note.text), chinese)
        }
    } else {
        let pages: Vec<Page> = serde_json::from_slice(data).map_err(|_| Error::Corrupt)?;
        pages
            .into_iter()
            .find(|p| p.path == path)
            .ok_or(Error::Missing)?
            .content
    };
    Ok(html)
}
