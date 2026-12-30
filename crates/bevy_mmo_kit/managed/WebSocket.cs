using System;
using System.Buffers.Binary;
using System.IO;
using System.Net;
using System.Net.WebSockets;
using System.Threading;
using System.Threading.Tasks;
using Google.Protobuf;

// 每条 WebSocket 二进制消息只承载一个带原版小端包头的游戏包。
sealed partial class GameSocket {
    readonly WebSocket socket;
    readonly byte[] buffer = new byte[32768 + 1];
    Task<int> pending;
    WebSocketCloseStatus rejection;

    /// 握手请求里的平台会话 Cookie。浏览器已登录时令牌只在 Cookie 里，登录包可以不带令牌。
    public readonly string SessionCookie;

    /// 只标识握手来源，应用身份仍须由游戏服独立验证。
    public readonly bool IsApplicationOrigin;

    GameSocket(WebSocket socket, string sessionCookie, bool isApplicationOrigin = false) {
        this.socket = socket;
        SessionCookie = sessionCookie;
        IsApplicationOrigin = isApplicationOrigin;
    }

    public static void ListenAt(int port, Action<GameSocket> handle, string allowedOrigins, string cookieName) =>
        ListenAt(port, handle, allowedOrigins, cookieName, null);

    public static void ListenAt(int port, Action<GameSocket> handle, string allowedOrigins, string cookieName, string applicationOrigin) {
        if (applicationOrigin != null &&
            (!Uri.TryCreate(applicationOrigin, UriKind.Absolute, out var app) ||
             app.Scheme is "http" or "https" || app.Host.Length == 0 || app.UserInfo.Length != 0 ||
             app.GetLeftPart(UriPartial.Authority) != applicationOrigin))
            throw new ArgumentException("应用来源须为独立协议和主机名", nameof(applicationOrigin));
        using var listener = new HttpListener();
        listener.Prefixes.Add($"http://127.0.0.1:{port}/");
        listener.Start();
        Console.WriteLine($"游戏服已就绪 {System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription} ws://127.0.0.1:{port}/game");
        for (;;) {
            var context = listener.GetContext();
            ThreadPool.QueueUserWorkItem(_ => Accept(context, handle, allowedOrigins, cookieName, applicationOrigin));
        }
    }

    static void Accept(HttpListenerContext context, Action<GameSocket> handle, string allowedOrigins, string cookieName, string applicationOrigin) {
        try {
            var request = context.Request;
            // 本机开发服免验密码，禁止外站借玩家浏览器访问本机角色。
            // 公网发布时由 allowedOrigins 放行正式站点来源。
            var origin = request.Headers["Origin"];
            bool isApp = applicationOrigin != null && string.Equals(origin, applicationOrigin, StringComparison.Ordinal);
            if (!request.Url.IsLoopback || (origin != null && !isApp && !AllowedOrigin(origin, allowedOrigins))) {
                context.Response.StatusCode = 403;
                context.Response.Close();
                return;
            }
            if (request.Url.AbsolutePath != "/game" || !request.IsWebSocketRequest) {
                context.Response.StatusCode = 400;
                context.Response.Close();
                return;
            }
            using var ws = context.AcceptWebSocketAsync(null).GetAwaiter().GetResult().WebSocket;
            var cookie = isApp ? null : ReadSessionCookie(request.Headers["Cookie"], cookieName);
            handle(new GameSocket(ws, cookie, isApp));
            if (ws.State is WebSocketState.Open or WebSocketState.CloseReceived) {
                using var timeout = new CancellationTokenSource(5000);
                // 正常结束会话时等待对端的关闭帧，避免 Dispose 抢在浏览器确认前断开。
                ws.CloseAsync(ws.CloseStatus ?? WebSocketCloseStatus.NormalClosure, "", timeout.Token).GetAwaiter().GetResult();
            }
        } catch (Exception error) {
            Console.Error.WriteLine($"WebSocket 连接关闭 {error.GetType().Name} {error.Message}");
        }
    }

