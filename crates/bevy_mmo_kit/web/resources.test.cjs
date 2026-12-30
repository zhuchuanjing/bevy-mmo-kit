const assert = require("node:assert/strict");
const {test} = require("node:test");
const backend = import("./backend.js");

test("首顶点只在渲染器取得 WebGL2 上下文时设置", async () => {
    const {prepareWebGL2, firstVertex} = await backend;
    const modes = [], options = {antialias:false};
    const gl = {getExtension(name) {
        assert.equal(name, "WEBGL_provoking_vertex");
        return {FIRST_VERTEX_CONVENTION_WEBGL:36429, provokingVertexWEBGL: mode => modes.push(mode)};
    }};
    const canvas = {getContext(type, attrs) {
        assert.equal(this, canvas);
        assert.equal(attrs, options);
        return type === "webgl2" ? gl : null;
    }};
    const original = canvas.getContext;
    prepareWebGL2(canvas);
    assert.equal(canvas.getContext("webgpu", options), null);
    assert.equal(canvas.getContext("webgl2", options), gl);
    assert.equal(canvas.getContext, original);
    assert.deepEqual(modes, [36429]);
    for (const ext of [null, {}]) firstVertex({getExtension: () => ext});
});

test("画质探测与压缩格式共用一次 WebGL2 上下文，保留硬件边界", async () => {
    const {detectBackend,highGraphics} = await backend;
    let created = 0, released = 0;
    const gl = {
        MAX_TEXTURE_SIZE:1, RENDERER:2, MAX_FRAGMENT_UNIFORM_BLOCKS:3, MAX_VERTEX_UNIFORM_BLOCKS:4, MAX_TEXTURE_IMAGE_UNITS:5,
        getParameter(id) {return [null,this.size,this.name,this.frag,this.vertex,this.units][id]},
        getExtension(name) {return ({
            WEBGL_lose_context:{loseContext:()=>released++}, EXT_color_buffer_float:{},
            EXT_texture_compression_bptc:{COMPRESSED_RGBA_BPTC_UNORM_EXT:1},
        })[name]},
    };
    globalThis.document = {createElement:()=>({getContext:()=>{created++; return gl}})};
    for (const [size,name,frag,vertex,units,expected] of [
        [16384,"Radeon",12,12,16,true], [4096,"GPU",12,12,16,false],
        [16384,"SwiftShader",12,12,16,false], [16384,"Apple M2",12,12,16,true],
        [16384,"Radeon",11,12,16,false], [16384,"Radeon",12,11,16,false], [16384,"Radeon",12,12,15,false],
    ]) {
        Object.assign(gl, {size,name,frag,vertex,units});
        const probe = await detectBackend("demo","webgl2",false);
        assert.equal(probe.highGraphics,expected);
        assert.equal(probe.textures,"bc");
    }
    assert.equal(created,7);
    assert.equal(released,7);
    const adapter = {limits:{maxTextureDimension2D:16384}, info:{description:"Apple M2"}};
    assert.ok(highGraphics(null,adapter,true));
    assert.equal(highGraphics(null,{...adapter,isFallbackAdapter:true},false),false);
});

test("同内容不同切分共用缓冲区，长度异常不会写入部分资源", async () => {
    const {prepareBatches,unpackBatch} = await backend;
    const files = [["a",1],["b",3],["c",2],["d",2],["skip",4]];
    const manifest = {files, stages:{load:files, other:files}, web_batches:{bundle:[[0,1],[2,3]], other:[[4]]}};
    const pending = prepareBatches(manifest, tag=>tag==="load", key=>key!=="skip");
    assert.equal(pending.size,1);
    assert.deepEqual(manifest.stages.load,[["bundle",4],["skip",4]]);
    assert.equal(manifest.stages.other,files);
    const cache = new Map(), bytes = Uint8Array.of(0,1,2,3,4).subarray(1);
    assert.throws(()=>unpackBatch(cache,"bundle",bytes.subarray(1),pending.get("bundle")), /长度/);
    assert.equal(cache.size,0);
    unpackBatch(cache,"bundle",bytes,pending.get("bundle"));
    assert.deepEqual([...cache.get("b")],[2,3,4]);
    assert.deepEqual([...cache.get("d")],[3,4]);
    assert.equal(cache.get("b").buffer,bytes.buffer);
    assert.equal(cache.get("d").buffer,bytes.buffer);
});

test("系统字体延迟创建画布，跨行字格只读回一次", async () => {
    const {canvasFont} = await backend;
    let reads = 0, draws = 0;
    const ctx = {
        measureText() { return {width: 52.5}; },
        clearRect() {},
        fillText() { draws++; },
        getImageData(x,y,w,h) {
            reads++;
            assert.deepEqual([w,h],[512,128]);
            const data = new Uint8Array(w*h*4);
            data[3] = 100;
            data[64*w*4+3] = 200;
            return {data};
        },
    };
    const font = canvasFont(() => ({width:0,height:0,getContext:()=>ctx}), 128);
    assert.equal(font.font_pixels(16,64,[]).length,0);
    assert.equal(font.font_widths()[65],525);
    const mask = font.font_pixels(16,64,new Uint16Array(9*3));
    assert.deepEqual([draws,reads,mask.length,mask[0],mask[8*64*64]],[9,1,9*64*64,100,200]);
});

test("两套后端按设备分档，匿名苹果显卡不因触屏统一减面", async () => {
    const {highGraphics} = await backend;
    const probe = require("node:vm").runInNewContext;
    for (const [name, width, height, ratio, expected] of [
        ["Apple GPU",414,896,2,false], ["Apple GPU",896,414,2,false],
        ["Apple GPU",393,852,3,true], ["Apple A17 Pro",414,896,2,true],
        ["Apple A13",375,812,3,false], ["Adreno 630",0,0,3,false],
        ["Adreno 740",0,0,3,true], ["Mali-G57",0,0,2,false],
    ]) {
        const classify = probe("(" + highGraphics + ")", {
            navigator:{userAgent:name.includes("Apple") ? "iPhone" : "Android"},
            screen:{width,height}, devicePixelRatio:ratio,
        });
        const gl = {getExtension:key=>key==="EXT_color_buffer_float"?{}:null,
            MAX_TEXTURE_SIZE:1, RENDERER:2, getParameter:key=>key===1?16384:key===2?name:16};
        assert.equal(classify(gl,null,true),expected,name);
        assert.equal(classify(null,{limits:{maxTextureDimension2D:16384},info:{description:name}},true),expected,name);
    }
});
