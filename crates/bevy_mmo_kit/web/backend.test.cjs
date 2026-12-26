// 只替换浏览器能力探针，执行入口实际调用的后端和音频选择函数。
const assert = require("node:assert/strict");
const {readFileSync} = require("node:fs");
const load = file => import("data:text/javascript;base64," + readFileSync(__dirname+"/"+file).toString("base64"));

(async () => {
    const {detectBackend} = await load("backend.js");
    const {audioSupport, audioBridge} = await load("audio.js");
    globalThis.location = {href:"https://localhost/"};
    globalThis.AudioContext = class { get audioWorklet() {} };
    globalThis.AudioWorkletNode = globalThis.AudioWorklet = class {};
    let released = 0;
    for (const gpu of [true,false]) for (const astc of [true,false]) for (const shared of [true,false]) {
        const features = new Set(["texture-compression-bc"]);
        if (astc) features.add("texture-compression-astc");
        Object.defineProperty(globalThis, "navigator", {configurable:true, value:{gpu:{requestAdapter:async()=>gpu?{features}:null}}});
        globalThis.document = {createElement:()=>({getContext:()=>({getExtension:name=>({
            WEBGL_compressed_texture_astc: astc ? {COMPRESSED_RGBA_ASTC_4x4_KHR:1} : null,
            EXT_texture_compression_bptc: {COMPRESSED_RGBA_BPTC_UNORM_EXT:2},
            WEBGL_lose_context: {loseContext:()=>released++},
        })[name]})})};
        globalThis.crossOriginIsolated = shared;
        const result = await detectBackend();
        assert.equal(result.backend,gpu?"webgpu":"webgl2");
        assert.equal(result.textures,astc?"astc":"bc");
        const support = audioSupport();
        assert.equal(support.shared,shared);
        assert.deepEqual(support.missing,[]);
        assert.equal(audioBridge(shared).audio_ended(0),true);
    }
    assert.equal(released,4);
    globalThis.SharedArrayBuffer = undefined;
    assert.equal(audioSupport().shared,false);
    globalThis.AudioWorkletNode = undefined;
    assert.deepEqual(audioSupport().missing,["AudioWorkletNode"]);
    console.log("双后端、双压缩格式、两种音频传输的 8 组能力选择通过");
})().catch(e=>{console.error(e);process.exitCode=1});
