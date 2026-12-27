// 用真实 Chrome EditContext 验证跨帧输入。粘贴事件只用内存数据，不读取系统剪贴板。
const assert = require("node:assert/strict");
const {chromium} = require("playwright");

async function test(browser) {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.setContent('<canvas tabindex="0"></canvas>');
    await page.addScriptTag({type: "module", content:
        require("node:fs").readFileSync(require.resolve("./transport.js"), "utf8") +
        "\nconst canvas = document.querySelector('canvas'); canvas.focus(); window.read = createTextInput(canvas);"});
    await page.waitForFunction(() => window.read);
    const read = (field = 7, generation = 1, ime = true) =>
        page.evaluate(([f, g, i]) => window.read(f, 4, 8, g, i), [field, generation, ime]);
    const paste = value => page.evaluate(value => {
        const data = new DataTransfer();
        data.setData("text/plain", value);
        const event = new ClipboardEvent("paste", {clipboardData:data, cancelable:true, bubbles:true});
        document.querySelector("canvas").dispatchEvent(event);
        return event.defaultPrevented;
    }, value);
    assert.equal(await paste("无焦点"), false);
    await read();
    for (const key of ["Control+a", "Meta+a"]) {
        await page.keyboard.press(key);
        assert.equal(await paste("江山"), true);
        assert.deepEqual(await read(), ["all", "", "paste", "江山"]);
        assert.equal(await read(), undefined);
    }
    const session = await page.context().newCDPSession(page);
    await session.send("Input.imeSetComposition", {text:"jiang", selectionStart:5, selectionEnd:5});
    assert.deepEqual(await read(), [true, "jiang"]);
    await session.send("Input.insertText", {text:"江"});
    const changes = await read();
    assert.deepEqual(changes.slice(-4), [true, "", false, "江"]);
    assert.equal(changes.filter(item => item === false).length, 1);
    await paste("旧字段");
    assert.equal(await read(8), undefined);
    await paste("旧实体");
    assert.equal(await read(8, 2), undefined);
    await read(8, 2, false);
    assert.equal(await page.evaluate(() => document.querySelector("canvas").editContext), null);
    assert.equal(await paste("输入"), true);
    assert.deepEqual(await read(8, 2, false), ["paste", "输入"]);
    await read();
    await page.evaluate(() => document.activeElement.blur());
    await read(0);
    assert.equal(await page.evaluate(() => document.activeElement.tagName), "CANVAS");
    await read();
    await page.evaluate(() => {
        const button = document.createElement("button");
        document.body.append(button);
        button.focus();
    });
    await read(0);
    assert.equal(await page.evaluate(() => document.activeElement.tagName), "BUTTON");
    await page.evaluate(() => document.querySelector("canvas").focus());
    await read();
    await paste("离开");
    await page.evaluate(() => dispatchEvent(new Event("pagehide")));
    assert.equal(await read(), undefined);
    await read(0);
    assert.equal(await paste("失焦"), false);
    await page.evaluate(() => window.read(2, 1, 1));
    await page.keyboard.press("Meta+a");
    assert.equal(await paste("旧版"), true);
    assert.deepEqual(await page.evaluate(() => window.read(2, 1, 1)), [false, "旧版"]);
    assert.deepEqual(errors, []);
    console.log("通过全选、粘贴、中文组合、切换字段、实体重用、禁用组合和离开页面。");
}

async function testTouchPassword(browser) {
    const page = await browser.newPage({hasTouch: true, isMobile: true});
    try {
        await page.setContent('<meta name="viewport" content="width=device-width,initial-scale=1"><canvas tabindex="0"></canvas>');
        await page.addScriptTag({type: "module", content:
            require("node:fs").readFileSync(require.resolve("./transport.js"), "utf8") +
            "\nwindow.read = createTextInput(document.querySelector('canvas'));"});
        await page.waitForFunction(() => window.read);
        const proxy = page.locator('input[aria-label="游戏文字输入"]');
        await page.evaluate(() => {
            const canvas = document.querySelector("canvas");
            const outside = document.createElement("button");
            document.body.append(outside);
            window.proxyBlur = [];
            canvas.addEventListener("blur", event => proxyBlur.push(read.isProxyFocus(event.relatedTarget)));
            canvas.focus();
            read(7, 0, 0, 1, true);
            canvas.focus();
            outside.focus();
        });
        assert.deepEqual(await page.evaluate(() => proxyBlur), [true, false]);
        await page.evaluate(() => window.read(7, 0, 0, 1, true));
        assert.equal(await proxy.getAttribute("type"), "text");
        await proxy.focus();
        await page.evaluate(() => {
            window.keys = [];
            for (const type of ["keydown","keyup"]) {
                document.querySelector("canvas").addEventListener(type, e => keys.push([type,e.code]));
            }
        });
        const session = await page.context().newCDPSession(page);
        await session.send("Input.imeSetComposition", {text:"zhou", selectionStart:4, selectionEnd:4});
        assert.deepEqual(await page.evaluate(() => read(7, 0, 0, 1, true)), [true, "zhou"]);
        assert.equal(await proxy.inputValue(), "zhou");
        await proxy.evaluate(input => input.dispatchEvent(new KeyboardEvent("keydown", {code:"Enter", isComposing:true})));
        await session.send("Input.insertText", {text:"舟"});
        await page.keyboard.type("12");
        const edits = await page.evaluate(() => read(7, 0, 0, 1, true));
        assert.deepEqual(edits.slice(-8), [true, "", false, "舟", false, "1", false, "2"]);
        assert.equal(edits.filter(item => item === false).length, 3);
        assert.equal(await proxy.inputValue(), "");
        await session.detach();
        for (const key of ["Enter","Tab","Escape"]) await page.keyboard.press(key);
        assert.deepEqual(await page.evaluate(() => keys),
            ["Enter","Tab","Escape"].flatMap(key => [["keydown",key],["keyup",key]]));
        assert(await proxy.evaluate(input => document.activeElement === input));
        await page.evaluate(() => window.read(8, 0, 0, 1, false));
        assert.equal(await proxy.getAttribute("type"), "password");
        assert.equal(await proxy.evaluate(input => input === document.activeElement), true);
        await page.evaluate(() => {
            const canvas = document.querySelector("canvas");
            canvas.addEventListener("pointerdown", () => canvas.focus());
            canvas.addEventListener("pointerup", () => {
                window.canvasKeptMouseRelease = document.activeElement === canvas;
            });
        });
        await page.locator("canvas").click();
        assert.equal(await page.evaluate(() => canvasKeptMouseRelease), true);
        await page.waitForFunction(() => document.activeElement?.getAttribute("aria-label") === "游戏文字输入");
        await page.keyboard.insertText("sample");
        await page.keyboard.press("Backspace");
        assert.deepEqual(await page.evaluate(() => window.read(8, 0, 0, 1, false)),
            ["paste", "sample", "backspace", ""]);
        assert.equal(await proxy.inputValue(), "");
        await page.evaluate(() => window.read(0, 0, 0, 0, false));
        assert.equal(await page.evaluate(() => document.activeElement.tagName), "CANVAS");
        await page.evaluate(() => {
            read(9, 0, 0, 1, true);
            window.dispatchEvent(new Event("pagehide"));
        });
        assert.notEqual(await page.evaluate(() => document.activeElement.tagName), "CANVAS");
    } finally {
        await page.close();
    }
}

(async () => {
    const browser = await chromium.launch({channel:"chrome", headless:true});
    try {
        await test(browser);
        await testTouchPassword(browser);
    } finally { await browser.close(); }
})().catch(error => {console.error(error); process.exitCode = 1;});
