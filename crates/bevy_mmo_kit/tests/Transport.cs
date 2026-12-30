using System.IO;
using System.Net;
using System.Net.Sockets;

// 只在回环端口回送测试包，使用实际握手、分片读取和关闭逻辑。
using var probe = new TcpListener(IPAddress.Loopback, 0);
probe.Start();
int port = ((IPEndPoint)probe.LocalEndpoint).Port;
probe.Stop();
GameSocket.ListenAt(port, socket => {
    for (;;) {
        int type;
        System.ReadOnlySpan<byte> body;
        try { type = socket.Read(out body); }
        catch (EndOfStreamException) { return; }
        if (type == 1) {
            socket.Send([6, 0, 203, 0, 8, 1]);
            socket.Send([6, 0, 1, 0, 8, 2]);
            return;
        }
        if (type == 2) {
            for (int i = 0; i < 128; i++) socket.Send([6, 0, 8, 0, body[0], (byte)i]);
        }
        if (type == 3) return;
        if (type == 6) {
            socket.Send([6, 0, 6, 0, (byte)(socket.IsApplicationOrigin ? 1 : 0),
                (byte)(socket.SessionCookie == null ? 0 : socket.SessionCookie == "sample" ? 1 : 2)]);
            return;
        }
        if (type == 7) { socket.Send([6, 0, 7, 0, body[0], body[1]]); return; }
        if (type == 5) {
            // 地图 tick 结束会话时，下一次异步读取可能仍在等待。
            if (socket.Poll(1)) throw new InvalidDataException("结束前不应收到额外数据");
            socket.Send([6, 0, 8, 0, 8, 5]);
            return;
        }
    }
}, "https://game.example", "test_session", "testapp://runtime");
