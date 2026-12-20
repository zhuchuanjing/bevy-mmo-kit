// 独立 WebGPU 几何回放。输入文件来自调用方已完成贴坡和法线计算的草丛网格。
const { chromium } = require("playwright"),
  fs = require("node:fs"),
  assert = require("node:assert/strict");
const file = process.argv[2];
if (!file) throw new Error("请指定草丛网格文件");
const raw = fs.readFileSync(file);
(async () => {
  const browser = await chromium.launch({ channel: "chrome", headless: true });
  try {
    const page = await browser.newPage();
    page.on("console", (m) => console.error(m.text()));
    await page.route("http://127.0.0.1/grass-run/**", async (route) => {
      const name = new URL(route.request().url()).pathname.split("/").pop();
      if (name === "")
        return route.fulfill({ contentType: "text/html", body: "<!DOCTYPE html><title>Grass</title>" });
      assert.equal(name, "geometry");
      return route.fulfill({ body: raw, contentType: "application/octet-stream" });
    });
    await page.goto("http://127.0.0.1/grass-run/");
    const result = await page.evaluate(async () => {
      const a = await navigator.gpu.requestAdapter(),
        d = await a.requestDevice(),
        q = d.queue;
      const errors = [];
      d.onuncapturederror = (e) => errors.push(e.error.message);
      const src = new Uint32Array(await (await fetch("geometry")).arrayBuffer());
      const meta = { items: [], runs: [], shapes: {} };
      // 直接比较 f32 的位模式。合批前检查材质键、拓扑与顶点布局。
      let vertexWords = 0,
        indexWords = 0,
        recordWords = 0;
      for (let p = 0; p < src.length; ) {
        const [mat, count, n, t] = src.subarray(p, p + 4);
        p += 4;
        const size = count * (14 * n + t);
        if (!count || ![4, 8, 12].includes(n) || !t || t % 3 || p + size > src.length)
          throw Error("网格批头或长度无效，字偏移 " + (p - 4));
        const row = [mat, count, n, t, vertexWords / 14, indexWords, recordWords, p];
        meta.items.push(row);
        const last = meta.runs.at(-1);
        if (last && last[0] === mat && last[2] === n && last[3] === t) last[1] += count;
        else meta.runs.push(row.slice());
        vertexWords += count * 14 * n;
        indexWords += count * t;
        recordWords += count * (6 * n + 6);
        p += size;
      }
      if (!vertexWords) throw Error("没有可绘制的草丛");
      const verts = new Uint32Array(vertexWords),
        idx = new Uint32Array(indexWords),
        records = new Uint32Array(recordWords);
      let minX = Infinity,
        minZ = Infinity,
        maxX = -Infinity,
        maxZ = -Infinity;
      const f = new Float32Array(src.buffer);
      for (const [mat, count, n, t, v, i, z, p] of meta.items) {
        const end = p + 14 * n * count;
        verts.set(src.subarray(p, end), v * 14);
        idx.set(src.subarray(end, end + count * t), i);
        const template = (meta.shapes[n] ??= [
          src.slice(end, end + t),
          Array.from({ length: n }, (_, k) => Array.from(f.subarray(p + 14 * k + 6, p + 14 * k + 8))),
        ]);
        if (template[0].length !== t) throw Error("同顶点数的拓扑不一致");
        for (let k = 0; k < count; k++) {
          const first = p + 14 * k * n;
          let dest = z + k * (6 * n + 6);
          records.set(src.subarray(first + 8, first + 14), dest);
          dest += 6;
          for (let j = 0; j < n; j++) {
            const at = first + j * 14;
            const x = f[at],
              z = f[at + 2] + f[at + 1] * 0.6;
            minX = Math.min(minX, x);
            maxX = Math.max(maxX, x);
            minZ = Math.min(minZ, z);
            maxZ = Math.max(maxZ, z);
            records.set(src.subarray(at, at + 6), dest);
            dest += 6;
            const uv = template[1][j];
            if (!Object.is(f[at + 6], uv[0]) || !Object.is(f[at + 7], uv[1])) throw Error("草丛 UV 不符合模板");
            for (let c = 8; c < 14; c++) if (src[at + c] !== src[first + c]) throw Error("一丛内根部或颜色不一致");
          }
          for (let h = 0; h < t; h++) {
            if (template[0][h] >= n || src[end + k * t + h] !== k * n + template[0][h])
              throw Error("草丛索引顺序不一致");
          }
        }
      }
      const centerX = (minX + maxX) / 2,
        centerZ = (minZ + maxZ) / 2;
      const extentX = Math.max(1, (maxX - minX) * 0.51),
        extentZ = Math.max(1, (maxZ - minZ) * 0.51);
      const W = 1280,
        H = 720;
      const buffer = (data, usage) => {
        const buf = d.createBuffer({ size: data.byteLength, usage, mappedAtCreation: true });
        new data.constructor(buf.getMappedRange()).set(data);
        buf.unmap();
        return buf;
      };
      const VB = buffer(verts, GPUBufferUsage.VERTEX),
        IB = buffer(idx, GPUBufferUsage.INDEX);
      const recordsBuffer = buffer(records, GPUBufferUsage.STORAGE);
      const local = [],
        ids = [],
        heads = [],
        merged = new Uint32Array(idx.length);
      let prim = 0;
      for (const key of Object.keys(meta.shapes)) {
        const [indices, uvs] = meta.shapes[key];
        ids[key] = [local.length, prim];
        local.push(...indices);
        prim += uvs.length;
      }
      const uv = Object.keys(meta.shapes).flatMap((k) => meta.shapes[k][1].flat());
      const indexTemplate = buffer(new Uint32Array(local), GPUBufferUsage.INDEX);
      const uvTemplate = buffer(new Float32Array(uv), GPUBufferUsage.VERTEX);
      // 对照顺序为展开、同材质合批、原批次实例化、同材质合批实例化。
      const draws = [[], [], [], []];
      for (const [mat, count, n, t, v, i, z] of meta.items) {
        draws[0].push([count * t, 1, i, v, 0]);
        draws[2].push([t, count, ids[n][0], ids[n][1], heads.length]);
        for (let k = 0; k < count; k++) heads.push(z + k * (6 + 6 * n));
        for (let j = i; j < i + count * t; j++) merged[j] = idx[j] + v;
      }
      let start = 0;
      for (const [mat, count, n, t, v, i, z] of meta.runs) {
        draws[1].push([count * t, 1, i, 0, 0]);
        draws[3].push([t, count, ids[n][0], ids[n][1], start]);
        start += count;
      }
      const headsBuffer = buffer(new Uint32Array(heads), GPUBufferUsage.STORAGE);
      const mergedIndex = buffer(merged, GPUBufferUsage.INDEX);
      const shift = new Uint32Array(prim);
      for (const k of Object.keys(meta.shapes)) shift.fill(ids[k][1], ids[k][1], ids[k][1] + Number(k));
      const shiftBuffer = buffer(shift, GPUBufferUsage.STORAGE);
      const target = d.createTexture({
        size: [W, H],
        format: "rgba8unorm",
        usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
      });
      const view = target.createView();
      const common = `
struct Out { @builtin(position) clip:vec4f, @location(0) color:vec4f, @location(1) uv:vec2f }
fn project(p:vec3f,n:vec3f,uv:vec2f,root:vec2f,c:vec4f)->Out {
 var o:Out;
 let sway=sin(root.x*10.0+root.y*7.0)*0.09*(1.-uv.y);
 o.clip=vec4f((p.x-(${centerX.toFixed(8)})+sway)/${extentX.toFixed(8)},(p.z+p.y*0.6-(${centerZ.toFixed(8)}))/${extentZ.toFixed(8)},0.5,1.);
 o.color=vec4f(c.xyz*0.35+(n+1.)*0.17+vec3f(root,0.)*0.1,0.5+c.a*0.5);
 o.uv=uv;
 return o;
}
@fragment fn fs(in:Out)->@location(0) vec4f {return in.color+vec4f(in.uv,0.,0.)*0.05;}
`;
      const ordinary = `@vertex fn vs(@location(0) p:vec3f,@location(1) n:vec3f,@location(2) uv:vec2f,@location(3) root:vec2f,@location(4) c:vec4f)->Out {return project(p,n,uv,root,c);}`;
      const instanced = `
@group(0) @binding(0) var<storage, read> data:array<f32>;
@group(0) @binding(1) var<storage, read> heads:array<u32>;
@group(0) @binding(2) var<storage, read> shift:array<u32>;
fn xyz(b:u32)->vec3f{return vec3f(data[b],data[b+1u],data[b+2u]);}
@vertex fn vs(@location(0) uv:vec2f,@builtin(vertex_index) v:u32,@builtin(instance_index) id:u32)->Out {
 let h=heads[id];
 let b=h+6u+6u*(v-shift[v]);
 return project(xyz(b),xyz(b+3u),uv,vec2f(data[h],data[h+1u]),vec4f(xyz(h+2u),data[h+5u]));
}`;
      async function pipeline(inst) {
        const module = d.createShaderModule({ code: common + (inst ? instanced : ordinary) });
        const attributes = inst
          ? [{ shaderLocation: 0, offset: 0, format: "float32x2" }]
          : [3, 3, 2, 2, 4].map((n, i) => ({
              shaderLocation: i,
              offset: [0, 12, 24, 32, 40][i],
              format: "float32x" + n,
            }));
        return d.createRenderPipelineAsync({
          layout: "auto",
          vertex: { module, entryPoint: "vs", buffers: [{ arrayStride: inst ? 8 : 56, attributes }] },
          fragment: { module, entryPoint: "fs", targets: [{ format: "rgba8unorm" }] },
        });
      }
      const [normal, inst] = await Promise.all([pipeline(false), pipeline(true)]);
      const group = d.createBindGroup({
        layout: inst.getBindGroupLayout(0),
        entries: [recordsBuffer, headsBuffer, shiftBuffer].map((buffer, binding) => ({
          binding,
          resource: { buffer },
        })),
      });
      function draw(j, copy) {
        const enc = d.createCommandEncoder(),
          pass = enc.beginRenderPass({
            colorAttachments: [{ view, loadOp: "clear", clearValue: [0, 0, 0, 0], storeOp: "store" }],
          });
        const use = j >= 2;
        pass.setPipeline(use ? inst : normal);
        pass.setVertexBuffer(0, use ? uvTemplate : VB);
        pass.setIndexBuffer(use ? indexTemplate : j ? mergedIndex : IB, "uint32");
        if (use) pass.setBindGroup(0, group);
        for (const [n, count, i, v, first] of draws[j]) pass.drawIndexed(n, count, i, v, first);
        pass.end();
        if (copy) enc.copyTextureToBuffer({ texture: target }, { buffer: copy, bytesPerRow: W * 4 }, [W, H]);
        q.submit([enc.finish()]);
      }
      const size = W * H * 4,
        hashes = [];
      for (let j = 0; j < 4; j++) {
        const buf = d.createBuffer({ size, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
        draw(j, buf);
        await buf.mapAsync(GPUMapMode.READ);
        const pixels = new Uint8Array(buf.getMappedRange());
        if (!pixels.some((x) => x)) throw Error("空白画面");
        hashes.push(
          Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", pixels)), (b) =>
            b.toString(16).padStart(2, "0"),
          ).join(""),
        );
        buf.unmap();
        buf.destroy();
        for (let k = 0; k < 8; k++) draw(j);
        await q.onSubmittedWorkDone();
      }
      if (new Set(hashes).size !== 1) throw Error("像素不一致 " + hashes);
      const ms = [[], [], [], []],
        count = vertexWords > 1000000 ? 40 : 200;
      for (let r = 0; r < 4; r++)
        for (const j of [0, 1, 2, 3, 3, 2, 1, 0]) {
          const t = performance.now();
          for (let k = 0; k < count; k++) draw(j);
          await q.onSubmittedWorkDone();
          ms[j].push((performance.now() - t) / count);
        }
      if (errors.length) throw Error(errors.join(" "));
      const indexed = draws.map((x) => x.reduce((s, y) => s + y[0] * y[1], 0));
      if (indexed.some((n) => n !== idx.length)) throw Error("提交的索引数不一致");
      const median = (x) => {
        let v = x.slice().sort((a, b) => a - b);
        return (v[3] + v[4]) / 2;
      };
      return {
        gpu: [a.info.vendor, a.info.architecture],
        hashes,
        draws: draws.map((x) => x.length),
        indexed,
        originalBytes: VB.size + IB.size,
        instanceBytes:
          recordsBuffer.size + headsBuffer.size + shiftBuffer.size + uvTemplate.size + indexTemplate.size,
        ms,
        median: ms.map(median),
      };
    });
    console.log(JSON.stringify(result, null, 2));
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
