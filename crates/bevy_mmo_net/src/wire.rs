use prost::{Message, bytes::Bytes};
use std::io;
#[cfg(target_arch = "wasm32")]
#[path = "browser.rs"]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::GameSocket;

#[cfg(not(target_arch = "wasm32"))]
use crate::site::{Site, Socket};
#[cfg(not(target_arch = "wasm32"))]
use std::{
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};
#[cfg(not(target_arch = "wasm32"))]
use tungstenite::{
    Error, Message as WsMessage, WebSocket,
    client::{ClientRequestBuilder, client_with_config},
    protocol::WebSocketConfig,
};

#[cfg(not(target_arch = "wasm32"))]
pub struct GameSocket {
    ws: WebSocket<Socket>,
    playing: bool,
    pending: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl GameSocket {
    /// 连接本机游戏服。
    pub fn connect(port: u16) -> io::Result<Self> {
        let address = (Ipv4Addr::LOCALHOST, port).into();
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Self::handshake(Socket::Plain(stream), format!("ws://{address}/game"), None)
    }

    /// 连接站点上的游戏服。握手带站点来源头，供游戏服按来源白名单放行；`https` 站点走系统 TLS。
    pub fn connect_site(site: &str) -> io::Result<Self> {
        let site = Site::parse(site)?;
        let mut socket = site.connect()?;
        socket.tcp().set_read_timeout(Some(Duration::from_secs(5)))?;
        socket.tcp().set_write_timeout(Some(Duration::from_secs(5)))?;
        Self::handshake(socket, site.game_url(), Some(site.origin()))
    }

    fn handshake(socket: Socket, url: String, origin: Option<String>) -> io::Result<Self> {
        let config = WebSocketConfig::default()
            .read_buffer_size(8192)
            .write_buffer_size(0)
            .max_write_buffer_size(65536)
            .max_frame_size(Some(u16::MAX as usize))
            .max_message_size(Some(u16::MAX as usize));
        let uri: tungstenite::http::Uri = url.parse().map_err(io::Error::other)?;
        let request = match origin {
            Some(origin) => ClientRequestBuilder::new(uri).with_header("Origin", origin),
            None => ClientRequestBuilder::new(uri),
        };
        let (ws, _) = client_with_config(request, socket, Some(config)).map_err(io::Error::other)?;
        Ok(Self { ws, playing: false, pending: false })
    }

    pub fn start_play(&mut self) -> io::Result<()> {
        self.ws.get_mut().tcp().set_nonblocking(true)?;
        self.playing = true;
        Ok(())
    }

    pub fn end_play(&mut self) -> io::Result<()> {
        self.ws.get_mut().tcp().set_nonblocking(false)?;
        self.playing = false;
        Ok(())
    }

    fn write(&mut self, data: Vec<u8>) -> io::Result<()> {
        let result = self.ws.send(WsMessage::Binary(data.into()));
        self.written(result)
    }

    fn written(&mut self, result: tungstenite::Result<()>) -> io::Result<()> {
        match result {
            Ok(()) => self.pending = false,
            // tungstenite 已缓存未写完的帧，下次只刷新，不能重发消息。
            Err(Error::Io(e)) if self.playing && e.kind() == io::ErrorKind::WouldBlock => self.pending = true,
            Err(e) => return Err(io::Error::other(e)),
        }
        Ok(())
    }

    pub fn read(&mut self) -> io::Result<Option<(u16, Bytes)>> {
        if self.pending {
            let result = self.ws.flush();
            self.written(result)?;
        }
        loop {
            match self.ws.read() {
                Ok(WsMessage::Binary(packet)) => return decode(packet).map(Some),
                Ok(WsMessage::Ping(_) | WsMessage::Pong(_)) => continue,
                Ok(WsMessage::Close(reason)) => {
                    let _ = self.ws.flush();
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("游戏服已关闭连接 {reason:?}")));
                }
                Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "游戏服应发送二进制消息")),
                Err(Error::Io(e)) if self.playing && e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(io::Error::other(e)),
            }
        }
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.ws.get_mut().tcp().set_nonblocking(false)?;
        self.ws.get_mut().tcp().set_read_timeout(Some(Duration::from_secs(1)))?;
        self.ws.close(None).map_err(io::Error::other)?;
        // 读完已在途的消息，等服务端保存离线位置并回送关闭帧。
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            match self.ws.read() {
                Ok(WsMessage::Close(_)) | Err(Error::ConnectionClosed) => return Ok(()),
                Ok(_) => continue,
                Err(e) => return Err(io::Error::other(e)),
            }
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "等待游戏服关闭确认超时"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for GameSocket {
    fn drop(&mut self) {
        if self.ws.can_write() {
            let _ = self.close();
        }
    }
}

