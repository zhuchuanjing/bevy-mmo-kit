using System;

static class Records {
    static void Check(bool value, string field) {
        if (!value) throw new Exception($"档案事务校验失败 {field}");
    }

    static void Main(string[] args) {
        using var db = new Redis(args[0]);
        string prefix = Guid.NewGuid().ToString("N") + ":";
        string key = prefix + "1";
        byte[] data = { 0, 255, 42 };
        Redis.Creation Create(int id, string name, uint now, bool release = true) =>
            db.CreateRecord("创建档案", prefix+"names", prefix+"index", prefix, name, id, data, now, 1, release, 5);
        bool Remove(bool removed, uint now) => db.SetRemoved("改变状态", key, removed, now, 5);

        Check(Create(1, "甲", 100)==Redis.Creation.Created, "首次写入");
        Check(Create(2, "甲", 101)==Redis.Creation.NameTaken, "重名");
        Check(Create(2, "乙", 101)==Redis.Creation.Full, "容量");
        var lease = db.Acquire(key, "取得租约");
        Check(lease!=null && !Remove(true, 101), "租约保护");
        Redis.Delivery Save(string token, string destination, byte[] before, string next) =>
            db.SaveLetter("提交收件箱", key, destination, key+":inbox", token, data, 101,
                1, before, data, 1, next, null);
        Check(Save("old", key, [], "bad")==Redis.Delivery.LostLease, "过期租约");
        Check(Save(lease, prefix+"2", [], "bad")==Redis.Delivery.MissingReceiver, "收件人不存在");
        Check(Save(lease, key, [], "new")==Redis.Delivery.Saved, "写信");
        Check(Save("new", key, [], "bad")==Redis.Delivery.Duplicate, "重复写信");
        Check(Save("new", key, [1], "bad")==Redis.Delivery.Changed, "原件不匹配");
        db.Release(key, "new");
        Check(Remove(true, 102) && !Remove(true, 103), "重复删除");
        Check(db.Acquire(key, "已删除")==null, "已删除不可登入");
        Check(Remove(false, 106) && Remove(true, 108), "到期前恢复");
        Check(Create(2, "乙", 112)==Redis.Creation.Full, "仍可恢复");
        Check(!Remove(false, 113), "到期不可恢复");
        Check(Create(2, "乙", 113, false)==Redis.Creation.Full, "保留已删除名额");
        Check(Create(1, "乙", 113)==Redis.Creation.Exists, "不可覆盖旧档");
        Check(Create(2, "乙", 113)==Redis.Creation.Created, "释放名额");
        Check(((byte[])db.Call("GET", key)).AsSpan().SequenceEqual(data), "旧档字节");
        Console.WriteLine("档案、租约、收件箱、容量与恢复边界通过");
    }
}
