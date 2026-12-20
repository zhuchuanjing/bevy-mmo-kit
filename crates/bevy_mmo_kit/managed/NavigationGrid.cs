using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Runtime.InteropServices;

// 两端共用 Rust 半米格，原生调用期间保持当前帧不变。
internal sealed partial class Navigation {
    readonly byte[] data;
    readonly int map, width, height;
    readonly bool portals;

    [DllImport(Library, EntryPoint = MoveSymbol, CallingConvention = CallingConvention.Cdecl)]
    static extern int Move([In] byte[] data, int length, int map, int width, int height, int mesh,
        float x, float y, float tx, float ty, float distance, out float nx, out float ny);

    internal enum NpcRayResult { Invalid, Direct, Clipped, Unreachable }

    [DllImport(Library, EntryPoint = RaySymbol, CallingConvention = CallingConvention.Cdecl)]
    static extern NpcRayResult ClipRay([In] byte[] data, int length, int map, int width, int height,
        float x, float y, float tx, float ty, out float nx, out float ny);

    // 只走原版 NPC 直线，遇阻不改道。原版落点被当前网格拒绝时显式返回 Unreachable。
    internal NpcRayResult ClipNpcRay(float x, float y, float tx, float ty, out float nx, out float ny) {
        if (active == null) return ClipRay(data, data.Length, map, width, height, x, y, tx, ty, out nx, out ny);
        lock (active) {
            UpdateFrames(clock());
            return ClipRay(data, data.Length, map, width, height, x, y, tx, ty, out nx, out ny);
        }
    }

    internal Navigation(int id, int width, int height, bool portals = false, GateTable gates = null) {
        (map, this.width, this.height, this.portals) = (id, width, height, portals);
        string path = Path.Combine(AppContext.BaseDirectory, $"blocking-{id}.bin");
        data = File.ReadAllBytes(path);
        if (width <= 0 || height <= 0 || data.Length != 8 + 4L * width * height ||
            BitConverter.ToInt32(data) != map || BitConverter.ToUInt16(data, 4) != width ||
            BitConverter.ToUInt16(data, 6) != height)
            throw new InvalidDataException($"{path} 长度 {data.Length} 或图号、尺寸与地图 {id} {width}×{height} 不符");
        table = gates;
        if (table == null) return;
        var used = new System.Collections.Generic.HashSet<int>();
        foreach (var track in table.Tracks)
            for (int i = 0; i < track.Cells.Length; i++) {
                int cell = track.Cells[i];
                if ((uint)cell >= data.Length - 8 || !used.Add(cell) || data[8 + cell] != track.Base[i])
                    throw new InvalidDataException($"{path} 机关 {track.Index} 与原始阻挡不符，格 {cell}");
            }
    }

    internal bool CanReach(float x, float y, float tx, float ty, bool npc = false) =>
        Walk(portals || npc ? 1 : 0, x, y, tx, ty, 0, out _, out _);

    internal bool Advance(float x, float y, float tx, float ty, float distance, out float nx, out float ny) {
        nx = x;
        ny = y;
        return distance > 0 && Walk(1, x, y, tx, ty, distance, out nx, out ny);
    }

    // 不同房间共用只读帧表。每个有机关的实例独占通行格、播放时钟和锁。
    internal int Map => map;
    internal sealed class GateTable {
        internal readonly record struct Track(int Index, int[] Cells, byte[] Base, byte[][] Open, byte[][] Close,
            int Switch, byte[][] CombinedOpen, byte[][] CombinedClose);
        internal readonly Track[] Tracks;
        internal readonly int Fps;

