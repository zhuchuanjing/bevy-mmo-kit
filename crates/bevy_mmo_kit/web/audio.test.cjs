// 在加载页内启动上下文，避免自动化工具的 evaluate 隐式提供用户激活。
const assert = require("node:assert/strict");
const {chromium} = require("playwright");
const {readFileSync} = require("node:fs");

async function testInterrupted(browser) {
    const page = await browser.newPage();
    try {
        const source = readFileSync(require.resolve("./audio.js"), "utf8");
        await page.route("http://127.0.0.1/interrupted", route => route.fulfill({
            contentType: "text/html",
            body: `<button>继续播放</button><script type="module">
            ${source}
            window.AudioContext = class extends EventTarget {
                state = "interrupted";
                attempts = 0;
                resume() { this.attempts++; return Promise.resolve(); }
                suspend() { this.state = "suspended"; return Promise.resolve(); }
            };
            window.game = new (installAudioGesture())();
            game.resume();
            window.dispatchEvent(new PointerEvent("pointerdown"));
            </script>`,
        }));
        await page.goto("http://127.0.0.1/interrupted");
        await page.waitForFunction(() => window.game);
        assert.equal(await page.evaluate(() => game.attempts), 1);
        await page.getByRole("button").click();
        assert(await page.evaluate(() => game.attempts > 1), "可信输入必须恢复 Safari interrupted 状态");
        const suspended = await page.evaluate(async () => {
            await game.suspend();
            return game.attempts;
        });
        await page.getByRole("button").click();
        assert.equal(await page.evaluate(() => game.attempts), suspended);
    } finally {
        await page.close();
    }
}

async function testStartup(browser) {
    const context = await browser.newContext();
    const origin = "http://127.0.0.1";
    const isolatedHeaders = {
        "Cross-Origin-Opener-Policy": "same-origin",
        "Cross-Origin-Embedder-Policy": "require-corp",
    };
    try {
        await context.route(origin + "/**", async route => {
            const url = new URL(route.request().url());
            if (url.pathname === "/parent") {
                const src = url.searchParams.has("missing-node") ? "/game?missing-node" : "/game";
                return route.fulfill({contentType: "text/html", body: `<iframe src="${src}"></iframe>`});
            }
            if (url.pathname === "/game") {
                const missingNode = url.searchParams.has("missing-node");
                return route.fulfill({
                    headers: isolatedHeaders,
                    contentType: "text/html",
                    body: `<canvas id="game"></canvas><section><canvas id="cover"></canvas></section>
                        <div id="stage"><p></p><progress></progress></div>
                        <script type="module">
                        import {createPage} from "/page.js";
                        ${missingNode ? 'Object.defineProperty(window, "AudioWorkletNode", {value: undefined});' : ''}
                        createPage({requireAudioWorklet: true}).start(() => {});
                        </script>`,
                });
            }
            if (url.pathname === "/manifest.idx") {
                const body = require("node:child_process").execFileSync("python3", ["-c",
                    "from resource_index import encode_index; import sys; sys.stdout.buffer.write(encode_index(dict(files=[],stages={}),low=False))"],
                    {cwd: __dirname + "/../tools"});
                return route.fulfill({contentType: "application/octet-stream", body});
            }
            if (["/resource-index.js", "/page.js", "/transport.js", "/audio.js", "/audio-mixer.js"].includes(url.pathname)) {
                return route.fulfill({contentType: "text/javascript", body: readFileSync(__dirname + url.pathname)});
            }
            if (url.pathname === "/real-backend.js") {
                return route.fulfill({contentType: "text/javascript", body: readFileSync(__dirname + "/backend.js")});
            }
            if (url.pathname === "/backend.js") {
                return route.fulfill({contentType: "text/javascript", body: `
                    export * from "/real-backend.js";
                    export async function detectBackend() { return {reason: "测试未启用图形后端"}; }
                    export async function diagnose() { return []; }
                    export const compileModule = () => {}, forcedBackend = () => {},
                        rememberBackend = () => {}, wasmName = () => {};`});
            }
            return route.fulfill({json: {}});
        });

        const page = await context.newPage();
        await page.goto(origin + "/parent");
        const frame = page.frameLocator("iframe");
        const embedded = frame.locator("#diag-text");
        await page.frame({url: /\/game$/}).waitForFunction(() =>
            document.querySelector("#diag-text")?.value.includes("测试未启用图形后端"));
        assert.match(await embedded.inputValue(), /打开方式：嵌入页面/);
        assert.match(await embedded.inputValue(), /音频传输：可转移缓冲区 AudioWorklet/);
        assert.match(await embedded.inputValue(), /跨源隔离=无，SharedArrayBuffer=无/);

        const direct = await context.newPage();
        await direct.goto(origin + "/game");
        const directReport = direct.locator("#diag-text");
        await direct.waitForFunction(() => document.querySelector("#diag-text")?.value.includes("测试未启用图形后端"));
        assert.match(await directReport.inputValue(), /音频传输：共享缓冲区 AudioWorklet/);
        assert.equal(await direct.evaluate(() => crossOriginIsolated), true);

        await page.goto(origin + "/parent?missing-node");
        const independent = frame.getByRole("link", {name: "在新标签页打开游戏"});
        await independent.waitFor();
        assert.equal(await independent.getAttribute("target"), "_blank");
        assert.match(await embedded.inputValue(), /独立音频线程不可用，缺少 AudioWorkletNode。/);
    } finally {
        await context.close();
    }
}

