// 浏览器图形后端判别。Bevy 的 WebGPU 与 WebGL2 是互斥的编译期特性，两份 Wasm 分别产出，
// 入口按这里的能力检测选择加载哪一份。贴图发了两套：ASTC 4×4 与 BC7。
// WebGPU 那份两套都认，按适配器支持的压缩特性取其中一套；WebGL2 那份按设备实际支持的扩展取其中一套，
// 两套都不支持时停在提示页。

// 适配器请求在个别浏览器上既不返回也不报错，页面会一直停在加载。限时后按取不到适配器处理，
// 继续尝试 WebGL2，失败原因里写明是超时。
const ADAPTER_TIMEOUT_MS = 8000;

function within(promise, ms) {
    return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("超过 " + ms / 1000 + " 秒没有返回")), ms);
        promise.then(value => { clearTimeout(timer); resolve(value); },
            error => { clearTimeout(timer); reject(error); });
    });
}

function describe(error) {
    if (error instanceof Error) return error.message || String(error);
    return String(error);
}

// WebGPU 按适配器支持的压缩格式选贴图套：先看 ASTC，没有再看 BC7。
// Windows 的 WebGPU 跑在 D3D12 上，适配器只有 BC、没有 ASTC，所以那条路必须认 BC7。
// 鸿蒙等浏览器的 navigator.gpu 可能存在但取不到适配器；两套都没有时回落到 WebGL2，由 WebGL2 按自己的扩展选套。
async function webgpuAdapter() {
    if (!navigator.gpu) return {adapter: undefined, reason: "浏览器没有 WebGPU"};
    let adapter;
    try {
        adapter = await within(navigator.gpu.requestAdapter(), ADAPTER_TIMEOUT_MS);
    } catch (error) {
        return {adapter: undefined, reason: "WebGPU 适配器请求失败（" + describe(error) + "）"};
    }
    if (!adapter) return {adapter: undefined, reason: "取不到 WebGPU 适配器"};
    let features;
    try {
        features = adapter.features;
    } catch (error) {
        return {adapter: undefined, reason: "读取 WebGPU 适配器特性失败（" + describe(error) + "）"};
    }
    // 两套都支持时取 ASTC，与原先的行为一致。
    if (features?.has("texture-compression-astc")) return {adapter, textures: "astc", reason: ""};
    if (features?.has("texture-compression-bc")) return {adapter, textures: "bc", reason: ""};
    return {adapter: undefined, reason: "WebGPU 适配器既不支持 ASTC 也不支持 BC 贴图压缩"};
}

// WebGL2 需要 WEBGL_compressed_texture_astc 才能上传 ASTC 贴图，没有时改用 EXT_texture_compression_bptc 的 BC7。
// 压缩纹理的格式常量挂在扩展对象上，不在 WebGL2 上下文上。
function webgl2Textures(mobile) {
    const probe = document.createElement("canvas");
    const gl = probe.getContext("webgl2");
    if (!gl) return {textures: undefined, reason: "浏览器没有 WebGL2"};
    try {
        const quality = mobile === undefined ? {} : {highGraphics: highGraphics(gl, null, mobile)};
        const astc = gl.getExtension("WEBGL_compressed_texture_astc");
        if (astc && astc.COMPRESSED_RGBA_ASTC_4x4_KHR !== undefined) return {...quality, textures: "astc", reason: ""};
        const bptc = gl.getExtension("EXT_texture_compression_bptc");
        if (bptc && bptc.COMPRESSED_RGBA_BPTC_UNORM_EXT !== undefined) return {...quality, textures: "bc", reason: ""};
        return {textures: undefined, reason: "WebGL2 既没有 ASTC 也没有 BPTC（BC7）贴图压缩扩展"};
    } finally {
        gl.getExtension("WEBGL_lose_context")?.loseContext();
    }
}