        internal GateTable(string path, int count) {
            using var file = JsonDocument.Parse(File.ReadAllBytes(path));
            var root = file.RootElement;
            Fps = root.GetProperty("fps").GetInt32();
            var gates = root.GetProperty("gates");
            if (Fps <= 0 || Fps > 240 || gates.GetArrayLength() != count)
                throw new InvalidDataException($"{path} 机关数或帧率无效");
            Tracks = new Track[count];
            foreach (var gate in gates.EnumerateArray()) {
                int i = gate.GetProperty("index").GetInt32();
                if ((uint)i >= count || Tracks[i].Cells != null)
                    throw new InvalidDataException($"{path} 机关编号重复或越界 {i}");
                int[] cells = gate.GetProperty("cells").Deserialize<int[]>();
                bool geometryOnly = cells.Length == 0 && gate.TryGetProperty("extra_objects", out var parts) && parts.GetArrayLength() > 0;
                byte[] Decode(JsonElement e) {
                    byte[] result = Convert.FromHexString(e.GetString());
                    if (result.Length != cells.Length || (result.Length == 0 && !geometryOnly))
                        throw new InvalidDataException($"{path} 机关 {i} 通行格数不符");
                    return result;
                }
                int control = -1;
                if (gate.TryGetProperty("switch", out var toggle)) {
                    control = toggle.GetProperty("index").GetInt32();
                    if (control < count) throw new InvalidDataException($"{path} 机关 {i} 组合开关与主轨冲突");
                }
                byte[][] Clip(string name, bool combined = false) {
                    var frames = gate.GetProperty(name);
                    if (frames.GetArrayLength() < 2) throw new InvalidDataException($"{path} 机关 {i} 缺少 {name} 帧");
                    return frames.EnumerateArray().Select(f => {
                        if (f.TryGetProperty("combined", out var alternate) != (control >= 0))
                            throw new InvalidDataException($"{path} 机关 {i} 组合帧与开关不匹配");
                        return Decode((combined ? alternate : f).GetProperty("flags"));
                    }).ToArray();
                }
                Tracks[i] = new Track(i, cells, Decode(gate.GetProperty("base")), Clip("open"), Clip("close"),
                    control, control >= 0 ? Clip("open", true) : null, control >= 0 ? Clip("close", true) : null);
            }
        }
    }

    sealed class Playback(GateTable.Track track) {
        internal readonly GateTable.Track Track = track;
        internal bool Opening, Enabled;
        internal byte[][] Frames => Enabled ? (Opening ? Track.CombinedOpen : Track.CombinedClose)
                                            : (Opening ? Track.Open : Track.Close);
        internal int Frame = -1;
        internal long? Started;

        internal void Apply(byte[] grid, int frame) {
            if (Frame == frame) return;
            byte[] flags = Frames[frame];
            for (int j = 0; j < flags.Length; ++j) grid[8 + Track.Cells[j]] = flags[j];
            Frame = frame;
        }
    }

    readonly GateTable table;
    readonly Playback[] active;
    readonly Func<long> clock;

    Navigation(Navigation source, Func<long> now) {
        (map, width, height, portals, table) = (source.map, source.width, source.height, source.portals, source.table);
        data = (byte[])source.data.Clone();
        clock = now;
        active = table.Tracks.Select(t => new Playback(t)).ToArray();
        foreach (var p in active) p.Apply(data, p.Frames.Length - 1);
    }

    internal Navigation Instance(Func<long> now = null) =>
        table == null ? this : new Navigation(this, now ?? (() => Environment.TickCount64));

    void UpdateFrames(long now) {
        foreach (var p in active) {
            if (p.Started is not long start) continue;
            int last = p.Frames.Length - 1;
            int frame = (int)Math.Min(last, Math.Max(0, now - start) * table.Fps / 1000);
            p.Apply(data, frame);
            if (frame == last) p.Started = null;
        }
    }

    internal void ChangeGate(int index, int value) {
        if (active == null || index < 0) return;
        lock (active) {
            long now = clock();
            UpdateFrames(now);
            if (index >= active.Length) {
                foreach (var gate in active) {
                    if (gate.Track.Switch != index || gate.Enabled == (value == 1)) continue;
                    // 按当前帧切换组合碰撞，不重置正在播放或已经暂停的主轨。
                    gate.Enabled = value == 1;
                    int frame = gate.Frame;
                    gate.Frame = -1;
                    gate.Apply(data, frame);
                }
                return;
            }
            var p = active[index];
            if (p.Track.Cells.Length == 0) return;
            if (value == 3) { p.Started = null; return; }
            p.Started = now;
            p.Opening = value == 1;
            p.Frame = -1;
            p.Apply(data, 0);
        }
    }

    // 在固定的一帧内完成整次寻路。普通场景不分配额外网格，也不进入锁。
    bool Walk(int mesh, float x, float y, float tx, float ty, float distance, out float nx, out float ny) {
        if (active == null)
            return Move(data, data.Length, map, width, height, mesh, x, y, tx, ty, distance, out nx, out ny) == 1;
        lock (active) {
            UpdateFrames(clock());
            return Move(data, data.Length, map, width, height, mesh, x, y, tx, ty, distance, out nx, out ny) == 1;
        }
    }
}
