using System;
using System.IO;
using System.Text;
using System.Net.Sockets;
using System.Globalization;

// 每条游戏连接独占一个 RESP2 流，二进制角色档案不经过文本编码。
sealed partial class Redis : IDisposable {
    readonly UnixDomainSocketEndPoint endpoint;
    NetworkStream stream;
    bool disposed;

    public Redis(string path) {
        endpoint = new UnixDomainSocketEndPoint(path);
        stream = Connect();
    }

    NetworkStream Connect() {
        var socket = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
        try {
            socket.SendTimeout = socket.ReceiveTimeout = 3000;
            socket.Connect(endpoint);
            return new NetworkStream(socket, ownsSocket: true);
        } catch {
            socket.Dispose();
            throw;
        }
    }
    public void Dispose() {
        disposed = true;
        stream?.Dispose();
    }
    static void Line(Stream s,string text) {
        var b=Encoding.ASCII.GetBytes(text+"\r\n");
        s.Write(b,0,b.Length);
    }
    int Next() {
        int c=stream.ReadByte();
        if(c<0)throw new EndOfStreamException("Redis 断开");
        return c;
    }
    string Line() {
        var b=new StringBuilder();
        int c;
        while((c=Next())!=13) {
            if(b.Length>8192)throw new InvalidDataException("Redis 响应头过长");
            b.Append((char)c);
        }
        if(Next()!=10)throw new InvalidDataException("Redis 响应行尾错误");
        return b.ToString();
    }
    object Reply() {
        int kind=Next();
        string s=Line();
        if(kind=='+')return s;
        if(kind=='-')throw new IOException("Redis "+s);
        if(kind==':')return long.Parse(s,CultureInfo.InvariantCulture);
        int n=int.Parse(s,CultureInfo.InvariantCulture);
        if(n==-1)return null;
        if(n<0 || n>16777216)throw new InvalidDataException("Redis 响应长度错误");
        if(kind=='*'){
            object[] list=new object[n];
            for(int i=0;i<n;i++)list[i]=Reply();
            return list;
        }
        if(kind!='$')throw new InvalidDataException("未知 Redis 类型");
        byte[] buf=new byte[n];
        stream.ReadExactly(buf);
        if(Next()!=13||Next()!=10)throw new InvalidDataException("Redis 二进制响应错误");
        return buf;
    }
    public object Call(params object[] parts) => CallNamed("", parts);
    internal object CallNamed(string operation, params object[] parts) {
        using(var cmd=new MemoryStream()){
            Line(cmd,"*"+parts.Length);
            foreach(object arg in parts){
                var bytes=arg as byte[] ?? Encoding.UTF8.GetBytes(Convert.ToString(arg,CultureInfo.InvariantCulture));
                Line(cmd,"$"+bytes.Length);
                cmd.Write(bytes,0,bytes.Length);
                Line(cmd,"");
            }
            ObjectDisposedException.ThrowIf(disposed, this);
            long start = Environment.TickCount64;
            string phase = "连接";
            try {
                stream ??= Connect();
                phase = "发送";
                cmd.WriteTo(stream);
                phase = "回包";
                return Reply();
            } catch (Exception error) {
                // RESP2 以顺序对应请求。读写失败后不能让迟到的回包被下一条命令（例如离线存档）取走。
                // 原命令可能已执行，向上报告失败，不重发。下一条独立命令另建连接。
                stream?.Dispose();
                stream = null;
                Console.Error.WriteLine("Redis {0} {1} {2}失败，耗时 {3} 毫秒，请求 {4} 字节，已关闭该连接 {5}",
                    parts[0], operation, phase, Environment.TickCount64 - start, cmd.Length, error.Message);
                throw;
            }
        }
    }
}
