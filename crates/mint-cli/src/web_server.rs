use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

include!(concat!(env!("OUT_DIR"), "/embedded_web.rs"));

const MAX_HEADER_BYTES: usize = 64 * 1024;

pub fn has_web_assets(disk_root: Option<&Path>) -> bool {
    let on_disk = disk_root.is_some_and(|dir| {
        dir.join("index-web.html").is_file() || dir.join("index.html").is_file()
    });
    on_disk
        || get_embedded_web_asset("index-web.html").is_some()
        || get_embedded_web_asset("index.html").is_some()
}

pub async fn start_web_server(
    addr: SocketAddr,
    api_port: u16,
    disk_root: Option<PathBuf>,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    loop {
        let (stream, _) = listener.accept().await?;
        let disk_root = disk_root.clone();
        tokio::spawn(async move {
            let _ = handle_connection(stream, api_port, disk_root).await;
        });
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    api_port: u16,
    disk_root: Option<PathBuf>,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return write_status(&mut stream, 431, "Request Header Fields Too Large").await;
        }
    }

    let header_str = std::str::from_utf8(&buf[..header_end]).unwrap_or("");
    let Some(request_line) = header_str.lines().next() else {
        return write_status(&mut stream, 400, "Bad Request").await;
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");

    if raw_target == "/api" || raw_target.starts_with("/api/") || raw_target.starts_with("/api?") {
        let upstream_addr = SocketAddr::from(([127, 0, 0, 1], api_port));
        let mut upstream = match TcpStream::connect(upstream_addr).await {
            Ok(s) => s,
            Err(_) => return write_status(&mut stream, 502, "Bad Gateway").await,
        };
        upstream.write_all(&buf).await?;
        let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
        return Ok(());
    }

    if method != "GET" && method != "HEAD" {
        return write_status(&mut stream, 405, "Method Not Allowed").await;
    }

    let path_only = raw_target.split('?').next().unwrap_or("/");
    let Some(clean_rel) = sanitize_rel_path(path_only) else {
        return write_status(&mut stream, 400, "Bad Request").await;
    };

    let target_rel = if clean_rel.is_empty() || !has_extension(&clean_rel) {
        if asset_exists(disk_root.as_deref(), "index-web.html") {
            "index-web.html".to_string()
        } else {
            "index.html".to_string()
        }
    } else {
        clean_rel
    };

    let Some(bytes) = load_asset(disk_root.as_deref(), &target_rel).await else {
        return write_status(&mut stream, 404, "Not Found").await;
    };

    let content_type = content_type_for(&target_rel);
    let cache_control =
        if target_rel.starts_with("assets/") && !target_rel.starts_with("assets/icon") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };

    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {cache_control}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(head.as_bytes()).await?;
    if method == "GET" {
        stream.write_all(&bytes).await?;
    }
    Ok(())
}

fn sanitize_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start_matches('/');
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out.to_string_lossy().replace('\\', "/"))
}

fn has_extension(rel: &str) -> bool {
    let last = rel.rsplit('/').next().unwrap_or(rel);
    match last.rsplit_once('.') {
        Some((_, ext)) => !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()),
        None => false,
    }
}

fn asset_exists(disk_root: Option<&Path>, rel: &str) -> bool {
    disk_root.is_some_and(|dir| dir.join(rel).is_file()) || get_embedded_web_asset(rel).is_some()
}

async fn load_asset(disk_root: Option<&Path>, rel: &str) -> Option<Vec<u8>> {
    if let Some(dir) = disk_root {
        let path = dir.join(rel);
        if path.is_file() {
            if let Ok(bytes) = tokio::fs::read(&path).await {
                return Some(bytes);
            }
        }
    }
    get_embedded_web_asset(rel).map(|b| b.to_vec())
}

fn content_type_for(rel: &str) -> &'static str {
    let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "map" => "application/json; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

async fn write_status(stream: &mut TcpStream, code: u16, reason: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reason}",
        reason.len()
    );
    stream.write_all(resp.as_bytes()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_rejects_parent_traversal() {
        assert_eq!(
            sanitize_rel_path("/assets/app.js"),
            Some("assets/app.js".to_string())
        );
        assert_eq!(sanitize_rel_path("/"), Some(String::new()));
        assert_eq!(sanitize_rel_path("/../etc/passwd"), None);
    }

    #[test]
    fn extension_detection_matches_spa_routes() {
        assert!(has_extension("assets/index-123.js"));
        assert!(has_extension("index-web.html"));
        assert!(!has_extension("chat/conversation-123"));
        assert!(!has_extension("library"));
    }
}