fn decode(packet: Bytes) -> io::Result<(u16, Bytes)> {
    if packet.len() < 4 || u16::from_le_bytes([packet[0], packet[1]]) as usize != packet.len() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("游戏包头与 WebSocket 消息长度不符，实际 {} 字节", packet.len())));
    }
    Ok((u16::from_le_bytes([packet[2], packet[3]]), packet.slice(4..)))
}

pub fn send(socket: &mut GameSocket, id: u16, body: impl Message) -> io::Result<()> {
    let size = body.encoded_len() + 4;
    if !(5..=32768).contains(&size) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("协议 {id} 发包长度 {size} 超出范围")));
    }
    let mut data = Vec::with_capacity(size);
    data.extend((size as u16).to_le_bytes());
    data.extend(id.to_le_bytes());
    body.encode(&mut data)?;
    socket.write(data)
}

pub async fn response(socket: &mut GameSocket) -> io::Result<(u16, Bytes)> {
    #[cfg(target_arch = "wasm32")]
    socket.wait().await?;
    socket.read()?.ok_or_else(|| io::Error::other("未收到登录响应"))
}

pub async fn receive<T: Message + Default>(socket: &mut GameSocket, id: u16) -> io::Result<T> {
    expected(response(socket).await?, id)
}

pub fn recv<T: Message + Default>(socket: &mut GameSocket, id: u16) -> io::Result<T> {
    expected(socket.read()?.ok_or_else(|| io::Error::other("未收到登录响应"))?, id)
}

