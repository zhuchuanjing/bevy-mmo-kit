// 在加载页内启动上下文，避免自动化工具的 evaluate 隐式提供用户激活。
const assert = require("node:assert/strict");
const {chromium} = require("playwright");
const {readFileSync} = require("node:fs");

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
    } finally { await browser.close(); }
})().catch(error => {console.error(error); process.exitCode = 1;});