// 图形后端可以按地址参数或上次的选择强制。WebGPU 的着色器在部分浏览器上编译不过：
// Bevy 自带的 PBR 着色器把贴图与采样器绑定赋给局部 let，旧版 Chrome 的 WGSL 校验不认，
// 整个着色器模块失效、管线创建失败、引擎直接退出。那类设备改用 WebGL2 那份构建，
// 它走 GLSL 通道，不经过浏览器的 WGSL 校验。?backend=webgl2 立即生效；
// 诊断面板里的按钮把选择记进 localStorage 再重载。
export function forcedBackend(storageKey = "bevy_mmo") {
    const param = new URL(location.href).searchParams.get("backend");
    if (param === "webgpu" || param === "webgl2") return param;
    try {
        const saved = localStorage.getItem(storageKey + "-backend");
        return saved === "webgpu" || saved === "webgl2" ? saved : undefined;
    } catch {
        return undefined;
    }
}
export function rememberBackend(backend, storageKey = "bevy_mmo") {
    try {
        if (backend) localStorage.setItem(storageKey + "-backend", backend);
        else localStorage.removeItem(storageKey + "-backend");
    } catch {
        // 无痕模式等场景写不进去，忽略：地址参数仍然有效。
    }
}

// 返回 {backend: "webgpu" | "webgl2", textures: "astc" | "bc", adapter?}。没有可用后端时 backend 为 undefined，
// reason 说明两个后端各自缺的是哪一项，入口据此给出能直接照做的提示。
export async function detectBackend(storageKey = "bevy_mmo", forced = forcedBackend(storageKey), mobile) {
    if (forced === "webgl2") {
        const gl = webgl2Textures(mobile);
        if (gl.textures) return {backend: "webgl2", ...gl, reason: "按指定改用 WebGL2", forced: true};
        return {backend: undefined, reason: "指定用 WebGL2，但" + gl.reason};
    }
    const gpu = await webgpuAdapter();
    if (gpu.adapter) {
        const quality = mobile === undefined ? {} : {highGraphics: highGraphics(null, gpu.adapter, mobile)};
        return {backend: "webgpu", ...quality, textures: gpu.textures, adapter: gpu.adapter, reason: "", forced: forced === "webgpu"};
    }
    const gl = webgl2Textures(mobile);
    if (gl.textures) return {backend: "webgl2", ...gl, reason: gpu.reason};
    return {backend: undefined, reason: gpu.reason + "；" + gl.reason};
}

// 两个后端使用不同的 Wasm 文件名。
export function wasmName(base, backend) {
    return backend === "webgl2" ? base + "_webgl_bg.wasm" : base + "_bg.wasm";
}

// 依次尝试候选地址，返回编译好的模块。对象存储没有这份文件时回落到站点自身。
// 连接挂住（连上了但没有新字节）时按停滞中止，换下一个候选地址；onProgress 回报已取字节数。
// 没有这层中止的话，对象存储那条路一挂，页面就永远停在登录封面，连回落都触发不了。
export async function compileModule(urls, onProgress, stallMs = 20000) {
    let last;
    for (const url of urls) {
        try {
            return await compileOne(url, onProgress, stallMs);
        } catch (error) {
            last = error;
        }
    }
    throw last;
}