async function test(browser, input) {
    const page = await browser.newPage({hasTouch: input === "touch"});
    const errors = [];
    page.on("pageerror", e => errors.push(e.message));
    const js = readFileSync(require.resolve("./audio.js"), "utf8");
    await page.route("http://127.0.0.1/audio-test", route => route.fulfill({
        contentType: "text/html",
        body: `<canvas tabindex=0></canvas><script type="module">
        ${js}
        const Native = window.AudioContext;
        const original = Native.prototype.resume;
        const Game = installAudioGesture();
        const game = new Game(), paused = new Game(), idle = new Game(), other = new Native();
        const gain = game.createGain();
        gain.gain.value = 0;
        window.states = () => [game.state, paused.state, idle.state, other.state, gain.gain.value,
            Native === window.AudioContext && original === Native.prototype.resume];
        window.game = game;
        game.resume();
        paused.resume();
        paused.suspend();
        window.dispatchEvent(new PointerEvent('pointerdown'));
        window.dispatchEvent(new KeyboardEvent('keydown',{key:'a'}));
        </script>`
    }));
    await page.goto("http://127.0.0.1/audio-test");
    const cdp = await page.context().newCDPSession(page);
    const states = async () => (await cdp.send("Runtime.evaluate", {
        expression: "states()", returnByValue: true, userGesture: false
    })).result.value;
    const initial = ["suspended", "suspended", "suspended", "suspended", 0, true];
    assert.deepEqual(await states(), initial);
    if (input === "mouse") await page.mouse.click(40, 40);
    if (input === "touch") await page.touchscreen.tap(40, 40);
    if (input === "keyboard") await page.keyboard.press("Enter");
    await page.waitForFunction(() => game.state === "running", null, {timeout: 4000});
    assert.deepEqual(await states(), ["running", ...initial.slice(1)]);
    await page.evaluate(async () => {
        window.ended = 0;
        const source = game.createBufferSource();
        source.buffer = game.createBuffer(1, 512, game.sampleRate);
        source.connect(game.destination);
        const done = new Promise(resolve => source.addEventListener("ended", () => { ended++; resolve(); }));
        source.start();
        await done;
        window.tail = [game.createBufferSource(), game.createBufferSource()];
        for (const node of tail) node.addEventListener("ended", () => ended++);
    });
    assert.equal(await page.evaluate(() => ended), 1);
    await page.evaluate(() => game.suspend());
    await page.mouse.click(40, 40);
    assert.deepEqual(await states(), initial);
    await page.evaluate(async () => {
        await game.close();
        for (const node of tail) node.dispatchEvent(new Event("ended"));
    });
    assert.equal(await page.evaluate(() => ended), 1);
    await page.keyboard.press("Enter");
    assert.deepEqual(await states(), ["closed", ...initial.slice(1)]);
    assert.deepEqual(errors, []);
    await page.close();
    console.log(input, "OK");
}

(async () => {
    const browser = await chromium.launch({channel:"chrome", headless:true,
        args:["--autoplay-policy=document-user-activation-required"]});
    try {
        for (const input of ["mouse", "keyboard", "touch"]) await test(browser, input);
        await testStartup(browser);
        await testInterrupted(browser);
    } finally { await browser.close(); }
})().catch(error => {console.error(error); process.exitCode = 1;});
