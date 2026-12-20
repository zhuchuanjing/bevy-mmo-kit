//! 原生端的 HTTP(S) JSON 请求。
use crate::site::Site;
use std::io::{self, Read, Write};

/// 向服务端发一个 JSON 请求，返回状态码与回包正文。
pub fn post_json(site: &str, path: &str, body: &[u8]) -> io::Result<(u16, String)> {
    if !path.starts_with('/') || path.bytes().any(|c| c <= 32 || c == 127) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "请求路径无效"));
    }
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
    let split = raw.windows(4).position(|window| window == b"\r\n\r\n").ok_or_else(|| io::Error::other("服务端回包不完整"))?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| io::Error::other("服务端状态行无效"))?;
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
}