async function compileOne(url, onProgress, stallMs) {
    const controller = new AbortController();
    let timer;
    const arm = () => {
        clearTimeout(timer);
        timer = setTimeout(() => controller.abort(new Error("传输停滞 " + stallMs / 1000 + " 秒")), stallMs);
    };
    arm();
    try {
        const response = await fetch(url, {signal: controller.signal});
        if (!response.ok) throw new Error(url + " 请求失败 " + response.status);
        if (!response.body) return await WebAssembly.compileStreaming(response);
        // 包一层流：每到一块就重新计时并回报进度。compileStreaming 直接吃原始响应时没法中止，
        // 只能整条等它，而浏览器对挂住的连接不会自己放弃。
        const reader = response.body.getReader();
        let received = 0;
        const stream = new ReadableStream({
            async pull(controller) {
                const {done, value} = await reader.read();
                if (done) {
                    clearTimeout(timer);
                    controller.close();
                    return;
                }
                arm();
                received += value.byteLength;
                onProgress?.(received);
                controller.enqueue(value);
            },
            cancel(reason) {
                clearTimeout(timer);
                reader.cancel(reason);
            },
        });
        // 响应体已经由 fetch 解压过，这里只保留编译要用的类型，不带 Content-Length 与 Content-Encoding。
        const type = response.headers.get("Content-Type") || "application/wasm";
        return await WebAssembly.compileStreaming(new Response(stream, {headers: {"Content-Type": type}}));
    } finally {
        clearTimeout(timer);
    }
}

// 失败时把探测过程原样记成文本，页面直接显示并可整段复制。进不去的设备上只有这台设备自己
// 知道缺的是哪一项，所以每一项都实际调用一次，不靠推断。探测用临时画布，收集完就释放。
// 压缩纹理扩展逐个点名取一次：WebGL 只在扩展被启用后才把格式登记进 COMPRESSED_TEXTURE_FORMATS。
const COMPRESSION_EXTENSIONS = [
    "WEBGL_compressed_texture_astc", "WEBGL_compressed_texture_etc", "WEBGL_compressed_texture_etc1",
    "WEBGL_compressed_texture_s3tc", "WEBGL_compressed_texture_s3tc_srgb", "WEBGL_compressed_texture_pvrtc",
    "EXT_texture_compression_bptc", "EXT_texture_compression_rgtc"
];

