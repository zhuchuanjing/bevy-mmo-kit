// 在加载页内启动上下文，避免自动化工具的 evaluate 隐式提供用户激活。
const assert = require("node:assert/strict");
const {chromium} = require("playwright");
const {readFileSync} = require("node:fs");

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
                const src = url.searchParams.has("port") ? "/game?port" : "/game";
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
                        createPage({requireAudioWorklet: true, allowPortAudio: ${url.searchParams.has("port")}}).start(() => {});
                        </script>`,
                });
            }
            if (["/page.js", "/transport.js"].includes(url.pathname)) {
                return route.fulfill({contentType: "text/javascript", body: readFileSync(__dirname + url.pathname)});
            }
            if (url.pathname === "/backend.js") {
                return route.fulfill({contentType: "text/javascript", body: `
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
        const independent = frame.getByRole("link", {name: "在新标签页打开游戏"});
        await independent.waitFor();
        const embeddedReport = await frame.locator("#diag-text").inputValue();
        assert.match(embeddedReport, /打开方式：嵌入页面/);
        assert.match(embeddedReport, /跨源隔离=无，SharedArrayBuffer=无/);
        assert.equal(await independent.getAttribute("target"), "_blank");
        const direct = await context.newPage();
        await direct.goto(await independent.getAttribute("href"));
        const directReport = direct.locator("#diag-text");
        await direct.waitForFunction(() => document.querySelector("#diag-text")?.value.includes("已进入登录场景"));
        assert.match(await directReport.inputValue(), /探测图形后端与读取资源清单/);
        assert.equal(await direct.evaluate(() => crossOriginIsolated), true);

        await direct.goto(origin + "/game?missing-node");
        await direct.waitForFunction(() => document.querySelector("#diag-text")?.value.includes("已进入登录场景"));
        const missing = await directReport.inputValue();
        assert.match(missing, /独立音频线程不可用，缺少 AudioWorkletNode。/);
        assert.match(missing, /打开方式：独立页面/);
        assert.match(missing, /跨源隔离=有，SharedArrayBuffer=有/);

        await page.goto(origin + "/parent?port");
        const portReport = frame.locator("#diag-text");
        await portReport.waitFor();
        await page.frame({url: /\/game\?port$/}).waitForFunction(() =>
            document.querySelector("#diag-text")?.value.includes("测试未启用图形后端"));
        const port = await portReport.inputValue();
        assert.match(port, /跨源隔离=无，SharedArrayBuffer=无/);
        assert.match(port, /音频输出：消息缓冲 AudioWorklet/);
        assert.match(port, /探测图形后端与读取资源清单/);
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
    } finally { await browser.close(); }
})().catch(error => {console.error(error); process.exitCode = 1;});
