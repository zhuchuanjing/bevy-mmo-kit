using System;
using System.Collections.Generic;
using System.IO;
using System.Text;

// 档案以原始字节存取。调用者拥有序列化、权限、键前缀和会话状态。
sealed partial class Redis {
    internal void Release(string key, string token) {
        const string release = "if redis.call('get',KEYS[1])==ARGV[1] then return redis.call('del',KEYS[1]) end return 0";
        CallNamed("释放租约", "EVAL", release, 1, key+":session", token);
    }
    internal bool Holds(string key, string token) {
        return CallNamed("核验租约", "GET", key+":session") is byte[] saved && Encoding.ASCII.GetString(saved)==token;
    }
    internal string Acquire(string key, string operation) {
        const string select=@"if redis.call('exists',KEYS[1])==0 or redis.call('exists',KEYS[1]..':removed')==1 then return 0 end
            return redis.call('set',KEYS[1]..':session',ARGV[1],'EX',15,'NX') and 1 or 0";
        string candidate=Guid.NewGuid().ToString("N");
        try {
            if((long)CallNamed(operation, "EVAL", select, 1, key, candidate)!=1)return null;
        } catch (IOException) {
            if (!Holds(key, candidate)) throw;
        }
        return candidate;
    }

    internal bool SavePair(string operation, string a, string b, string lease, string otherLease,
                           byte[] first, byte[] second, uint now, string nextLease, string otherNextLease) {
        const string settle = @"if redis.call('get',KEYS[1]..':session')~=ARGV[1] or
                redis.call('get',KEYS[2]..':session')~=ARGV[2] then return 0 end
            redis.call('mset',KEYS[1],ARGV[3],KEYS[2],ARGV[4],
                KEYS[1]..':saved',ARGV[5],KEYS[2]..':saved',ARGV[5],
                KEYS[1]..':session',ARGV[6],KEYS[2]..':session',ARGV[7])
            redis.call('expire',KEYS[1]..':session',15)
            redis.call('expire',KEYS[2]..':session',15)
            return 1";
        try {
            if ((long)CallNamed(operation, "EVAL", settle, 2, a, b, lease, otherLease,
                first, second, now, nextLease, otherNextLease) != 1)
                return false;
        } catch (IOException) {
            // 一次读回两份租约。任意一方过期或已重登时，不得将旧副本替换到当前会话。
            if (CallNamed("核验双档租约", "MGET", a+":session", b+":session") is not object[] tokens ||
                tokens.Length != 2 || tokens[0] is not byte[] left || tokens[1] is not byte[] right ||
                Encoding.ASCII.GetString(left) != nextLease || Encoding.ASCII.GetString(right) != otherNextLease)
                throw;
            Console.Error.WriteLine("Redis {0} 双方已核实写入，无需重发", operation);
        }
        return true;
    }

    internal long SaveRecord(string operation, string key, string lease, byte[] record, uint now, bool logout, string next) {
        const string save = @"if redis.call('get',KEYS[1]..':session')~=ARGV[1] then return 0 end
            redis.call('set',KEYS[1],ARGV[2])
            redis.call('set',KEYS[1]..':saved',ARGV[3])
            if ARGV[4]=='1' then redis.call('del',KEYS[1]..':session')
            else redis.call('set',KEYS[1]..':session',ARGV[5],'EX',15) end
            return 1";
        return (long)CallNamed(operation, "EVAL", save, 1, key, lease, record, now, logout ? 1 : 0, next);
    }

    // 原子更新档案与关联收件箱。只有旧值匹配且租约有效时才提交。
    internal int SaveLetter(string operation, string sender, string receiver, string inbox,
                            string lease, byte[] record, uint now, long id, byte[] before, byte[] after,
                            int limit, string nextLease, IEnumerable<long> exempt) {
        const string commit = @"
            if redis.call('get',KEYS[1]..':session')~=ARGV[1] then return 1013 end
            if redis.call('exists',KEYS[2])==0 or redis.call('exists',KEYS[2]..':removed')==1 then return 1000 end
            local old=redis.call('hget',KEYS[3],ARGV[4])
            if ARGV[5]=='' then
                if old then return 1005 end
                if tonumber(ARGV[7])>0 then
                    local normal=redis.call('hlen',KEYS[3])
                    for i=9,#ARGV do normal=normal-redis.call('hexists',KEYS[3],ARGV[i]) end
                    if normal>=tonumber(ARGV[7]) then return 1004 end
                end
            elseif old~=ARGV[5] then return 1003 end
            if ARGV[6]=='' then redis.call('hdel',KEYS[3],ARGV[4])
            else redis.call('hset',KEYS[3],ARGV[4],ARGV[6]) end
            redis.call('mset',KEYS[1],ARGV[2],KEYS[1]..':saved',ARGV[3],KEYS[1]..':session',ARGV[8])
            redis.call('expire',KEYS[1]..':session',15)
            return 0";
        var args = new List<object> { "EVAL", commit, 3, sender, receiver, inbox,
            lease, record, now, id, before, after,
            limit, nextLease };
        // 系统邮件可能在预检后被删除，仅扣除提交时仍存在的系统邮件。
        if (exempt != null) foreach (long entry in exempt) args.Add(entry);
        int status;
        try {
            status = (int)(long)CallNamed(operation, args.ToArray());
        } catch (IOException) {
            if (!Holds(sender, nextLease)) throw;
            Console.Error.WriteLine("Redis {0} 已核实写入，无需重发", operation);
            status = 0;
        }
        return status;
    }
}