export async function diagnose() {
    const lines = [];
    const add = (label, value) => lines.push(label + "：" + value);
    // 单项出错不影响其余条目，出错本身也记进报告。
    const attempt = async (label, run) => {
        try {
            add(label, await run());
        } catch (error) {
            add(label, "出错（" + describe(error) + "）");
        }
    };

    function describeGl(gl, title) {
        const param = name => gl.getParameter(gl[name]);
        add(title + "版本", param("VERSION"));
        add(title + "着色器语言", param("SHADING_LANGUAGE_VERSION"));
        add(title + "厂商与渲染器", param("VENDOR") + " / " + param("RENDERER"));
        const info = gl.getExtension("WEBGL_debug_renderer_info");
        if (info) {
            add(title + "未掩码的厂商与渲染器",
                gl.getParameter(info.UNMASKED_VENDOR_WEBGL) + " / " + gl.getParameter(info.UNMASKED_RENDERER_WEBGL));
        } else {
            add(title + "未掩码的厂商与渲染器", "没有 WEBGL_debug_renderer_info");
        }
        add(title + "最大贴图尺寸", param("MAX_TEXTURE_SIZE"));
        add(title + "最大贴图单元", param("MAX_TEXTURE_IMAGE_UNITS"));
        if (gl.MAX_FRAGMENT_UNIFORM_BLOCKS !== undefined) {
            add(title + "片元着色器 uniform buffer 上限", param("MAX_FRAGMENT_UNIFORM_BLOCKS"));
            add(title + "顶点着色器 uniform buffer 上限", param("MAX_VERTEX_UNIFORM_BLOCKS"));
        }
        add(title + "支持的扩展", (gl.getSupportedExtensions() ?? []).join(", "));
        add(title + "压缩纹理扩展", COMPRESSION_EXTENSIONS
            .map(name => name + "=" + (gl.getExtension(name) ? "有" : "无")).join("，"));
        const formats = gl.getParameter(gl.COMPRESSED_TEXTURE_FORMATS);
        add(title + "已登记的压缩格式", formats && formats.length
            ? [...formats].map(v => "0x" + v.toString(16)).join(", ") : "无");
        const astc = gl.getExtension("WEBGL_compressed_texture_astc");
        add(title + "ASTC 扩展", astc ? "有" : "没有");
        if (astc) {
            add(title + "ASTC 配置", typeof astc.getSupportedProfiles === "function"
                ? astc.getSupportedProfiles().join(", ") : "没有 getSupportedProfiles");
            // 资源用的是 4×4 与 6×6 的 sRGB 块，各上传一个块看显卡是否真的收。
            for (const [label, name, block] of [["ASTC 4×4 sRGB", "COMPRESSED_SRGB8_ALPHA8_ASTC_4x4_KHR", 4],
                ["ASTC 6×6 sRGB", "COMPRESSED_SRGB8_ALPHA8_ASTC_6x6_KHR", 6]]) {
                const format = astc[name];
                if (format === undefined) {
                    add(title + label + " 上传", "扩展里没有这个常量");
                    continue;
                }
                const texture = gl.createTexture();
                gl.bindTexture(gl.TEXTURE_2D, texture);
                gl.compressedTexImage2D(gl.TEXTURE_2D, 0, format, block, block, 0, new Uint8Array(16));
                const error = gl.getError();
                gl.deleteTexture(texture);
                add(title + label + " 上传", error ? "失败，错误码 0x" + error.toString(16) : "成功");
            }
        }
        // 没有 ASTC 的设备走 BC7 那套贴图，同样上传一个块看显卡是否真的收。
        const bptc = gl.getExtension("EXT_texture_compression_bptc");
        add(title + "BPTC（BC7）扩展", bptc ? "有" : "没有");
        if (bptc) {
            const texture = gl.createTexture();
            gl.bindTexture(gl.TEXTURE_2D, texture);
            gl.compressedTexImage2D(gl.TEXTURE_2D, 0, bptc.COMPRESSED_RGBA_BPTC_UNORM_EXT, 4, 4, 0, new Uint8Array(16));
            const error = gl.getError();
            gl.deleteTexture(texture);
            add(title + "BC7 4×4 上传", error ? "失败，错误码 0x" + error.toString(16) : "成功");
        }
    }

    try {
        add("时间", new Date().toISOString());
        add("页面", location.href);
        add("安全上下文", String(globalThis.isSecureContext));
        add("用户代理", navigator.userAgent);
        const platform = navigator.userAgentData?.platform ?? navigator.platform ?? "未知";
        add("平台", platform + (navigator.userAgentData?.mobile ? "（移动设备）" : ""));
        add("语言", navigator.language);
        add("屏幕", screen.width + "×" + screen.height + "，像素比 " + (globalThis.__bevy_mmoRealPixelRatio ?? devicePixelRatio) +
            "，视口 " + innerWidth + "×" + innerHeight);
        add("处理器线程", navigator.hardwareConcurrency ?? "未知");
        if (navigator.deviceMemory !== undefined) add("设备内存", navigator.deviceMemory + " GB");

        add("WebGPU 入口", navigator.gpu ? "有 navigator.gpu" : "没有 navigator.gpu");
        if (navigator.gpu) {
            await attempt("WebGPU 画布格式", () => navigator.gpu.getPreferredCanvasFormat());
            let adapter;
            await attempt("WebGPU 适配器", async () => {
                adapter = await within(navigator.gpu.requestAdapter(), ADAPTER_TIMEOUT_MS);
                return adapter ? "取到适配器" : "返回 null";
            });
            if (adapter) {
                await attempt("WebGPU 适配器信息", async () => {
                    const info = adapter.info ?? await adapter.requestAdapterInfo?.();
                    if (!info) return "没有适配器信息";
                    return [info.vendor, info.architecture, info.device, info.description]
                        .filter(Boolean).join(" / ") || "字段为空";
                });
                await attempt("WebGPU 适配器特性",
                    () => adapter.features ? [...adapter.features].join(", ") : "没有 features");
                await attempt("WebGPU ASTC 特性",
                    () => adapter.features?.has("texture-compression-astc") ? "支持" : "不支持");
                await attempt("WebGPU BC 特性",
                    () => adapter.features?.has("texture-compression-bc") ? "支持" : "不支持");
                await attempt("WebGPU 设备", async () => {
                    const device = await within(
                        adapter.requestDevice({requiredFeatures: ["texture-compression-astc"]}), ADAPTER_TIMEOUT_MS);
                    device.destroy();
                    return "能按 ASTC 要求创建";
                });
                await attempt("WebGPU BC 设备", async () => {
                    const device = await within(
                        adapter.requestDevice({requiredFeatures: ["texture-compression-bc"]}), ADAPTER_TIMEOUT_MS);
                    device.destroy();
                    return "能按 BC 要求创建";
                });
            }
        }

        const probe = document.createElement("canvas");
        probe.width = 4;
        probe.height = 4;
        const gl2 = probe.getContext("webgl2");
        add("WebGL2 上下文", gl2 ? "已创建" : "返回 null");
        let created = gl2;
        if (gl2) {
            describeGl(gl2, "WebGL2 ");
        } else {
            // 没有 WebGL2 时把 WebGL1 的情况也记下来，能区分是完全不支持还是只缺 WebGL2。
            created = probe.getContext("webgl");
            add("WebGL1 上下文", created ? "已创建" : "返回 null");
            if (created) describeGl(created, "WebGL1 ");
        }
        created?.getExtension("WEBGL_lose_context")?.loseContext();
    } catch (error) {
        lines.push("诊断中断：" + describe(error));
    }
    return lines.join("\n");
}

