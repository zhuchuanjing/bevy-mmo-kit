//! 原生端的站点地址解析与连接：游戏服套接字与账号服务共用同一套连接参数。
//!
//! 站点地址由各游戏传入，引擎不内置任何站点。`https` 走系统 TLS 并校验主机名，
//! `http` 只用于本机联调。
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

/// 站点地址拆出的连接参数。
pub struct Site<'a> {
    pub scheme: &'a str,
    pub secure: bool,
    pub authority: &'a str,
    pub host: &'a str,
    pub port: u16,
}

impl<'a> Site<'a> {
    /// 解析 `http://主机[:端口]` 或 `https://主机[:端口]`，尾部斜杠与路径忽略。
    pub fn parse(site: &'a str) -> io::Result<Self> {
        let trimmed = site.trim().trim_end_matches('/');
        let (scheme, rest) = trimmed.split_once("://").ok_or_else(|| io::Error::other(format!("站点地址缺少协议 {site}")))?;
        let secure = match scheme {
            "http" => false,
            "https" => true,
            other => return Err(io::Error::other(format!("站点地址协议不支持 {other}"))),
        };
        let authority = rest.split('/').next().unwrap_or(rest);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().map_err(|_| io::Error::other(format!("站点端口无效 {authority}")))?),
            None => (authority, if secure { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err(io::Error::other(format!("站点地址缺少主机 {site}")));
        }
        Ok(Self { scheme, secure, authority, host, port })
    }

    /// 站点来源头。游戏服按来源白名单放行握手，客户端把实际站点报给服务端。
    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.authority)
    }

    /// 游戏服的 WebSocket 地址。
    pub fn game_url(&self) -> String {
        format!("{}://{}/game", if self.secure { "wss" } else { "ws" }, self.authority)
    }

    /// 连接站点。`https` 走系统 TLS，握手在阻塞模式下完成，调用方再按需要改成非阻塞。
    pub fn connect(&self) -> io::Result<Socket> {
        let mut last = None;
        for address in (self.host, self.port).to_socket_addrs()? {
            let stream = match TcpStream::connect_timeout(&address, Duration::from_secs(5)) {
                Ok(stream) => stream,
                Err(error) => {
                    last = Some(error);
                    continue;
                }
            };
            stream.set_nodelay(true)?;
            stream.set_read_timeout(Some(Duration::from_secs(10)))?;
            stream.set_write_timeout(Some(Duration::from_secs(10)))?;
            if !self.secure {
                return Ok(Socket::Plain(stream));
            }
            let connector = native_tls::TlsConnector::new().map_err(io::Error::other)?;
            return connector.connect(self.host, stream).map(Socket::Tls).map_err(io::Error::other);
        }
        Err(last.unwrap_or_else(|| io::Error::other(format!("站点地址无法解析 {}", self.host))))
    }
}

/// 已建立的站点连接。套接字选项一律作用在底层的 TCP 连接上。
pub enum Socket {
    Plain(TcpStream),
    Tls(native_tls::TlsStream<TcpStream>),
}

impl Socket {
    pub fn tcp(&mut self) -> &mut TcpStream {
        match self {
            Socket::Plain(stream) => stream,
            Socket::Tls(stream) => stream.get_mut(),
        }
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Socket::Plain(stream) => stream.read(buf),
            Socket::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Socket::Plain(stream) => stream.write(buf),
            Socket::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Socket::Plain(stream) => stream.flush(),
            Socket::Tls(stream) => stream.flush(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_addresses_are_split_into_origin_and_game_url() {
        let site = Site::parse("https://jh.zhuai.tech").unwrap();
        assert_eq!((site.host, site.port, site.secure), ("jh.zhuai.tech", 443, true));
        assert_eq!(site.origin(), "https://jh.zhuai.tech");
        assert_eq!(site.game_url(), "wss://jh.zhuai.tech/game");

        let local = Site::parse("http://127.0.0.1:20031/").unwrap();
        assert_eq!((local.host, local.port, local.secure), ("127.0.0.1", 20031, false));
        assert_eq!(local.origin(), "http://127.0.0.1:20031");
        assert_eq!(local.game_url(), "ws://127.0.0.1:20031/game");

        for invalid in ["jh.zhuai.tech", "ftp://jh.zhuai.tech", "https://", "https://host:port"] {
            assert!(Site::parse(invalid).is_err(), "{invalid} 应当被拒绝");
        }
    }
}
