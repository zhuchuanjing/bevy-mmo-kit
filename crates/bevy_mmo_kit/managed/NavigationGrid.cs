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
            ValidateCells($"机关 {track.Index}", track.Cells, track.Base);
        foreach (var group in table.Overlaps)
            ValidateCells($"组合机关 {string.Join(",", group.Tracks)}", group.Cells, group.Base);

        void ValidateCells(string name, int[] cells, byte[] baseline) {
            for (int i = 0; i < cells.Length; i++) {
                int cell = cells[i];
                if ((uint)cell >= data.Length - 8 || !used.Add(cell) || data[8 + cell] != baseline[i])
                    throw new InvalidDataException($"{path} {name} 与原始阻挡不符，格 {cell}");
            }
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
            int Switch, byte[][] CombinedOpen, byte[][] CombinedClose, bool Grouped);
        internal readonly record struct Overlap(int[] Tracks, int[] Cells, byte[] Base, int[][] Axes,
            int[] Widths, int[] States, byte[][] Palette);
        internal readonly Track[] Tracks;
        internal readonly Overlap[] Overlaps;
        internal readonly int Fps;

        internal GateTable(string path, int count) {
            using var file = JsonDocument.Parse(File.ReadAllBytes(path));
            var root = file.RootElement;
            Fps = root.GetProperty("fps").GetInt32();
            var gates = root.GetProperty("gates");
            if (Fps <= 0 || Fps > 240 || gates.GetArrayLength() != count)
                throw new InvalidDataException($"{path} 机关数或帧率无效");
            var groups = root.TryGetProperty("overlaps", out var grouped) ? grouped.EnumerateArray().ToArray() : [];
            var participants = groups.SelectMany(g => g.GetProperty("tracks").Deserialize<int[]>()).ToHashSet();
            Tracks = new Track[count];
            foreach (var gate in gates.EnumerateArray()) {
                int i = gate.GetProperty("index").GetInt32();
                if ((uint)i >= count || Tracks[i].Cells != null)
                    throw new InvalidDataException($"{path} 机关编号重复或越界 {i}");
                int[] cells = gate.GetProperty("cells").Deserialize<int[]>();
                bool geometryOnly = gate.TryGetProperty("extra_objects", out var parts) && parts.GetArrayLength() > 0;
                byte[] Decode(JsonElement e) {
                    byte[] result = Convert.FromHexString(e.GetString());
                    if (result.Length != cells.Length || (result.Length == 0 && !geometryOnly && !participants.Contains(i)))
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
                    control, control >= 0 ? Clip("open", true) : null, control >= 0 ? Clip("close", true) : null,
                    participants.Contains(i));
            }
            Overlaps = groups.Select(ReadOverlap).ToArray();

            Overlap ReadOverlap(JsonElement group) {
                int[] members = group.GetProperty("tracks").Deserialize<int[]>();
                int[] cells = group.GetProperty("cells").Deserialize<int[]>();
                byte[] baseline = Convert.FromHexString(group.GetProperty("base").GetString());
                int[][] axes = group.GetProperty("axes").Deserialize<int[][]>();
                int[] states = group.GetProperty("states").Deserialize<int[]>();
                byte[][] palette = group.GetProperty("palette").EnumerateArray()
                    .Select(row => Convert.FromHexString(row.GetString())).ToArray();
                InvalidDataException Invalid() =>
                    new($"{path} 组合机关 {string.Join(",", members)} 的通行格或状态表无效");
                var geometry = group.TryGetProperty("geometry", out var segments)
                    ? segments.Deserialize<int[][][]>() ?? throw Invalid()
                    : [];
                if (members.Length < 2 || members.Length != axes.Length ||
                    cells.Length == 0 && geometry.Length == 0 || cells.Length != baseline.Length ||
                    geometry.Length != 0 && geometry.Length != palette.Length ||
                    geometry.Any(row => row is not [var walls, var support] || !Segment(walls, 36) || !Segment(support, 44)) ||
                    palette.Any(frame => frame.Length != cells.Length) || states.Any(index => (uint)index >= palette.Length))
                    throw Invalid();
                int[] widths = new int[members.Length];
                int size = 1;
                for (int i = 0; i < members.Length; i++) {
                    int member = members[i];
                    if ((uint)member >= count || i > 0 && members[i - 1] >= member) throw Invalid();
                    var track = Tracks[member];
                    var axis = axes[i];
                    if (track.Switch >= 0 || axis.Length != track.Open.Length + track.Close.Length ||
                        axis.Any(value => (uint)value >= axis.Length)) throw Invalid();
                    int width = axis.Max() + 1;
                    if (axis.Distinct().Count() != width || size > states.Length / width) throw Invalid();
                    widths[i] = width;
                    size *= width;
                }
                if (size != states.Length)
                    throw Invalid();
                return new Overlap(members, cells, baseline, axes, widths, states, palette);
            }

            static bool Segment(int[] segment, int stride) => segment is [>= 0, >= 0] && segment[1] % stride == 0;
        }
    }

    sealed class Playback(GateTable.Track track) {
        internal readonly GateTable.Track Track = track;
        internal bool Opening, Enabled;
        internal byte[][] Frames => Enabled ? (Opening ? Track.CombinedOpen : Track.CombinedClose)
                                            : (Opening ? Track.Open : Track.Close);
        internal int Frame = -1;
        internal long? Started;

        internal bool Apply(byte[] grid, int frame) {
            if (Frame == frame) return false;
            byte[] flags = Frames[frame];
            for (int j = 0; j < flags.Length; ++j) grid[8 + Track.Cells[j]] = flags[j];
            Frame = frame;
            return true;
        }
    }

    readonly GateTable table;
    readonly Playback[] active;
    readonly int[] overlapStates;
    readonly Func<long> clock;

    Navigation(Navigation source, Func<long> now) {
        (map, width, height, portals, table) = (source.map, source.width, source.height, source.portals, source.table);
        data = (byte[])source.data.Clone();
        clock = now;
        active = table.Tracks.Select(t => new Playback(t)).ToArray();
        foreach (var p in active) p.Apply(data, p.Frames.Length - 1);
        overlapStates = table.Overlaps.Length == 0 ? [] : new int[table.Overlaps.Length];
        if (overlapStates.Length > 0) {
            Array.Fill(overlapStates, -1);
            ApplyOverlaps();
        }
    }

    internal Navigation Instance(Func<long> now = null) =>
        table == null ? this : new Navigation(this, now ?? (() => Environment.TickCount64));

    void UpdateFrames(long now) {
        bool changed = false;
        foreach (var p in active) {
            if (p.Started is not long start) continue;
            int last = p.Frames.Length - 1;
            int frame = (int)Math.Min(last, Math.Max(0, now - start) * table.Fps / 1000);
            changed |= p.Apply(data, frame) && p.Track.Grouped;
            if (frame == last) p.Started = null;
        }
        if (changed) ApplyOverlaps();
    }

    void ApplyOverlaps() {
        for (int i = 0; i < table.Overlaps.Length; i++) {
            var group = table.Overlaps[i];
            int index = 0;
            for (int j = 0; j < group.Tracks.Length; j++) {
                var track = active[group.Tracks[j]];
                int frame = track.Frame + (track.Opening ? track.Track.Close.Length : 0);
                index = index * group.Widths[j] + group.Axes[j][frame];
            }
            int state = group.States[index];
            if (overlapStates[i] == state) continue;
            var flags = group.Palette[state];
            for (int j = 0; j < flags.Length; j++) data[8 + group.Cells[j]] = flags[j];
            overlapStates[i] = state;
        }
    }

    internal void ChangeGate(int index, int value) => ChangeGates([(index, value)]);

    internal void ChangeGates(ReadOnlySpan<(int Index, int Value)> changes) {
        if (active == null || changes.IsEmpty) return;
        lock (active) {
            long now = clock();
            UpdateFrames(now);
            bool grouped = false;
            foreach (var (index, value) in changes) {
                if (index < 0) continue;
                if (index >= active.Length) {
                    foreach (var gate in active) {
                        if (gate.Track.Switch != index || gate.Enabled == (value == 1)) continue;
                        // 按当前帧切换组合碰撞，不重置正在播放或已经暂停的主轨。
                        gate.Enabled = value == 1;
                        int frame = gate.Frame;
                        gate.Frame = -1;
                        gate.Apply(data, frame);
                    }
                    continue;
                }
                var p = active[index];
                if (p.Track.Cells.Length == 0 && !p.Track.Grouped) continue;
                if (value == 3) { p.Started = null; continue; }
                p.Started = now;
                p.Opening = value == 1;
                p.Frame = -1;
                p.Apply(data, 0);
                grouped |= p.Track.Grouped;
            }
            if (grouped) ApplyOverlaps();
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
