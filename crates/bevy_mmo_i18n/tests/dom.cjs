const {test} = require("node:test");
const assert = require("node:assert/strict");
const {chromium} = require("playwright");

test("局部变更、重新显示和切换语言都从原文排版", async t => {
    const browser = await chromium.launch({channel:"chrome", headless:true});
    t.after(() => browser.close());
    const page = await browser.newPage();
    await page.route("https://ui.test/**", route => route.request().url().endsWith(".js")
        ? route.fulfill({path:require.resolve("../web/i18n.js"), contentType:"text/javascript"})
        : route.fulfill({contentType:"text/html", body:'<main><b>One</b><i>Two</i><div hidden>Three</div><code>Four</code><textarea>Five</textarea><p contenteditable>Six</p></main>'}));
    await page.goto("https://ui.test/");
    const result = await page.evaluate(async () => {
        const {observeText} = await import("/i18n.js");
        const root = document.querySelector("main");
        const calls = [];
        let prefix = "A";
        const view = observeText([root], text => {calls.push(text); return prefix + text}, "code");
        view.refresh();
        await new Promise(requestAnimationFrame);
        const initial = calls.splice(0);
        root.firstChild.firstChild.data = "New";
        await new Promise(requestAnimationFrame);
        const edited = calls.splice(0);
        prefix = "B";
        view.refresh();
        root.querySelector("div").hidden = false;
        root.insertAdjacentHTML("beforeend","<b>Added</b>");
        await new Promise(requestAnimationFrame);
        view.disconnect();
        root.append("Last");
        await new Promise(requestAnimationFrame);
        return [initial, edited, calls, root.textContent];
    });
    assert.deepEqual(result, [["One","Two"],["New"],["New","Two","Three","Added"],"BNewBTwoBThreeFourFiveSixBAddedLast"]);
});