    // 平台会话 Cookie 是 HttpOnly，网页读不到，只能从握手请求头里取。
    static string ReadSessionCookie(string header, string cookieName) {
        if (string.IsNullOrEmpty(header)) return null;
        if (string.IsNullOrEmpty(cookieName)) return null;
        string name = cookieName + "=";
        foreach (var part in header.Split(';')) {
            var item = part.Trim();
            if (item.StartsWith(name, StringComparison.Ordinal)) return item.Substring(name.Length);
        }
        return null;
    }

    // 回环来源始终放行；公网来源必须出现在 allowedOrigins 中，逐条按来源根比较。
    static bool AllowedOrigin(string origin, string allowed) {
        if (!Uri.TryCreate(origin, UriKind.Absolute, out var uri)) return false;
        if (uri.Scheme is not ("http" or "https")) return false;
        if (uri.IsLoopback) return true;
        if (string.IsNullOrEmpty(allowed)) return false;
        var authority = uri.GetLeftPart(UriPartial.Authority);
        foreach (var item in allowed.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            if (string.Equals(item, authority, StringComparison.OrdinalIgnoreCase)) return true;
        return false;
    }

    // 跨多个场景 tick 保持同一个接收操作，分片未收齐时也照常结算战斗、续约和存档。
    public bool Poll(int milliseconds) {
        pending ??= Receive();
        if (!pending.IsCompleted && !pending.Wait(milliseconds)) return false;
        if (pending.GetAwaiter().GetResult() != 0) return true;
        if (rejection != 0) {
            using var timeout = new CancellationTokenSource(5000);
            socket.CloseOutputAsync(rejection, "无效的二进制游戏包", timeout.Token).GetAwaiter().GetResult();
        }
        throw new EndOfStreamException();
    }

    public int Read(out ReadOnlySpan<byte> body) {
        if (!Poll(600000)) throw new IOException("登录等待超时");
        int size = pending.GetAwaiter().GetResult();
        pending = null;
        body = buffer.AsSpan(4, size - 4);
        return BinaryPrimitives.ReadUInt16LittleEndian(buffer.AsSpan(2));
    }

    async Task<int> Receive() {
        int size = 0;
        for (;;) {
            var part = await socket.ReceiveAsync(buffer.AsMemory(size), CancellationToken.None);
            if (part.MessageType == WebSocketMessageType.Close) return 0;
            if (part.MessageType != WebSocketMessageType.Binary)
                return Reject(WebSocketCloseStatus.InvalidMessageType, "仅接受二进制游戏包");
            size += part.Count;
            if (size > 32768) return Reject(WebSocketCloseStatus.MessageTooBig, "游戏包超过 32768 字节");
            if (!part.EndOfMessage) continue;
            if (size <= 4 || BinaryPrimitives.ReadUInt16LittleEndian(buffer) != size)
                return Reject(WebSocketCloseStatus.InvalidPayloadData, $"游戏包长度无效 {size}");
            return size;
        }
    }

    int Reject(WebSocketCloseStatus code, string reason) {
        Console.Error.WriteLine(reason);
        rejection = code;
        return 0;
    }

    public void Send(byte[] packet) {
        using var timeout = new CancellationTokenSource(5000);
        socket.SendAsync(new ArraySegment<byte>(packet), WebSocketMessageType.Binary, true, timeout.Token).GetAwaiter().GetResult();
    }
}

static partial class GameServer {
    public static void ReadExact(this BinaryReader r,byte[] data){
        for(int offset=0;offset<data.Length;){
            int n=r.Read(data,offset,data.Length-offset);
            if(n==0)throw new EndOfStreamException();
            offset+=n;
        }
    }
    public static void Send(GameSocket writer, int type, IMessage message) {
        int size = checked((ushort)(message.CalculateSize() + 4));
        var packet = new byte[size];
        BinaryPrimitives.WriteUInt16LittleEndian(packet, (ushort)size);
        BinaryPrimitives.WriteUInt16LittleEndian(packet.AsSpan(2), checked((ushort)type));
        message.WriteTo(packet.AsSpan(4));
        writer.Send(packet);
    }
}
