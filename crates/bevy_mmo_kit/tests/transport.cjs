// Chrome 连接原生 .NET 的 GameSocket，验证断线前的末包和持续积压的队列。
const assert = require("node:assert/strict");
const fs = require("node:fs");
const {spawn} = require("node:child_process");
const {once} = require("node:events");
const path = require("node:path");
const {chromium} = require("playwright");

async function verifyOrigins(port) {
    const url = "ws://127.0.0.1:" + port + "/game";
    for (const [origin, app, cookie] of [["testapp://runtime",1,0], ["https://game.example",0,1], [null,0,1]]) {
        const headers = {Cookie:"test_session=sample"};
        if (origin) headers.Origin = origin;
        const result = await new Promise((resolve, reject) => {
            const ws = new WebSocket(url, {headers});
            ws.binaryType = "arraybuffer";
            ws.onopen = () => ws.send(new Uint8Array([5,0,6,0,0]));
            ws.onmessage = e => resolve([...new Uint8Array(e.data)]);
            ws.onerror = reject;
            ws.onclose = () => reject(Error("来源测试未收到回应"));
        });
        assert.deepEqual(result, [6,0,6,0,app,cookie], origin);
    }
    for (const origin of ["testapp://runtime/", "testapp://RUNTIME", "testapp://other", "https://other.example"]) {
        const status = await new Promise((resolve, reject) => {
            const req = require("node:http").get(url.replace("ws:", "http:"), {headers:{
                Origin:origin, Connection:"Upgrade", Upgrade:"websocket", "Sec-WebSocket-Version":"13",
                "Sec-WebSocket-Key":require("node:crypto").randomBytes(16).toString("base64")
            }}, res => { res.resume(); resolve(res.statusCode); });
            req.on("upgrade", (res, socket) => { socket.destroy(); resolve(res.statusCode); });
            req.on("error", reject);
        });
        assert.equal(status, 403, origin);
    }
    console.log("应用来源精确匹配、网页来源检查与会话隔离通过");
}

