//! 原生端的平台账号登录：向账号服务换会话令牌。
//!
//! 站点地址由各游戏传入。回包约定与网页入口一致：成功给 `user.email` 与 `session`，
//! 失败给 `error` 代码与 `message` 文字。
use crate::site::Site;
use std::io::{self, Read, Write};

/// 用平台账号登录，返回账号名与游戏服校验用的令牌。
pub fn sign_in(site: &str, email: &str, password: &str) -> io::Result<(String, String)> {
    let body = serde_json::json!({ "email": email, "password": password }).to_string();
    let (status, text) = post_json(site, "/api/auth/login", body.as_bytes())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| io::Error::other(format!("平台账号登录回包无效 {error}")))?;
    if !(200..300).contains(&status) {
        return Err(io::Error::other(failure(&value, status)));
    }
    let account = value
        .get("user")
        .and_then(|user| user.get("email"))
        .and_then(|email| email.as_str())
        .unwrap_or(email)
        .to_owned();
    let token = value.get("session").and_then(|session| session.as_str()).unwrap_or_default().to_owned();
    if account.is_empty() || token.is_empty() {
        return Err(io::Error::other("平台账号登录未返回账号或令牌"));
    }
    Ok((account, token))
}

// 账号服务的错误回包是 {error: 代码, message: 文字}，按文字提示，
// 否则「密码需要 8–128 位」「请输入正确的邮箱地址」这类原因会被压成一句通用文案。
fn failure(value: &serde_json::Value, status: u16) -> String {
    let message = value
        .get("message")
        .and_then(|item| item.as_str())
        .or_else(|| value.get("error").and_then(|item| item.get("message")).and_then(|item| item.as_str()))
        .or_else(|| value.get("error").and_then(|item| item.as_str()));
    match message {
        Some(message) if !message.is_empty() => message.to_owned(),
        _ if status == 401 => "邮箱或密码不正确".into(),
        _ => format!("账号服务返回 {status}"),
    }
}

/// 向账号服务发一个 JSON 请求，返回状态码与回包正文。
fn post_json(site: &str, path: &str, body: &[u8]) -> io::Result<(u16, String)> {
    let site = Site::parse(site)?;
    let mut socket = site.connect()?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        site.authority,
        body.len()
    );
    socket.write_all(request.as_bytes())?;
    socket.write_all(body)?;
    socket.flush()?;
    // 不发 Accept-Encoding，回包按原样读取；连接用完即关，正文读到结尾。
    let mut raw = Vec::new();
    socket.read_to_end(&mut raw)?;
    response(&raw)
}

fn response(raw: &[u8]) -> io::Result<(u16, String)> {
    let split = raw.windows(4).position(|window| window == b"\r\n\r\n").ok_or_else(|| io::Error::other("账号服务回包不完整"))?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| io::Error::other("账号服务状态行无效"))?;
    let chunked = lines.any(|line| {
        let line = line.to_ascii_lowercase();
        line.starts_with("transfer-encoding:") && line.contains("chunked")
    });
    let body = &raw[split + 4..];
    let body = if chunked { dechunk(body)? } else { body.to_vec() };
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

fn dechunk(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let end = rest.windows(2).position(|window| window == b"\r\n").ok_or_else(|| io::Error::other("分块回包不完整"))?;
        let size = std::str::from_utf8(&rest[..end])
            .ok()
            .and_then(|line| usize::from_str_radix(line.trim(), 16).ok())
            .ok_or_else(|| io::Error::other("分块长度无效"))?;
        rest = &rest[end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if rest.len() < size + 2 {
            return Err(io::Error::other("分块回包不完整"));
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_chunked_responses_are_read() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(response(plain).unwrap(), (200, "{}".to_owned()));
        let chunked = b"HTTP/1.1 400 Bad Request\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
        assert_eq!(response(chunked).unwrap(), (400, "hello".to_owned()));
        assert!(response(b"HTTP/1.1 200 OK\r\n").is_err());
    }

    #[test]
    fn failure_reason_comes_from_the_account_service() {
        let value: serde_json::Value = serde_json::from_str(r#"{"error":"invalid_password","message":"密码需要 8–128 位"}"#).unwrap();
        assert_eq!(failure(&value, 400), "密码需要 8–128 位");
        let empty = serde_json::json!({});
        assert_eq!(failure(&empty, 401), "邮箱或密码不正确");
        assert_eq!(failure(&empty, 502), "账号服务返回 502");
    }
}