// 初始画质按硬件能力判定，独立于后端和纹理格式。设备等级 0 未知，1 高，2 及以上低。
export function highGraphics(gl, adapter, mobile, modelLevel = 0) {
    let name, size;
    if (adapter) {
        const info = adapter.info || {};
        if (adapter.isFallbackAdapter || info.isFallbackAdapter) return false;
        name = [info.vendor, info.architecture, info.description].join(" ");
        size = adapter.limits.maxTextureDimension2D;
    } else {
        if (!gl || !gl.getExtension("EXT_color_buffer_float") ||
            !(gl.getParameter(gl.MAX_FRAGMENT_UNIFORM_BLOCKS) >= 12) ||
            !(gl.getParameter(gl.MAX_VERTEX_UNIFORM_BLOCKS) >= 12) ||
            !(gl.getParameter(gl.MAX_TEXTURE_IMAGE_UNITS) >= 16)) return false;
        const ext = gl.getExtension("WEBGL_debug_renderer_info");
        name = gl.getParameter(ext ? ext.UNMASKED_RENDERER_WEBGL : gl.RENDERER) || "";
        size = gl.getParameter(gl.MAX_TEXTURE_SIZE);
    }
    if (!(size >= 8192) || /swiftshader|llvmpipe|softpipe|software rasterizer|microsoft basic render|warp rasterizer/i.test(name)) return false;
    if (modelLevel >= 2 || /intel.*(?:hd graphics|uhd graphics 6)|mali[- ]g[357]2|adreno.*\b[45]\d\d\b/i.test(name)) return false;
    // 有设备评分或可辨识的 GPU 时先用它。不能仅凭触屏、后端或贴图格式降档。
    if (mobile || /adreno|mali|powerVR|maleoon|immortalis/i.test(name)) {
        if (modelLevel === 1 || /apple\s+(?:m\d|a(?:1[5-9]|[2-9]\d))|adreno.*\b[78]\d\d\b|immortalis/i.test(name)) return true;
        if (/apple\s+a(?:[6-9]|1[0-3])\b|adreno.*\b6[0-3]\d\b|mali[- ]g(?:31|51|57)\b/i.test(name)) return false;
        const nav = globalThis.navigator || {};
        if (nav.deviceMemory > 0 && nav.deviceMemory <= 2) return false;
        if (nav.hardwareConcurrency > 0 && nav.hardwareConcurrency <= 4 && nav.deviceMemory > 0 && nav.deviceMemory <= 4) return false;
        // WebKit 常常只提供 Apple GPU。用整块屏幕的物理规格识别旧款手机，
        // 避免把宿主的安全区、横竖屏、分屏或缩小的画布当成低端硬件。
        if (/iPhone|iPod/i.test(nav.userAgent || "")) {
            const {width, height} = globalThis.screen || {};
            const short = Math.min(width,height), long = Math.max(width,height);
            if (globalThis.devicePixelRatio === 2 && short === 414 && long === 896) return false;
            if (long <= 736 && nav.hardwareConcurrency > 0 && nav.hardwareConcurrency <= 4) return false;
            return true;
        }
        return size >= 16384 || /apple|adreno|mali|maleoon/i.test(name);
    }
    return size >= 16384 || /radeon|geforce|nvidia|apple|intel.*(?:arc|iris)/i.test(name);
}