async function verify(browser, port) {
    const page = await browser.newPage();
    const errors = [];
    page.on("console", e => {if (e.text().startsWith("关闭帧") || e.type() === "error") console.log(e.text());});
    page.on("websocket", ws => {
        ws.on("socketerror", e => console.error(e));
        let seen = 0;
        ws.on("framereceived", () => seen++);
        ws.on("close", () => console.log(ws.url(), "收到消息数", seen));
    });
    page.on("pageerror", e => errors.push(e.message));
    const site = require("node:http").createServer((req, res) => {
        res.writeHead(200, {"Content-Type":"text/html"});
        res.end('<link rel="icon" href="data:,"><canvas></canvas>');
    });
    site.listen(0,"127.0.0.1");
    await once(site, "listening");
    try {
        await page.goto("http://127.0.0.1:" + site.address().port + "/");
    } finally { site.close(); }
    const source = fs.readFileSync(path.resolve(__dirname, "../web/transport.js"), "utf8");
    await page.addScriptTag({type:"module", content:source + `
        window.client = createTransport(link => window.current = link);
        window.usingEndpoint = endpoint => createTransport(link => window.current = link, () => endpoint);
        window.send = (id,type,seq=0) => client.write(id, new Uint8Array([5,0,type,0,seq]));
        window.waitClosed = () => new Promise(resolve => current.ws.addEventListener("close", e => {console.log("关闭帧", e.code, e.wasClean);resolve(e.wasClean);}, {once:true}));
    `});
    await page.waitForFunction(() => window.client);
    const addresses = await page.evaluate(async port => {
        const url = "ws://127.0.0.1:" + port + "/game";
        const custom = usingEndpoint(url);
        const seen = [];
        for (const [transport, address] of [[client, port], [client, client.game_endpoint(port)],
                                            [custom, 1], [custom, custom.game_endpoint(1)]]) {
            const id = await transport.connect(address);
            transport.write(id, new Uint8Array([5,0,3,0,0]));
            seen.push(current.ws.url);
            if (!await waitClosed()) throw Error("地址测试握手失败");
            transport.close(id);
        }
        return seen;
    }, port);
    assert.deepEqual(addresses, Array(4).fill("ws://127.0.0.1:" + port + "/game"));

    const final = await page.evaluate(async port => {
        const id = await client.connect(port);
        send(id,1);
        if (!await waitClosed()) throw Error("远端关闭握手失败");
        const packets = [];
        for (let n = 0; n < 2; n++) {
            await client.wait(id);
            packets.push([...client.read(id)]);
        }
        let stopped = 0;
        try { client.read(id); } catch { stopped++; }
        try { await client.wait(id); } catch { stopped++; }
        try { send(id,2); } catch { stopped++; }
        client.close(id);
        return {packets, stopped};
    }, port);
    assert.deepEqual(final, {packets:[[6,0,203,0,8,1],[6,0,1,0,8,2]], stopped:3});

    const pending = await page.evaluate(async port => {
        const id = await client.connect(port);
        send(id,5);
        if (!await waitClosed()) throw Error("异步接收等待中关闭失败");
        const tail = [...client.read(id)];
        client.close(id);
        return tail;
    }, port);
    assert.deepEqual(pending,[6,0,8,0,8,5]);

    const queued = await page.evaluate(async port => {
        const id = await client.connect(port);
        // 每轮留一个未读消息，让后续业务包与前一轮连续交错。
        const frames = 40;
        let maxStorage = 0;
        for (let n = 0; n < frames; n++) {
            send(id,2,n);
            const end = performance.now()+8000;
            while (current.queue.length-current.head < 128+(n>0)) {
                if (performance.now()>end) throw Error("接收批次超时 " + n);
                await new Promise(resolve => setTimeout(resolve, 5));
            }
            maxStorage = Math.max(maxStorage, current.queue.length);
            for (let i = n ? -1 : 0; i < 127; i++) {
                const data = client.read(id);
                if (data[4] !== (i < 0 ? n-1 : n) || data[5] !== (i < 0 ? 127 : i)) {
                    throw Error("消息乱序 " + n + "/" + i);
                }
            }
        }
        const last = [...client.read(id)];
        const empty = client.read(id) === undefined;
        const waiting = client.wait(id).then(() => false, () => true);
        send(id,3);
        const ended = await waiting;
        client.close(id);
        return {maxStorage,last,empty,ended};
    }, port);
    assert.deepEqual(queued.last,[6,0,8,0,39,127]);
    assert(queued.empty && queued.ended);
    assert(queued.maxStorage <= 4096, "历史已读包未释放 " + queued.maxStorage);
    console.log("末包与断线顺序正确，5120 个连续消息按序读出，数组最大长度",queued.maxStorage);
    const cancellation = await page.evaluate(async port => {
        const first = await client.connect(port);
        const second = await client.connect(port);
        const stopped = id => client.wait(id).then(() => false, () => true);
        send(first,4);
        const firstClosed = waitClosed();
        const closing = stopped(first);
        client.close(first);
        send(second, 1);
        await client.wait(second);
        const firstRead = [...client.read(second)];
        await client.wait(second);
        const secondRead = [...client.read(second)];
        client.close(second);

        const last = await client.connect(port);
        send(last,4);
        const lastClosed = waitClosed();
        const leaving = stopped(last);
        window.dispatchEvent(new Event("pagehide"));
        if (!await firstClosed || !await lastClosed) throw Error("本地关闭握手失败");
        return [await closing,firstRead,secondRead,await leaving];
    }, port);
    assert.deepEqual(cancellation, [true,[6,0,203,0,8,1],[6,0,1,0,8,2],true]);
    console.log("主动断开、并发连接隔离、离开页面时取消等待均通过");
    assert.deepEqual(errors, []);
    await page.close();
}

(async () => {
    const server = spawn(process.env.DOTNET || "dotnet", [
        path.resolve(__dirname,"bin/Release/net11.0/Transport.dll")
    ], {stdio:["ignore","pipe","inherit"]});
    let browser;
    try {
        const port = await new Promise((resolve,reject) => {
            server.once("error", reject);
            server.once("exit", code => reject(Error("回环服务异常退出 " + code)));
            server.stdout.on("data", bytes => {
                console.log(bytes.toString().trim());
                const match = /127\.0\.0\.1:(\d+)\/game/.exec(bytes.toString());
                if (match) resolve(+match[1]);
            });
        });
        await verifyOrigins(port);
        browser = await chromium.launch({channel:"chrome",headless:true});
        await verify(browser, port);
    } finally {
        if (server.pid && server.exitCode === null) {
            const done = once(server,"exit");
            server.kill();
            await done;
        }
        await browser?.close();
    }
})().catch(e => {console.error(e); process.exitCode = 1;});