fn expected<T: Message + Default>((got, bytes): (u16, Bytes), id: u16) -> io::Result<T> {
    if got != id {
        return Err(io::Error::other(format!("期望协议 {id}，实际 {got}，长度 {}", bytes.len() + 4)));
    }
    Ok(T::decode(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_packet_per_binary_message() {
        let (id, body) = decode(Bytes::from_static(&[6, 0, 203, 0, 8, 1])).unwrap();
        assert_eq!(id, 203);
        assert_eq!(body.as_ref(), &[8, 1]);
        for data in [&[3, 0, 1][..], &[6, 0, 1, 0], &[4, 0, 1, 0, 4, 0, 2, 0]] {
            assert!(decode(Bytes::copy_from_slice(data)).is_err());
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "需指定隔离游戏服 JHSG_TEST_PORT，检查 WebSocket 限制与分片"]
fn websocket_protocol() {
    use tungstenite::protocol::frame::{
        Frame,
        coding::{CloseCode, Data, OpCode},
    };
    let port = std::env::var("BEVY_MMO_TEST_PORT").unwrap().parse::<u16>().unwrap();
    assert!(!matches!(port, 18731 | 18742));
    for (msg, code) in
        [(WsMessage::text("text"), CloseCode::Unsupported), (WsMessage::binary(vec![4, 0, 1, 0, 8, 4]), CloseCode::Invalid), (WsMessage::binary(vec![0; 32769]), CloseCode::Size)]
    {
        let mut socket = GameSocket::connect(port).unwrap();
        socket.ws.send(msg).unwrap();
        assert!(matches!(socket.ws.read().unwrap(), WsMessage::Close(Some(reason)) if reason.code == code));
    }
    // Login.Login 帐号 qa，拆开四字节包头，并在中间插入 ping。
    let mut socket = GameSocket::connect(port).unwrap();
    let first = Frame::message(vec![18, 0], OpCode::Data(Data::Binary), false);
    // 两端原登录包的操作号不同，分片测试要发送各自服务端能解码的账号包。
    let login = if option_env!("CARGO_BIN_NAME") == Some("mzs") { 2 } else { 1 };
    let last = Frame::message(vec![1, 0, 8, login, 18, 10, 10, 2, b'q', b'a', 18, 0, 24, 6, 32, 4], OpCode::Data(Data::Continue), true);
    socket.ws.send(WsMessage::Frame(first)).unwrap();
    socket.ws.send(WsMessage::Ping(Bytes::from_static(b"ok"))).unwrap();
    assert!(matches!(socket.ws.read().unwrap(), WsMessage::Pong(data) if data == b"ok"[..]));
    socket.ws.send(WsMessage::Frame(last)).unwrap();
    assert_eq!(socket.read().unwrap().unwrap().0, 203);
}

// 站点握手只验证 TLS、来源头与关闭流程，不向站点发任何登录包。
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "需指定站点 JHSG_TEST_SITE，检查 TLS 握手、来源头放行与关闭"]
fn site_handshake() {
    let site = std::env::var("BEVY_MMO_TEST_SITE").unwrap();
    let mut socket = GameSocket::connect_site(&site).unwrap();
    socket.close().unwrap();
}

// 对局中套接字是非阻塞的，TLS 记录写到一半遇到写缓冲写满时必须能原样续写。
// 这里用本地自签证书的回声服务连续收发大包，核对内容不被破坏。
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "需自签证书目录 JHSG_TEST_TLS_DIR（cert.pem 与 key.pem），检查 TLS 非阻塞收发"]
fn tls_nonblocking_round_trip() {
    use std::{fs, net::TcpListener, thread, time::Instant};
    const ROUNDS: usize = 64;
    const SIZE: usize = 20_000;

    let dir = std::env::var("BEVY_MMO_TEST_TLS_DIR").unwrap();
    let identity = native_tls::Identity::from_pkcs8(&fs::read(format!("{dir}/cert.pem")).unwrap(), &fs::read(format!("{dir}/key.pem")).unwrap()).unwrap();
    let acceptor = native_tls::TlsAcceptor::new(identity).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(acceptor.accept(stream).unwrap()).unwrap();
        // 回声每个二进制消息，直到对端关闭。
        while let Ok(message) = ws.read() {
            match message {
                WsMessage::Binary(data) => ws.send(WsMessage::Binary(data)).unwrap(),
                WsMessage::Close(_) => break,
                _ => {}
            }
        }
    });

    let connector = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .build()
        .unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let socket = Socket::Tls(connector.connect("localhost", stream).unwrap());
    let mut client = GameSocket::handshake(socket, format!("ws://127.0.0.1:{port}/game"), None).unwrap();
    client.start_play().unwrap();

    let frame = |index: usize| {
        let mut data = ((SIZE + 4) as u16).to_le_bytes().to_vec();
        data.extend(203u16.to_le_bytes());
        data.extend(vec![index as u8; SIZE]);
        data
    };
    let mut received = Vec::new();
    let mut sent = 0;
    let deadline = Instant::now() + Duration::from_secs(30);
    while received.len() < ROUNDS && Instant::now() < deadline {
        // 写缓冲写满时 write 只标记待刷新，下一次 read 先冲刷，不重复发包。
        if sent < ROUNDS {
            client.write(frame(sent)).unwrap();
            sent += 1;
        }
        match client.read() {
            Ok(Some((id, body))) => received.push((id, body)),
            Ok(None) => thread::sleep(Duration::from_millis(1)),
            Err(error) => panic!("TLS 非阻塞收发失败：{error}"),
        }
    }
    assert_eq!(received.len(), ROUNDS, "回声数量不足");
    for (index, (id, body)) in received.iter().enumerate() {
        assert_eq!(*id, 203);
        assert_eq!(body.len(), SIZE);
        assert!(body.iter().all(|byte| *byte == index as u8), "第 {index} 包内容被破坏");
    }
    drop(client);
    server.join().unwrap();
}