// 与 WGSL 的 flat 首顶点约定一致。支持该扩展的 ANGLE 后端可省去逐批重排索引。
export function firstVertex(gl) {
    const ext = gl.getExtension("WEBGL_provoking_vertex");
    if (ext && typeof ext.provokingVertexWEBGL === "function" && ext.FIRST_VERTEX_CONVENTION_WEBGL != null) {
        ext.provokingVertexWEBGL(ext.FIRST_VERTEX_CONVENTION_WEBGL);
    }
}

// 由渲染器决定上下文参数，首次成功创建时再设置首顶点约定。
export function prepareWebGL2(canvas) {
    const getContext = canvas.getContext;
    canvas.getContext = function(type, ...options) {
        const context = getContext.call(this, type, ...options);
        if (context && type === "webgl2") {
            canvas.getContext = getContext;
            firstVertex(context);
        }
        return context;
    };
}

// 一个按内容命名的包可以对应多套文件名。每套从偏移零开始，按设备选用。
export function prepareBatches(manifest, stage, include) {
    const pending = new Map(), byKey = new Map();
    for (const [name, lists] of Object.entries(manifest.web_batches ?? {})) {
        const parts = [];
        let length;
        for (const indices of lists) {
            const entries = indices.map(i => manifest.index ? manifest.index.fileAt(i) : manifest.files[i]);
            if (!entries.length || entries.some(entry => !entry || !Number.isSafeInteger(entry[1]) || entry[1] <= 0))
                throw Error(name + " 分包索引或长度无效");
            if (!include(entries[0][0])) continue;
            let offset = 0;
            for (const [key, size] of entries) {
                parts.push([key, offset, size]);
                offset += size;
            }
            if (length !== undefined && length !== offset) throw Error(name + " 分包长度不一致");
            length = offset;
            for (const [key] of entries) byKey.set(key, [name, length]);
        }
        if (parts.length) pending.set(name, parts);
    }
    const index = manifest.index;
    const tags = index ? null : Object.keys(manifest.stages);
    const count = index ? index.stageCount : tags.length;
    for (let i = 0; i < count; i++) {
        const tag = index ? index.stageName(i) : tags[i];
        if (!stage(tag)) continue;
        const entries = manifest.stages[tag];
        const files = new Map();
        for (const entry of entries) {
            const [key, size] = byKey.get(entry[0]) ?? entry;
            files.set(key, size);
        }
        manifest.stages[tag] = [...files].sort((a, b) => b[1] - a[1]);
    }
    return pending;
}

// 先核对整包再交给读取方，逻辑文件共用原始缓冲区。
export function unpackBatch(files, name, data, parts) {
    const [, start, size] = parts[parts.length - 1];
    if (start + size !== data.length) throw Error(name + " 分包长度错误 " + data.length);
    for (const [key, offset, length] of parts) files.set(key, data.subarray(offset, offset + length));
}

