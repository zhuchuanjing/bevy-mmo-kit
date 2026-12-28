const {test} = require("node:test");
const assert = require("node:assert/strict");
const {createHash} = require("node:crypto");
const kit = import("./backend.js");
const digest = data => createHash("sha256").update(data).digest("hex");

test("复用同目录阻挡，释放含重复数据的包，保持逻辑编号和别名", async () => {
    const {AssetCache} = await kit;
    const cache = new AssetCache();
    const key = id => "area/blocking-" + id + ".bin";
    const grid = id => Uint8Array.of(id, 0, 0, 0, 1, 0, 1, 0, 8);
    cache.put(key(1), grid(1));
    const pack = Uint8Array.of(5, ...grid(2), 7);
    cache.unpack("mixed", pack, [["a",0,1],[key(2),1,9],["b",10,1],["alias",10,1]]);
    assert.equal(cache.files.get(key(1)), cache.files.get(key(2)));
    assert.equal(cache.get("b"), cache.get("alias"));
    assert.deepEqual(cache.get("a"), Uint8Array.of(5));
    assert.ok([...cache.files.values()].every(v => v.buffer !== pack.buffer));
    cache.get(key(2))[8] = 0;
    assert.deepEqual(cache.get(key(2)), grid(2));
    assert.deepEqual(cache.get(key(1)), grid(1));
    assert.equal(cache.put("other/blocking-3.bin", grid(3)), false);
    assert.equal(cache.put(key(4), grid(3)), false);
    const other = grid(5);
    other[8]++;
    assert.equal(cache.put(key(5), other), false);
    assert.throws(() => cache.unpack("bad", pack, [["broken",0,4]]), /长度/);
    assert.equal(cache.get("broken"), undefined);
    cache.unpack("plain", pack, [["plain",0,11]]);
    assert.equal(cache.get("plain").buffer, pack.buffer);
});

test("限制跨组并发，同一请求及重试合并，失败后可重新下载", async () => {
    const {createAssetLoader} = await kit;
    let active = 0, peak = 0, calls = 0;
    const download = createAssetLoader({concurrency:2, attempts:2, fetch:async () => {
        calls++;
        peak = Math.max(peak, ++active);
        await new Promise(setImmediate);
        active--;
        return new Response("ok");
    }});
    const first = download("a", {size:3});
    assert.equal(first, download("a", {size:3}));
    await assert.rejects(first, /长度/);
    await Promise.all(["a","b","c","c"].map(url => download(url, {size:2})));
    assert.equal(peak, 2);
    assert.equal(calls, 5);
    await assert.rejects(download("a", {sha256:digest("xx")}), /摘要/);
});

test("无字节到达时中止，下一次请求可完成", async () => {
    const {createAssetLoader} = await kit;
    let calls = 0;
    const download = createAssetLoader({stallMs:15, fetch:async (url,{signal}) =>
        ++calls === 1 ? new Response(new ReadableStream({start(c) {
            c.enqueue(Uint8Array.of(1));
            signal.addEventListener("abort", () => c.error(signal.reason));
        }})) : new Response("x")});
    assert.deepEqual(await download("test"), Uint8Array.of(120));
    assert.equal(calls, 2);
});

test("独立入口校验整包、分件和单件，拒绝错位的索引", async () => {
    const {createAssetLoader, loadDigestBatches} = await kit;
    const name = "batches/" + digest("ab") + ".bin";
    const index = {files:["a","b","c"].map(x => [digest(x),1]), web_batches:{[name]:[[0,1]]}};
    const download = createAssetLoader({fetch:async url => new Response(url === "/"+name ? "ab" : "c")});
    const result = await loadDigestBatches(index, download);
    for (const key of "abc") assert.equal(digest(result.get(digest(key))), digest(key));
    index.web_batches[name] = [[1,0]];
    await assert.rejects(loadDigestBatches(index, download), /摘要/);
});
