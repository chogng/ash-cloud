use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Client, Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const MAX_BYTES: u64 = ash_cloud_protocol::MAX_UPLOAD as u64;

pub struct Local {
    client: Client,
    base: String,
    token: String,
}
impl Local {
    pub fn new(dir: &Path, port: u16) -> Result<Self> {
        let token =
            fs::read_to_string(dir.join("admin.token")).context("Start the server first")?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            client,
            base: format!("http://127.0.0.1:{port}/v1"),
            token: token.trim().to_owned(),
        })
    }
    pub(super) async fn admin(
        &self,
        method: reqwest::Method,
        endpoint: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut req = self
            .client
            .request(method, format!("{}/admin/{endpoint}", self.base))
            .bearer_auth(&self.token);
        if let Some(json) = body {
            req = req.json(&json);
        }
        let res = req.send().await?;
        if res.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(json!({"ok":true}));
        }
        result(res).await
    }
    pub async fn upload(&self, path: &Path, share: bool, ttl: u32) -> Result<Value> {
        let form = Form::new().part(
            "file",
            Part::bytes(read(path, MAX_BYTES)?).file_name(filename(path)?),
        );
        let response = self
            .client
            .post(format!("{}/files", self.base))
            .bearer_auth(&self.token)
            .multipart(form)
            .send()
            .await?;
        let mut file = result(response).await?;
        if share {
            let id = file["id"].as_str().context("Missing file id")?;
            let url = format!("{}/files/{id}/link?ttl={ttl}", self.base);
            let link = result(
                self.client
                    .post(url)
                    .bearer_auth(&self.token)
                    .send()
                    .await?,
            )
            .await?;
            file["url"] = link["url"].clone();
            file["expiresAt"] = link["expiresAt"].clone();
        }
        Ok(file)
    }
    pub async fn publish(&self, name: &str, path: &Path, spa: bool, update: bool) -> Result<Value> {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "Invalid site name"
        );
        let url = format!("{}/sites/{name}", self.base);
        let current = self
            .client
            .get(&url)
            .bearer_auth(&self.token)
            .send()
            .await?;
        let version = match current.status().as_u16() {
            404 => 0,
            200 if !update => bail!("Site exists. Pass --update to publish another version"),
            _ => result(current).await?["active"].as_u64().unwrap_or(0),
        };
        let mut items = Vec::new();
        if path.symlink_metadata()?.is_dir() {
            collect(path, "", &mut items)?;
        } else {
            let name = filename(path)?.to_ascii_lowercase();
            ensure!(
                name.ends_with(".html") || name.ends_with(".htm"),
                "Expected a static web directory or HTML file"
            );
            items.push(("index.html".to_owned(), path.to_owned()));
        }
        ensure!(
            items.iter().any(|(name, _)| name == "index.html"),
            "Missing index.html"
        );
        let mut form = Form::new().percent_encode_noop();
        let mut remaining = MAX_BYTES;
        for (relative, path) in items {
            let bytes = read(&path, remaining)?;
            remaining -= bytes.len() as u64;
            form = form.part(relative, Part::bytes(bytes));
        }
        let response = self
            .client
            .put(url)
            .bearer_auth(&self.token)
            .query(&[("spa", spa)])
            .header("if-match", version)
            .multipart(form)
            .send()
            .await?;
        result(response).await
    }
    pub async fn share(&self, path: &Path, title: Option<String>, ttl: u32) -> Result<Value> {
        let title = title.unwrap_or(filename(path)?);
        let text = String::from_utf8(read(path, 1024 * 1024)?)?;
        let id = format!(
            "{}-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
            Uuid::new_v4()
        );
        let json = json!({"title":title,"text":text});
        let response = self
            .client
            .put(format!("{}/shares/{id}?ttl={ttl}", self.base))
            .bearer_auth(&self.token)
            .header("content-type", "application/vnd.ash.note+json")
            .body(json.to_string())
            .send()
            .await?;
        let mut share = result(response).await?;
        let origin = share["publicOrigin"]
            .as_str()
            .context("Missing Share origin")?;
        share["url"] = json!(format!("{origin}/s/{id}/"));
        Ok(share)
    }
}

async fn result(response: Response) -> Result<Value> {
    let status = response.status();
    if !status.is_success() {
        bail!("Server returned {status} {}", response.text().await?)
    }
    Ok(response.json().await?)
}

fn filename(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Expected UTF-8 file name")?;
    ensure!(
        !name.contains(['"', '\\']) && !name.chars().any(char::is_control),
        "Invalid filename"
    );
    Ok(name.to_owned())
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.is_file(),
        "Expected a regular file: {}",
        path.display()
    );
    ensure!(metadata.len() <= limit, "Upload is too large");
    Ok(fs::read(path)?)
}
fn collect(dir: &Path, prefix: &str, items: &mut Vec<(String, std::path::PathBuf)>) -> Result<()> {
    ensure!(prefix.len() <= 1024, "Path too long");
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = filename(&path)?;
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        let relative = format!("{prefix}{name}");
        if entry.file_type()?.is_dir() {
            collect(&path, &format!("{relative}/"), items)?
        } else {
            ensure!(
                entry.file_type()?.is_file(),
                "Cannot publish links or special files: {}",
                path.display()
            );
            ensure!(
                items.len() < ash_cloud_protocol::MAX_SITE_FILES,
                "Too many files"
            );
            items.push((relative, path));
        }
    }
    Ok(())
}