// 逐块读取，任何一块到达都刷新停滞计时；没有流式响应时退回整体读取。
async function readAll(response, touch) {
    if (!response.body) return new Uint8Array(await response.arrayBuffer());
    const reader = response.body.getReader();
    const chunks = [];
    let total = 0;
    for (;;) {
        const {done, value} = await reader.read();
        if (done) break;
        chunks.push(value);
        total += value.byteLength;
        touch();
    }
    const bytes = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
        bytes.set(chunk, offset);
        offset += chunk.byteLength;
    }
    return bytes;
}

export async function verifyBytes(key, bytes, expected) {
    const hash = await crypto.subtle.digest("SHA-256", bytes);
    const hex = Array.from(new Uint8Array(hash), b => b.toString(16).padStart(2, "0")).join("");
    if (expected !== hex) throw Error(key + " 摘要不符 " + hex + "，预期 " + expected);
}

// 每个入口共用一个队列。相同的读取与校验条件共用请求，结果的存续由场景决定。
export function createAssetLoader({fetch: request = globalThis.fetch.bind(globalThis),
    concurrency = 6, attempts = 3, stallMs = 20000, onRetry} = {}) {
    for (const [field, n] of Object.entries({concurrency, attempts, stallMs})) {
        if (!Number.isSafeInteger(n) || n <= 0) throw Error(field + " 必须为正整数，实际 " + n);
    }
    const pending = new Map(), queue = [];
    let active = 0;
    async function run(url, {size, sha256, cache}) {
        if (active >= concurrency) await new Promise(resolve => queue.push(resolve));
        else active++;
        try {
            for (let attempt = 1; ; attempt++) {
                const controller = new AbortController();
                let timer;
                const arm = () => {
                    clearTimeout(timer);
                    timer = setTimeout(() => controller.abort(Error(url + " 传输停滞 " + stallMs + " 毫秒")), stallMs);
                };
                try {
                    arm();
                    const response = await request(url, {signal: controller.signal, cache});
                    if (!response.ok) {
                        controller.abort();
                        throw Error(url + " 请求失败 " + response.status);
                    }
                    const bytes = await readAll(response, arm);
                    if (size !== undefined && bytes.length !== size)
                        throw Error(url + " 长度 " + bytes.length + " 与清单的 " + size + " 不符");
                    if (sha256 !== undefined) await verifyBytes(url, bytes, sha256);
                    return bytes;
                } catch (error) {
                    if (attempt >= attempts) throw error;
                    onRetry?.(url, attempt, error);
                } finally {
                    clearTimeout(timer);
                }
            }
        } finally {
            if (queue.length) queue.shift()();
            else active--;
        }
    }
    return (url, options = {}) => {
        const key = JSON.stringify([url, options.size, options.sha256, options.cache]);
        if (!pending.has(key)) pending.set(key, run(url, options).finally(() => pending.delete(key)));
        return pending.get(key);
    };
}

// 按目录复用静态阻挡。编号以外的字节（含尺寸）必须完全相同。
export class AssetCache {
    files = new Map();
    #groups = new Map();
    #ids = new Map();

