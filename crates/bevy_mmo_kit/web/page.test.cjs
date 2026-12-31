// 用最小压缩封面和空 Wasm 执行真实加载器，核对两种资源入口的去重与缓存。
const {chromium} = require("playwright");
const assert = require("node:assert/strict");
const {test} = require("node:test");

for (const binary of [false, true]) test((binary ? "二进制" : "JSON") + " 清单分包到达即解包，阶段下载与按需读取共享请求", async t => {
    const browser = await chromium.launch({channel:"chrome", headless:true});
    t.after(() => browser.close());
    const page = await browser.newPage();
    await page.route("https://loader.test/**", route => {
        const path = new URL(route.request().url()).pathname.slice(1);
        if (!path) return route.fulfill({contentType:"text/html",body:
            '<main><canvas id="game"></canvas></main><section><canvas id="cover"></canvas></section><div id="stage"><p></p><progress></progress></div>'});
        if (path.endsWith(".js")) return route.fulfill({contentType:"text/javascript",path:__dirname+"/"+path});
        if (path.endsWith(".wasm")) return route.fulfill({contentType:"application/wasm",body:Buffer.from([0,97,115,109,1,0,0,0])});
        if (path === (binary ? "manifest.idx" : "manifest.json")) {
            const files = [["a",1],["b",2],["bc/ui.ktx2",2],["astc/ui.ktx2",2],["cover",120]];
            const json = {cover:"cover", files, web_batches:{packed:[[0,1]]},
                stages:{cover:[["cover",120]], login:files.slice(0,2), ui:files.slice(2,4)}};
            if (!binary) return route.fulfill({json});
            const body = require("node:child_process").execFileSync("python3", ["-c",
                "from resource_index import encode_index; import sys,json; sys.stdout.buffer.write(encode_index(json.load(sys.stdin),low=False))"],
                {cwd:__dirname+"/../tools", input:JSON.stringify(json)});
            return route.fulfill({contentType:"application/octet-stream", body});
        }
        if (path === "assets/cover") {
            const body = Buffer.alloc(120);
            body.writeUInt32LE(146,12);
            body.writeUInt32LE(4,20);
            body.writeUInt32LE(4,24);
            body.writeUInt32LE(104,80);
            body.writeUInt32LE(16,88);
            return route.fulfill({body});
        }
        if (path === "assets/packed") return route.fulfill({body:Buffer.from([1,2,3])});
        if (path === "assets/bc/ui.ktx2") return route.fulfill({body:Buffer.from([4,5])});
        return route.abort();
    });
    await page.goto("https://loader.test/?backend=webgl2");
    const result = await page.evaluate(async binary => {
        const {createPage} = await import("/page.js");
        const network = window.fetch, requests = [];
        window.fetch = (url,opts) => {
            if (url.startsWith("/assets/")) requests.push([url,opts.cache]);
            return network(url,opts);
        };
        const original = WebGL2RenderingContext.prototype.getExtension;
        WebGL2RenderingContext.prototype.getExtension = function(name) {
            return name === "WEBGL_compressed_texture_astc" ? null : original.call(this,name);
        };
        const game = createPage({
            manifestPath:binary ? "/manifest.idx" : "/manifest.json",
            wasmBase:"demo", graphicsMobile:false, useFirstVertex:true,
            textureDirs:{bc:"bc/",astc:"astc/"}, batchStage:tag=>tag==="login",
            immutableAsset:key=>key==="packed", retainAsset:key=>key.endsWith("ui.ktx2"),
        });
        let result;
        await game.start(async () => {
            await game.loadStage("login");
            if (game.files.has("packed")) throw Error("重复保留整包");
            const [response] = await Promise.all([fetch("/assets/astc/ui.ktx2"), game.loadStage("ui")]);
            const bytes = await response.arrayBuffer();
            await fetch("/assets/bc/ui.ktx2");
            result = [requests,[...game.files.get("b")],game.files.get("a").buffer===game.files.get("b").buffer,
                [...new Uint8Array(bytes)]];
        });
        return result || document.querySelector("#stage p").textContent;
    }, binary);
    assert.deepEqual(result,[[["/assets/cover","no-cache"],["/assets/packed","force-cache"],["/assets/bc/ui.ktx2","no-cache"]],[2,3],true,[4,5]]);
});
