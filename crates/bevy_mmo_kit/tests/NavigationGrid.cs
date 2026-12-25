using System;
using System.IO;
using System.Text.Json;

internal sealed partial class Navigation {
    const string Library = "unused", MoveSymbol = "move", RaySymbol = "ray";

    static void Main() {
        // 只核对写入寻路层的格子，使用独立测试地图及可控的毫秒时钟。
        int id = Random.Shared.Next(100000, int.MaxValue);
        string grid = Path.Combine(AppContext.BaseDirectory, $"blocking-{id}.bin");
        string path = Path.GetTempFileName();
        bool created = false;
        try {
            using (var writer = new BinaryWriter(File.Open(grid, FileMode.CreateNew))) {
                created = true;
                writer.Write(id);
                writer.Write((ushort)1);
                writer.Write((ushort)1);
                writer.Write(0);
            }
            object Frame(string flags, string alternate) => new { flags, combined = new { flags = alternate } };
            var track = new {
                index = 0, cells = new[] { 0 }, @base = "00", @switch = new { index = 2, objects = new[] { 9 } },
                open = new[] { Frame("00","00"), Frame("01","02"), Frame("03","00") },
                close = new[] { Frame("01","02"), Frame("00","00") }
            };
            File.WriteAllText(path, JsonSerializer.Serialize(new { fps = 10, gates = new[] { track } }));
            long now = 0;
            var template = new Navigation(id, 1, 1, gates: new GateTable(path, 1));
            var room = template.Instance(() => now);
            var other = template.Instance(() => now);
            void Check(int expected) {
                room.UpdateFrames(now);
                if (room.data[8] != expected || other.data[8] != 0)
                    throw new Exception($"组合机关 {now} 毫秒期望 {expected}，实际 {room.data[8]}，另一房间 {other.data[8]}");
            }
            room.ChangeGate(0, 1);
            now = 110;
            Check(1);
            room.ChangeGate(2, 1);
            Check(2);
            now = 210;
            Check(0);
            room.ChangeGate(2, 0);
            Check(3);
            room.ChangeGate(0, 0);
            room.ChangeGate(0, 3);
            now += 200;
            room.ChangeGate(2, 1);
            Check(2);
            CheckOverlap(path, id);
            Console.WriteLine("组合机关中途切换、末帧、暂停、独立动画及独立房间通过");
        } finally {
            File.Delete(path);
            if (created) File.Delete(grid);
        }
    }

    static void CheckOverlap(string path, int id) {
        object Track(int index) => new {
            index, cells = Array.Empty<int>(), @base = "",
            open = new[] { new { flags = "" }, new { flags = "" } },
            close = new[] { new { flags = "" }, new { flags = "" } }
        };
        object Document(int[] states, int cell = 0) => new {
            fps = 10, gates = new[] { Track(0), Track(1) },
            overlaps = new[] {
                new {
                    tracks = new[] { 0, 1 }, cells = new[] { cell }, @base = "00",
                    axes = new[] { new[] { 1, 0, 0, 1 }, new[] { 1, 0, 0, 1 } },
                    states, palette = new[] { "00", "01", "02", "07" }
                }
            }
        };
        File.WriteAllText(path, JsonSerializer.Serialize(Document([0, 1, 2, 3])));
        long now = 0;
        int timeReads = 0;
        var template = new Navigation(id, 1, 1, gates: new GateTable(path, 2));
        long Clock() { timeReads++; return now; }
        var room = template.Instance(Clock);
        var other = template.Instance(() => now);
        void Check(int expected) {
            room.UpdateFrames(now);
            if (room.data[8] != expected || other.data[8] != 0)
                throw new Exception($"双动画 {now} 毫秒期望 {expected}，实际 {room.data[8]}，另一房间 {other.data[8]}");
        }
        Check(0);
        room.ChangeGate(0, 1);
        now = 50;
        room.ChangeGate(1, 1);
        now = 110;
        Check(2);
        room.ChangeGate(0, 3);
        now = 160;
        Check(7);
        room.ChangeGate(0, 0);
        now = 270;
        Check(1);
        int before = timeReads;
        room.ChangeGates([(0, 1), (1, 0)]);
        if (timeReads != before + 1) throw new Exception("同批机关没有共用一次时钟读取");
        now = 380;
        Check(2);
        foreach (var bad in new[] { Document([0, 1, 2]), Document([0, 1, 2, 4]), Document([0, 1, 2, 3], 8) }) {
            File.WriteAllText(path, JsonSerializer.Serialize(bad));
            try {
                _ = new Navigation(id, 1, 1, gates: new GateTable(path, 2));
            } catch (InvalidDataException) {
                continue;
            }
            throw new Exception("组合机关接受了无效状态表或通行格");
        }
    }
}