    get(key) {
        const bytes = this.files.get(key);
        if (!bytes || !this.#ids.has(key)) return bytes;
        const copy = new Uint8Array(bytes);
        new DataView(copy.buffer).setUint32(0, this.#ids.get(key), true);
        return copy;
    }

    put(key, bytes) {
        this.#ids.delete(key);
        const match = bytes.length >= 8 && /^(.*\/)?blocking-(\d+)\.bin$/.exec(key);
        if (match && new DataView(bytes.buffer, bytes.byteOffset).getUint32(0, true) === Number(match[2])) {
            const scope = (match[1] ?? "") + bytes.length;
            const group = this.#groups.get(scope) ?? new Set();
            for (const name of group) {
                const base = this.files.get(name);
                if (!base || name === key || base.length !== bytes.length) continue;
                let i = 4;
                while (i < bytes.length && base[i] === bytes[i]) ++i;
                if (i !== bytes.length) continue;
                this.files.set(key, base);
                this.#ids.set(key, Number(match[2]));
                return true;
            }
            group.add(key);
            this.#groups.set(scope, group);
        }
        this.files.set(key, bytes);
        return false;
    }

    unpack(name, bytes, parts) {
        const entries = new Map();
        unpackBatch(entries, name, bytes, parts);
        let compact = false;
        for (const [key, data] of entries) if (this.put(key, data)) compact = true;
        if (!compact) return;
        // 同一包可能有多套索引，复制仍被引用的区间时保留别名。
        const copies = new Map();
        for (const key of entries.keys()) {
            const data = this.files.get(key);
            if (data.buffer !== bytes.buffer) continue;
            const range = data.byteOffset + ":" + data.length;
            if (!copies.has(range)) copies.set(range, new Uint8Array(data));
            this.files.set(key, copies.get(range));
        }
    }
}

// 独立入口按摘要索引一组资源。大文件及单独成组的文件沿用同一下载队列。
export async function loadDigestBatches(index, download, base = "/") {
    const stages = {all: index.files};
    const pending = prepareBatches({...index, stages}, () => true, () => true);
    const files = new Map();
    await Promise.all(stages.all.map(async ([name, size]) => {
        const parts = pending.get(name);
        const path = parts ? name : "batches/" + name + ".bin";
        const sha256 = parts ? name.slice("batches/".length, -4) : name;
        const bytes = await download(base + path, {size, sha256});
        if (!parts) files.set(name, bytes);
        else {
            unpackBatch(files, name, bytes, parts);
            await Promise.all(parts.map(([key]) => verifyBytes(key, files.get(key), key)));
        }
    }));
    return files;
}

// 使用宿主默认字体，按行批量读回新字格的透明度。
export function canvasFont(createCanvas, count = 256) {
    let canvas, ctx;
    function prepare(w, h, size) {
        if (!canvas) canvas = createCanvas();
        if (canvas.width < w) canvas.width = w;
        if (canvas.height < h) canvas.height = h;
        if (!ctx) ctx = canvas.getContext("2d", {willReadFrequently: true});
        ctx.font = size + "px sans-serif";
        ctx.fillStyle = "#fff";
        ctx.textAlign = "left";
        ctx.textBaseline = "alphabetic";
    }
    return {
        font_widths() {
            prepare(1, 1, 100);
            const widths = new Uint16Array(count);
            for (let c = 32; c < widths.length; c++) widths[c] = Math.round(ctx.measureText(String.fromCharCode(c)).width * 10);
            return widths;
        },
        font_pixels(size, side, cells) {
            const count = cells.length / 3;
            if (!count) return new Uint8Array();
            const cols = Math.min(count, Math.max(1, Math.floor(512 / side)));
            const w = cols * side, h = Math.ceil(count / cols) * side;
            prepare(w, h, size);
            ctx.clearRect(0, 0, w, h);
            for (let i = 0; i < count; i++) {
                ctx.fillText(String.fromCharCode(cells[i*3]), i % cols * side + cells[i*3+1],
                    Math.floor(i / cols) * side + cells[i*3+2]);
            }
            const data = ctx.getImageData(0, 0, w, h).data;
            const mask = new Uint8Array(count * side * side);
            let pos = 0;
            for (let i = 0; i < count; i++) {
                const start = Math.floor(i / cols) * side * w + i % cols * side;
                for (let y = 0; y < side; y++) {
                    let off = 4 * (start + y * w) + 3;
                    for (let x = 0; x < side; x++, off += 4) mask[pos++] = data[off];
                }
            }
            return mask;
        },
    };
}
