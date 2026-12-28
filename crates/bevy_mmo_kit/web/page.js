// 网页入口页的共用外壳：失败诊断、资源阶段加载、贴图套改写、启动画面、传输与 bevy_mmo 命名空间。
// 地图名、阶段划分、传输写入钩子、标题与游戏专属接口由各游戏入口给出。
// 传输层同样带版本号：站点只给 game.html、client.js、backend.js 加 no-cache，
// transport.js 会被浏览器按启发式缓存留着旧版，新外壳就得用旧传输层。
// 入口脚本本身带版本号（game.html 里 import "./client.js?v=…"，client.js 再 import "./page.js?v=…&a=…"）。
// v 是脚本版本：改入口脚本就换它，这里引用的 transport.js 与 backend.js 跟着一起换地址。
// a 是资源版本：清单与 Wasm 的地址用它在对象存储上取新版，胶水的版本号与它保持一致。
// 两个分开是因为改脚本不该让所有设备重下 8.9 MB 的 Wasm；换构建时必须同时改 a，
// 否则旧 Wasm 配新胶水会直接起不来。
// 对象存储的响应没有 Cache-Control，浏览器会按 Last-Modified 启发式把旧响应当新鲜留着、不回源：
// 旧清单配新资源会报“长度与清单不符”，旧 Wasm 配新胶水直接起不来。换个地址才能保证取到新版。
// 入口没给版本号时地址保持原样，本机联调与不带版本号的入口不受影响。
const entryParams = new URL(import.meta.url).searchParams;
const scriptVersion = entryParams.get("v");
const assetVersion = entryParams.get("a") || scriptVersion;
const script = file => scriptVersion ? file + "?v=" + encodeURIComponent(scriptVersion) : file;
const [{createTransport, createTextInput}, {compileModule, detectBackend, wasmName, diagnose, rememberBackend, forcedBackend, prepareWebGL2, prepareBatches, unpackBatch}, {audioSupport, audioBridge}] =
    await Promise.all([import(script("./transport.js")), import(script("./backend.js")), import(script("./audio.js"))]);
const versioned = url => assetVersion ? url + (url.includes("?") ? "&" : "?") + "v=" + assetVersion : url;

// 单个文件这么久没有任何新字节就算卡住，重连重试。取资源没有超时的话，
// 一个挂住的请求会让整张图永远停在“正在进入”。
const STALL_MS = 20000;
const ATTEMPTS = 3;

// 进入登录场景前卡住超过这么久，就把诊断面板弹出来。只弹面板、不判失败：
// 引擎可能只是慢，failure() 会关掉传输并停在提示页，那样就再也进不去了。
// 面板没弹出来说明主线程被同步卡住（定时器跑不动），那是另一类问题。
const STARTUP_WATCHDOG_MS = 90000;

// 控制台里的错误与警告原样留一份：渲染失败（着色器编译不过、设备丢失、绑定组越限）多数只在控制台里
// 报错、不抛异常，页面上的提示看不出来。进场景后黑屏时只能靠这份记录定位，所以从模块加载起就记。
// 按级别分开留：错误与警告各 60 条，普通日志 20 条，启动那一批日志不会把后面的渲染错误挤掉。
// 同一条内容只记一次并累计次数：渲染报错常常每帧报一次，全量留存会把最早那条挤掉。
const CONSOLE_LIMIT = {error: 60, warn: 60, log: 20};
const consoleLog = {error: [], warn: [], log: []};
function recordConsole(level, args) {
    const text = args.map(value => {
        if (typeof value === "string") return value;
        if (value instanceof Error) return value.message || String(value);
        try {
            return JSON.stringify(value) ?? String(value);
        } catch {
            return String(value);
        }
    }).join(" ");
    // 面板自己打印的那份诊断不进记录，否则每次重收都会把上一份挤掉。
    if (text.startsWith("[bevy_mmo] 诊断信息")) return;
    const entries = consoleLog[level] ?? consoleLog.log;
    const line = text.slice(0, 400);
    const same = entries.find(entry => entry.line === line);
    if (same) {
        same.count++;
        return;
    }
    entries.push({line, count: 1, time: performance.now()});
    const limit = CONSOLE_LIMIT[level] ?? 60;
    if (entries.length > limit) entries.shift();
}
for (const level of ["error", "warn", "log"]) {
    const original = console[level].bind(console);
    console[level] = (...args) => {
        recordConsole(level, args);
        original(...args);
    };
}

function fitResolution(canvas) {
    // 让 winit 根据布局尺寸和 DPR 计算画布，避免设备像素盒与浏览器报告的 DPR 不一致。
    Reflect.deleteProperty(ResizeObserverEntry.prototype, "devicePixelContentBoxSize");
    const forced = new URL(location.href).searchParams.get("res");
    if (forced === "full") return () => 1;

    const requestedRatio = Number(forced);
    if (Number.isFinite(requestedRatio) && requestedRatio > 0) {
        const deviceRatio = window.devicePixelRatio || 1;
        globalThis.__bevy_mmoRealPixelRatio = deviceRatio;
        const renderRatio = Math.min(deviceRatio, requestedRatio);
        Object.defineProperty(window, "devicePixelRatio", {get: () => renderRatio, configurable: true});
        return () => 1;
    }

    // 全屏整个网页，保留画布父容器的尺寸上限。画布自身进入全屏时浏览器会强制将它设成窗口大小。
    const page = document.documentElement;
    for (const method of ["requestFullscreen", "webkitRequestFullscreen"]) {
        if (typeof canvas[method] === "function" && typeof page[method] === "function") {
            canvas[method] = page[method].bind(page);
        }
    }
    const frame = canvas.parentElement;
    frame.style.transformOrigin = "0 0";
    let scale = 1;
    function resize() {
        const {innerWidth: width, innerHeight: height, devicePixelRatio: ratio} = window;
        const fit = Math.min(1, 2560 / (width * ratio), 1440 / (height * ratio));
        // Bevy 的画布跟随父容器布局尺寸。浏览器把超出 2K 的画面等比铺满，同时转换指针坐标。
        frame.style.width = fit < 1 ? width * fit + "px" : "";
        frame.style.height = fit < 1 ? height * fit + "px" : "";
        scale = 1 / fit;
        frame.style.transform = fit < 1 ? "scale(" + scale + ")" : "";
    }
    function watchPixelRatio() {
        matchMedia("(resolution: " + devicePixelRatio + "dppx)").addEventListener("change", () => {
            resize();
            watchPixelRatio();
        }, {once: true});
    }
    resize();
    window.addEventListener("resize", resize);
    watchPixelRatio();
    return () => scale;
}

// 记录游戏自己向浏览器要的图形资源：适配器、设备、画布上下文与尺寸变化。
// 引擎在 Wasm 里失败时不一定往控制台写东西（网页构建可以不带日志订阅），
// 从浏览器这一侧记下每次调用的结果，进不去时能看出是卡在取适配器、取设备还是设备丢了。
const gpuCalls = [];
function noteGpu(text) {
    gpuCalls.push({line: text, time: performance.now()});
    if (gpuCalls.length > 60) gpuCalls.shift();
}
// 出现图形错误时由页面外壳自动打开诊断面板：引擎遇到校验错误会直接退出，
// 页面不会报错，等 90 秒看门狗太慢。同一场只叫一次。
let gpuErrorNotified = false;
let onGpuError = null;
function notifyGpuError() {
    if (gpuErrorNotified) return;
    gpuErrorNotified = true;
    onGpuError?.();
}

// 启动阶段出现图形错误就自动改用 WebGL2 重载：WebGPU 的着色器在部分浏览器上编译不过，
// 引擎会直接退出，让玩家自己找按钮没有意义。同一场只自动换一次，换过去还出错就停在诊断面板。

function autoSwitchToWebGl(storageKey) {
    try {
        if (sessionStorage.getItem(storageKey + "-backend-auto") === "1") return false;
        sessionStorage.setItem(storageKey + "-backend-auto", "1");
    } catch {
        // 读不到会话存储时按没换过处理；下面仍会换一次，URL 参数兜底。
    }
    rememberBackend("webgl2", storageKey);
    let persisted = false;
    try {
        persisted = localStorage.getItem(storageKey + "-backend") === "webgl2";
    } catch {
        persisted = false;
    }
    if (persisted) {
        location.reload();
    } else {
        const target = new URL(location.href);
        target.searchParams.set("backend", "webgl2");
        location.replace(target);
    }
    return true;
}
function clearAutoSwitch(storageKey) {
    try {
        sessionStorage.removeItem(storageKey + "-backend-auto");
    } catch {
        // 忽略：读不到会话存储时下次仍按没换过处理。
    }
}
if (navigator.gpu) {
    const requestAdapter = navigator.gpu.requestAdapter.bind(navigator.gpu);
    navigator.gpu.requestAdapter = async options => {
        noteGpu("请求适配器" + (options ? " " + JSON.stringify(options) : ""));
        try {
            const adapter = await requestAdapter(options);
            noteGpu(adapter ? "取到适配器，特性：" + [...adapter.features].join(",") : "适配器为 null");
            return adapter;
        } catch (error) {
            noteGpu("取适配器出错：" + String(error?.message ?? error));
            throw error;
        }
    };
}
if (globalThis.GPUAdapter) {
    const requestDevice = GPUAdapter.prototype.requestDevice;
    GPUAdapter.prototype.requestDevice = async function (descriptor) {
        const features = descriptor?.requiredFeatures ? [...descriptor.requiredFeatures].join(",") : "无";
        noteGpu("请求设备，要求特性：" + features);
        try {
            const device = await requestDevice.call(this, descriptor);
            noteGpu("设备创建成功");
            device.addEventListener?.("uncapturederror", event => {
                noteGpu("未捕获的 WebGPU 错误：" + String(event.error?.message ?? event.error ?? event));
                notifyGpuError();
            });
            device.lost?.then(info => noteGpu("设备丢失：" + String(info?.reason ?? "") + " " + String(info?.message ?? "")));
            return device;
        } catch (error) {
            noteGpu("设备创建失败：" + String(error?.message ?? error));
            throw error;
        }
    };
}
// 着色器模块编译不过时，浏览器只在管线创建处报一句“Invalid ShaderModule”，
// 具体哪一行、什么原因要读模块自己的编译信息。这里逐个模块读一次，原文带行号记下来。
let shaderModules = 0;
if (globalThis.GPUDevice) {
    const createShaderModule = GPUDevice.prototype.createShaderModule;
    GPUDevice.prototype.createShaderModule = function (descriptor) {
        const module = createShaderModule.call(this, descriptor);
        shaderModules++;
        const label = descriptor?.label || "未命名";
        const code = typeof descriptor?.code === "string" ? descriptor.code : "";
        module.getCompilationInfo?.().then(info => {
            for (const message of info.messages ?? []) {
                if (message.type !== "error" && message.type !== "warning") continue;
                const line = message.lineNum ?? 0;
                const source = code.split("\n")[line - 1]?.trim().slice(0, 160) ?? "";
                noteGpu("着色器 " + label + "（" + code.length + " 字节）" + message.type + " 第 " + line + " 行：" +
                    String(message.message).slice(0, 300) + (source ? "｜" + source : ""));
                if (message.type === "error") notifyGpuError();
            }
        }).catch(error => noteGpu("读着色器 " + label + " 编译信息失败：" + String(error?.message ?? error)));
        return module;
    };
}
const getContext = HTMLCanvasElement.prototype.getContext;
HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
    const context = getContext.call(this, type, ...rest);
    if (this.id === "game") noteGpu("画布 #game 取 " + type + " 上下文：" + (context ? "成功" : "null"));
    return context;
};

export function createPage(config) {
    const {
        wasmBase,
        storageKey = "bevy_mmo",
        textureDirs,
        mapNames = {},
        sceneStages,
        readyStages = [],
        progressStages = [],
        manifestPath = "/manifest.json",
        graphicsMobile,
        useFirstVertex = false,
        batchStage,
        immutableAsset,
        retainAsset,
        requireAudioWorklet = false,
        onWrite,
        onManifest,
        extra = {},
        dom = {},
    } = config;
    const stage = document.querySelector(dom.stage ?? "#stage");
    const cover = document.querySelector(dom.cover ?? "#cover");
    const screen = document.querySelector(dom.screen ?? "section");
    const status = document.querySelector(dom.status ?? "#stage p");
    const progress = document.querySelector(dom.progress ?? "progress");
    const canvas = document.querySelector(dom.canvas ?? "#game");
    const displayScale = fitResolution(canvas);
    const files = new Map();
    // 贴图发了两套：ASTC 4×4 与 BC7。设备支持哪一套就只取那一套，清单与引擎里的键统一按套改写。
    // 只有 KTX2 有两套；enhanced/ 下的其它文件（如榕树透明度缓存 canopy-alpha.bin）只有一份，键不能改写。
    let textureSet = "astc";
    function textureKey(key) {
        if (!key.endsWith(".ktx2")) return key;
        for (const [set, dir] of Object.entries(textureDirs)) {
            if (key.startsWith(dir)) return set === textureSet ? key : textureDirs[textureSet] + key.slice(dir.length);
        }
        return key;
    }
    let port, gameEndpoint, failed = false;
    let mouseCancelled = false;
    // 失败时写进诊断信息：停在哪一步、后端怎么判的。
    let phase = "启动";
    let backendNote = "未完成";
    let audioBlocked = false;
    const embedded = window !== window.top;
    const {capabilities: audio, shared: sharedAudio, missing} = audioSupport();
    // 实际选中的后端与是否按指定选的：面板里据此给出“改用 WebGL2”或“恢复自动选择”。
    let chosenBackend, backendForced = false;
    let manifest, pendingScene;
    const maps = new Set();
    let releaseCover = () => {};
    // 资源放在对象存储上时按文件直取，不做合并打包；本机联调走同源路径。
    let resourceBase = "";
    let stageLabel = "";
    // 启动各阶段的耗时与是否已进入登录场景，诊断面板里原样报出来：
    // 卡在“初始化引擎”这类没有进度的提示上时，只有阶段记录能看出停在哪一步。
    let started = 0, readyDone = false, watchdog;
    const marks = [];
    const text_edits = createTextInput(canvas, displayScale);
    const transport = createTransport(onWrite, () => gameEndpoint);

    function failure(reason) {
        if (failed) return;
        failed = true;
        clearTimeout(watchdog);
        stage.hidden = false;
        stage.classList.add("error");
        progress.hidden = true;
        status.textContent = String(reason) + (audioBlocked ? "" : "。请刷新重试。");
        transport.closeAll();
        showDiagnostics(reason);
    }

    // 启动阶段也给出提示：封面画完之后到登录场景出现之间要下载并编译 Wasm、加载登录资源，
    // 没有提示时"慢"和"卡死"在画面上完全一样，出问题时也看不到停在哪一步。
    function showPhase(text) {
        phase = text;
        if (started) marks.push(text + " " + ((performance.now() - started) / 1000).toFixed(1) + " 秒");
        // 引擎在第 6 帧才报就绪，可能早于胶水初始化返回；已经进入登录场景后不能再把提示遮罩叫回来。
        if (failed || readyDone) return;
        stageLabel = text;
        stage.hidden = false;
        progress.hidden = false;
        progress.removeAttribute("value");
        status.textContent = text;
    }

    // 启动看门狗：到点还没进入登录场景就把这台设备实际探测到的能力显示出来。
    function armStartupWatchdog() {
        clearTimeout(watchdog);
        watchdog = setTimeout(() => {
            if (readyDone || failed) return;
            showDiagnostics("启动超过 " + STARTUP_WATCHDOG_MS / 1000 + " 秒仍未进入登录场景");
        }, STARTUP_WATCHDOG_MS);
    }

    // 帧回调计数：页面在后台或息屏时浏览器会停掉帧回调，引擎的帧循环跟着停，
    // 表现就是一直停在最后一步。诊断里报出次数，能区分“帧循环没跑”和“帧在跑但引擎没就绪”。
    let frames = 0;
    let canvasSize = "";
    function countFrames() {
        frames++;
        // 画布尺寸变化也记下来：引擎建好窗口后 wgpu 会按算出的尺寸设画布宽高，
        // 尺寸一直没变说明窗口没建起来。
        const size = canvas.width + "×" + canvas.height;
        if (size !== canvasSize) {
            canvasSize = size;
            noteGpu("画布 #game 尺寸 " + size);
        }
        requestAnimationFrame(countFrames);
    }

    // 两次帧回调后继续。帧回调被节流（后台标签页、省电模式）时最多等一秒，不能一直停在这里。
    function nextFrame() {
        return new Promise(done => {
            const timer = setTimeout(done, 1000);
            requestAnimationFrame(() => requestAnimationFrame(() => { clearTimeout(timer); done(); }));
        });
    }

    // 进不去时把这台设备实际探测到的能力显示出来，可整段复制。页面提示只能给出方向，
    // 真正缺的是哪一项只有这台设备自己知道。
    let diagnosing = false;
    // 当前所在的地图：加载中的按加载中报，已就绪的按列表报。
    function sceneNote() {
        const name = map => mapNames[map] ?? "地图 " + map;
        if (pendingScene) return name(pendingScene.map) + (pendingScene.loading ? "（加载中）" : "（资源已取完）");
        if (maps.size) return [...maps].map(name).join("、") + "（已就绪）";
        return "未进入地图";
    }
    // 控制台记录按级别报出，每条带首次出现的秒数，重复的合并成一条并写明次数。
    function consoleNote(level) {
        const entries = consoleLog[level];
        if (!entries.length) return "无";
        return "\n  " + entries.map(entry => {
            const at = started ? ((entry.time - started) / 1000).toFixed(1) + " 秒 " : "";
            return at + entry.line + (entry.count > 1 ? "（重复 " + entry.count + " 次）" : "");
        }).join("\n  ");
    }
    // 浏览器这一侧看到的图形调用：适配器、设备、上下文与画布尺寸，按发生顺序报出。
    function gpuNote() {
        if (!gpuCalls.length) return "无";
        return "\n  " + gpuCalls.map(entry => {
            const at = started ? ((entry.time - started) / 1000).toFixed(1) + " 秒 " : "";
            return at + entry.line;
        }).join("\n  ");
    }
    // 入口页被浏览器缓存成旧版时没有这块面板，这里现建一块，保证诊断信息照样看得到。
    // 复制与关闭两个按钮按缺什么补什么：缓存的旧页面里只有复制按钮时也能补上关闭。
    function diagnosticsBox() {
        let box = document.querySelector("#diag");
        if (!box) {
            box = document.createElement("div");
            box.id = "diag";
            box.style.cssText = "position:fixed;top:4%;left:4%;right:4%;max-height:46vh;display:flex;flex-direction:column;" +
                "gap:6px;padding:10px 12px;background:#0d1417f2;border:1px solid #b49455;border-radius:4px;z-index:10";
            const title = document.createElement("p");
            title.textContent = "诊断信息 · 请整段复制发回，便于确认这台设备缺的是哪一项";
            title.style.fontSize = "13px";
            const output = document.createElement("textarea");
            output.id = "diag-text";
            output.readOnly = true;
            output.style.cssText = "flex:1;min-height:120px;width:100%;resize:none;padding:8px;background:#06090b;" +
                "color:#d8e6ea;border:1px solid #3d4a4f;font:12px/1.5 ui-monospace,Menlo,Consolas,monospace;" +
                "white-space:pre;overflow:auto";
            box.append(title, output);
            document.body.append(box);
        }
        const output = box.querySelector("#diag-text");
        let copy = box.querySelector("#diag-copy");
        if (!copy) {
            copy = document.createElement("button");
            copy.id = "diag-copy";
            copy.type = "button";
            copy.textContent = "复制";
            copy.style.cssText = "align-self:flex-end;padding:4px 14px;background:#b49455;color:#160f0a;" +
                "border:0;border-radius:3px;font:13px system-ui";
            box.append(copy);
        }
        let close = box.querySelector("#diag-close");
        if (!close) {
            close = document.createElement("button");
            close.id = "diag-close";
            close.type = "button";
            close.textContent = "关闭";
            close.style.cssText = "align-self:flex-start;padding:4px 14px;background:transparent;color:#d8e6ea;" +
                "border:1px solid #3d4a4f;border-radius:3px;font:13px system-ui";
            box.append(close);
        }
        let swap = box.querySelector("#diag-swap");
        if (!swap) {
            swap = document.createElement("button");
            swap.id = "diag-swap";
            swap.type = "button";
            swap.style.cssText = "align-self:flex-start;padding:4px 14px;background:#b49455;color:#160f0a;" +
                "border:0;border-radius:3px;font:13px system-ui";
            box.append(swap);
        }
        let direct = box.querySelector("#diag-direct");
        if (!direct && audioBlocked && embedded) {
            direct = document.createElement("a");
            direct.id = "diag-direct";
            direct.href = location.href;
            direct.target = "_blank";
            direct.rel = "noopener";
            direct.style.cssText = "align-self:flex-start;padding:4px 14px;background:#b49455;color:#160f0a;border-radius:3px;font:13px system-ui";
            direct.textContent = "在新标签页打开游戏";
            box.append(direct);
        }
        return {box, output, copy, close, swap};
    }
    // refresh 为真时允许重收一遍：手动打开面板要看最新的控制台记录，不能被上一次收集挡住。
    async function showDiagnostics(reason, refresh = false) {
        if (diagnosing && !refresh) return;
        diagnosing = true;
        try {
            const {box, output, copy, close, swap} = diagnosticsBox();
            box.hidden = false;
            output.value = "正在收集诊断信息…";
            const head = [
                "阶段：" + phase,
                "失败原因：" + String(reason),
                "后端判定：" + backendNote,
                "打开方式：" + (embedded ? "嵌入页面" : "独立页面"),
                "独立音频环境：" + Object.entries(audio).map(([name, available]) =>
                    name + "=" + (available ? "有" : "无")).join("，"),
                ...(requireAudioWorklet ? ["音频传输：" + (sharedAudio ? "共享缓冲区 AudioWorklet" : "可转移缓冲区 AudioWorklet")] : []),
                "已进入登录场景：" + (readyDone ? "是" : "否"),
                "启动用时：" + (started ? ((performance.now() - started) / 1000).toFixed(1) + " 秒" : "未开始"),
                "页面可见性：" + document.visibilityState + "，启动后帧回调 " + frames + " 次",
                "当前场景：" + sceneNote(),
                "渲染像素比：设备 " + (globalThis.__bevy_mmoRealPixelRatio ?? devicePixelRatio) +
                    "，引擎 " + devicePixelRatio + "，画面放大 " + displayScale().toFixed(3) + " 倍",
                "画布：" + canvas.width + "×" + canvas.height + "，不可交互 " + (canvas.inert ? "是" : "否") +
                    "，提示框可见 " + (stage.hidden ? "否" : "是") + "，封面可见 " + (screen.hidden ? "否" : "是"),
                "阶段记录：" + (marks.length ? marks.join(" → ") : "无"),
                "图形调用记录（着色器模块 " + shaderModules + " 个）：" + gpuNote(),
                "控制台错误：" + consoleNote("error"),
                "控制台警告：" + consoleNote("warn"),
                "控制台日志：" + consoleNote("log")
            ];
            let report;
            try {
                report = head.concat(await diagnose()).join("\n");
            } catch (error) {
                report = head.concat("诊断信息收集失败：" + String(error)).join("\n");
            }
            output.value = report;
            console.error("[bevy_mmo] 诊断信息\n" + report);
            copy.onclick = async () => {
                output.select();
                try {
                    await navigator.clipboard.writeText(output.value);
                    copy.textContent = "已复制";
                } catch {
                    copy.textContent = "已选中，请长按复制";
                }
            };
            close.onclick = () => { box.hidden = true; };
            // WebGPU 的着色器在部分浏览器上编译不过（引擎直接退出），给一条改用 WebGL2 的路；
            // 已经按指定选了后端时，同一个按钮改成恢复自动选择。
            if (chosenBackend === "webgpu") {
                swap.hidden = false;
                swap.textContent = "改用 WebGL2 重新载入";
                swap.onclick = () => { rememberBackend("webgl2", storageKey); location.reload(); };
            } else if (backendForced) {
                swap.hidden = false;
                swap.textContent = "恢复自动选择并重载";
                swap.onclick = () => { clearAutoSwitch(storageKey); rememberBackend(null, storageKey); location.reload(); };
            } else {
                swap.hidden = true;
            }
        } finally {
            diagnosing = false;
        }
    }

    const bridge = {
        text_edits, load_scene, map_ready,
        take_mouse_cancellation() {
            const cancelled = mouseCancelled;
            mouseCancelled = false;
            return cancelled;
        },
        quit() {
            transport.closeAll();
            pendingScene = undefined;
            canvas.inert = true;
            screen.hidden = true;
            progress.hidden = true;
            status.textContent = "已离开游戏";
            stage.hidden = false;
            window.close();
        },
        switching: () => !!pendingScene?.loading,
        scene_visible(map) {
            const scene = pendingScene;
            // 一帧可消化多次切图回包，最终显示的地图可能已在缓存中。
            if (!scene || scene.loading || !maps.has(map)) return;
            requestAnimationFrame(() => requestAnimationFrame(() => {
                if (!failed && pendingScene === scene) {
                    pendingScene = undefined;
                    stage.hidden = true;
                    canvas.inert = false;
                    canvas.focus();
                }
            }));
        },
        game_port: () => port,
        // 本机静态服明确给出认证模式。已发布站点由完整游戏端点和站点配置决定。
        platform_required: () => manifest.platformLogin ?? (Boolean(manifest.game) ||
            !["127.0.0.1", "localhost", "[::1]"].includes(location.hostname)),
        file: key => files.get(textureKey(key)),
        ...audioBridge(sharedAudio),
        ready() {
            readyDone = true;
            clearTimeout(watchdog);
            if (!failed) {
                screen.hidden = true;
                stage.hidden = true;
                releaseCover();
                phase = "加载预览与公共资源";
                requestAnimationFrame(() => readyStages
                    .reduce((chain, tag) => chain.then(() => loadStage(tag)), Promise.resolve())
                    .catch(failure));
                requestAnimationFrame(() => canvas.focus());
                // 遮罩收起之后再收诊断，否则那一刻会报成“封面可见 是”。
                if (autoDiag) openDiagnostics();
            }
        },
        failure, ...transport, ...extra
    };
    globalThis.bevy_mmo = bridge;

    window.addEventListener("error", event => failure(event.message));
    window.addEventListener("unhandledrejection", event => failure(event.reason));
    canvas.addEventListener("contextmenu", event => event.preventDefault());
    // 上下文丢失不抛异常，页面不会自己报错，记进控制台记录。
    canvas.addEventListener("webglcontextlost", () => recordConsole("error", ["WebGL 上下文丢失"]));
    // 手动打开诊断面板：连点左上角 5 下、按 F9，或地址带 ?diag=1。
    // 进场景后黑屏这类渲染失败不抛异常，页面不会自己报错，只能由用户手动叫出来。
    // 只认左上角这一小块：战斗中连点是常态，全屏计数会把面板误叫出来。
    const openDiagnostics = () => showDiagnostics("手动打开诊断面板", true);
    const autoDiag = new URL(location.href).searchParams.has("diag");
    let taps = [];
    window.addEventListener("pointerdown", event => {
        if (event.clientX > 160 || event.clientY > 160) return;
        const now = performance.now();
        taps = taps.filter(time => now - time < 2000);
        taps.push(now);
        if (taps.length >= 5) {
            taps = [];
            openDiagnostics();
        }
    }, true);
    window.addEventListener("keydown", event => {
        if (event.key !== "F9") return;
        event.preventDefault();
        openDiagnostics();
    });
    // 地址带 ?diag=1 时自动打开：进入登录场景时开一次，5 秒后再收一次，取先到的那个。
    if (autoDiag) setTimeout(openDiagnostics, 5000);
    // 引擎遇到图形校验错误会直接退出，页面不会报错。启动阶段出现这类错误就自动换 WebGL2 重载；
    // 已经换过一次、玩家明确指定了 WebGPU、或已经进入登录场景时，改为弹出诊断面板。
    onGpuError = () => {
        if (!readyDone && chosenBackend === "webgpu" && forcedBackend(storageKey) !== "webgpu" && autoSwitchToWebGl(storageKey)) return;
        setTimeout(() => showDiagnostics("图形错误自动弹出诊断面板", true), 2000);
    };
    // 画布失焦或捕获中断时，松开可能发生在游戏以外。
    let mousePointer;
    let canvasHadFocus = false;
    canvas.addEventListener("pointerdown", event => {
        if (event.pointerType === "mouse") mousePointer = event.pointerId;
    });
    window.addEventListener("pointerup", event => {
        if (event.pointerId !== mousePointer) return;
        if (event.target === canvas) mousePointer = undefined;
        else cancelMouse();
    }, true);
    function cancelMouse() {
        mousePointer = undefined;
        mouseCancelled = true;
    }
    function suspendMouse() {
        if (document.activeElement === canvas) canvasHadFocus = true;
        cancelMouse();
    }
    function resumeMouse() {
        if (document.hidden || !document.hasFocus()) return;
        if (canvasHadFocus && document.activeElement === document.body) {
            canvas.focus({preventScroll: true});
        }
        canvasHadFocus = false;
    }
    canvas.addEventListener("blur", event => {
        // 软键盘输入框仍属于游戏。鼠标松开时它接回焦点，不能取消画布刚收到的点击。
        if (!text_edits.isProxyFocus(event.relatedTarget)) cancelMouse();
    });
    window.addEventListener("blur", suspendMouse);
    window.addEventListener("focus", resumeMouse);
    document.addEventListener("visibilitychange", () => {
        if (document.hidden) suspendMouse();
        else resumeMouse();
    });
    canvas.addEventListener("pointercancel", event => {
        if (event.pointerType === "mouse") cancelMouse();
    });
    canvas.addEventListener("lostpointercapture", event => {
        if (event.pointerId === mousePointer) cancelMouse();
    });
    canvas.addEventListener("pointerenter", event => {
        if (event.pointerId === mousePointer && event.buttons === 0) cancelMouse();
    });

    async function fetchFile(path) {
        const response = await fetch(path);
        if (!response.ok) throw new Error(path + " 请求失败 " + response.status);
        return response;
    }

    // wasm 优先从对象存储取。服务器出口只有约 250KB/s，wasm 体积直接决定首屏时间。
    // 对象存储上没有这个对象、或跨域被拒时，回落到站点自身的 wasm。
    // 浏览器不支持 WebGPU 时改用 WebGL2 那份构建。
    async function compileWasm(backend) {
        const name = wasmName(wasmBase, backend);
        const urls = manifest.wasm_base
            ? [versioned(manifest.wasm_base + "/" + name), versioned("/" + name)]
            : [versioned("/" + name)];
        // 下载进度显示在提示里：卡住时能看出是对象存储那条路没数据，还是已经取完在编译。
        return compileModule(urls, bytes => {
            if (!failed) status.textContent = phase + " · 已取 " + (bytes / 1048576).toFixed(1) + " MB";
        });
    }

    // 同一资源既可能由地图解析器读取，也可能由 Bevy 按 URL 读取。
    // 资源键在两次发布之间会变（阻挡、地表等数据图），对象存储的响应又没有 Cache-Control：
    // 浏览器按启发式留着的旧响应不回来核对，要么与新清单的字节数不符直接报错，要么悄悄用上旧数据。
    // 仅宿主确认不可变的对象可直接复用缓存。其余逐个回源核对。
    const networkFetch = window.fetch.bind(window);
    let batches;
    const retained = new Map();
    const cacheMode = object => immutableAsset?.(object) ? "force-cache" : "no-cache";
    const responseFor = bytes => new Response(bytes, {headers:{"Content-Length":String(bytes.length)}});
    const pageAssets = new URL("assets/", location.href).pathname;
    window.fetch = (input, options) => {
        const url = new URL(input instanceof Request ? input.url : input, location.href);
        const assetPrefix = url.pathname.startsWith(pageAssets) ? pageAssets :
            (url.pathname.startsWith("/assets/") ? "/assets/" : "");
        if (url.origin === location.origin && assetPrefix &&
            (options?.method || input.method || "GET") === "GET") {
            const key = textureKey(decodeURIComponent(url.pathname.slice(assetPrefix.length)));
            const bytes = files.get(key);
            if (bytes) return Promise.resolve(responseFor(bytes));
            if (retained.has(key)) return loadFile(key, retained.get(key)).then(responseFor);
            // 内存里没有的资源按改写后的键取，对象存储与本机入口都一样。
            // 用原始地址回落会取到另一套贴图：BC 套下按需加载的界面与角色贴图会拿到 ASTC。
            const object = manifest?.resource_overrides?.[key] ?? key;
            return networkFetch(resourceBase ? resourceBase + "/" + object : assetPrefix + object, {...options, cache: cacheMode(object)});
        }
        return networkFetch(input, options);
    };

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

    async function fetchResource(key, size) {
        const object = manifest.resource_overrides?.[key] ?? key;
        const url = resourceBase ? resourceBase + "/" + object : "/assets/" + object;
        let last;
        for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
            const controller = new AbortController();
            let timer;
            const arm = () => {
                clearTimeout(timer);
                timer = setTimeout(() => controller.abort(new Error("传输停滞 " + STALL_MS / 1000 + " 秒")), STALL_MS);
            };
            try {
                arm();
                const response = await networkFetch(url, {signal: controller.signal, cache: cacheMode(object)});
                if (!response.ok) throw new Error(key + " 请求失败 " + response.status);
                const bytes = await readAll(response, arm);
                if (size !== undefined && bytes.byteLength !== size) {
                    throw new Error(key + " 长度 " + bytes.byteLength + " 与清单的 " + size + " 不符");
                }
                return bytes;
            } catch (error) {
                last = error;
                if (attempt < ATTEMPTS && stageLabel) {
                    status.textContent = stageLabel + " · 重试 " + key + "（第 " + attempt + " 次）";
                }
            } finally {
                clearTimeout(timer);
            }
        }
        throw last;
    }

    // 阶段里的文件逐个取回。清单给出每个阶段的文件与原始字节数。
    // 预载与登录可能同时请求同一模型。校验成功后才写入内存，失败时允许下次登录重试。
    const loading = new Map();
    function loadFile(key, size) {
        if (!loading.has(key)) {
            const promise = fetchResource(key, size).then(bytes => {
                const parts = batches?.get(key);
                if (parts) {
                    unpackBatch(files, key, bytes, parts);
                    batches.delete(key);
                }
                files.set(key, bytes);
                return bytes;
            }).finally(() => loading.delete(key));
            loading.set(key, promise);
        }
        return loading.get(key);
    }

    async function loadStage(...tags) {
        const wanted = new Map();
        for (const tag of tags.flat()) {
            const list = manifest.stages[tag];
            if (!list?.length) throw new Error("未登记的资源组 " + tag);
            // 阶段表同时登记了两套贴图，只取本机支持的那一套。
            for (const [key, size] of list) if (textureKey(key) === key) wanted.set(key, size);
        }
        const entries = [...wanted];
        const tracked = tags.some(tag => progressStages.includes(tag));
        const total = entries.reduce((sum, [, size]) => sum + size, 0);
        let done = 0, received = 0;
        if (tracked) {
            progress.max = total;
            progress.value = 0;
        }
        let cursor = 0;
        async function worker() {
            while (cursor < entries.length) {
                const [key, size] = entries[cursor++];
                if (!files.has(key)) await loadFile(key, size);
                if (tracked) {
                    done++;
                    received += size;
                    progress.value += size;
                    // 遮罩上给出已取文件数，卡住时能看出停在哪一步。
                    status.textContent = stageLabel + " · 已取 " + done + "/" + entries.length + " 个文件 · " +
                        (received / 1048576).toFixed(1) + " MB";
                }
            }
        }
        await Promise.all([worker(), worker(), worker(), worker()]);
        if (tracked) status.textContent = stageLabel + " · 资源就绪，等待进入场景";
    }

    function load_scene(map) {
        if (map === 0) return loadStage(...sceneStages(0));
        if (!mapNames[map] || !manifest.stages[map]?.length) return Promise.reject(new Error("未登记的地图 " + map));
        if (pendingScene?.loading) {
            if (pendingScene.map === map) return pendingScene.loading;
            return Promise.reject(new Error("地图切换重叠"));
        }
        const scene = {map, loading: null};
        pendingScene = scene;
        canvas.inert = true;
        stageLabel = "正在进入" + mapNames[map];
        phase = stageLabel;
        status.textContent = stageLabel;
        stage.hidden = false;
        scene.loading = loadStage(...sceneStages(map)).then(() => {
            maps.add(map);
            scene.loading = null;
        });
        scene.loading.catch(failure);
        return scene.loading;
    }

    function map_ready(map) {
        if (maps.has(map)) return true;
        if (!pendingScene?.loading) load_scene(map);
        return false;
    }

    // 用登录页本身的贴图顶层绘制启动画面，不等待 Wasm 编译或地图请求。
    async function showLogin(backend) {
        const bytes = files.get(textureKey(manifest.cover));
        const header = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
        const w = header.getUint32(20,true), h = header.getUint32(24,true);
        const width = Math.ceil(w/4)*4, height = Math.ceil(h/4)*4;
        const offset = Number(header.getBigUint64(80,true));
        // vkFormat：ASTC 4×4 sRGB 是 158，BC7 sRGB 是 146。两者每行字节数都是宽度 ×4。
        if (header.getUint32(12,true) !== (textureSet === "bc" ? 146 : 158) ||
            Number(header.getBigUint64(88,true)) !== width*height)
            throw new Error("登录画面贴图格式或尺寸错误");
        if (backend.backend === "webgpu") {
            await showLoginWebGpu(backend.adapter, bytes.subarray(offset, offset+width*height), w, h, width, height);
        } else {
            await showLoginWebGl(bytes.subarray(offset, offset+width*height), w, h, width, height);
        }
    }

    // WebGPU 路径：逐像素复制编码色值，源和目标视图均按 unorm 处理。贴图套按适配器能力取 ASTC 或 BC7。
    async function showLoginWebGpu(adapter, data, w, h, width, height) {
        // ASTC 4×4 与 BC7 的块都是 4×4、16 字节，每行字节数同为宽度 ×4，只有格式与所需特性不同。
        const bc = textureSet === "bc";
        const device = await adapter.requestDevice({requiredFeatures:[bc ? "texture-compression-bc" : "texture-compression-astc"]});
        device.pushErrorScope("validation");
        const context = cover.getContext("webgpu");
        cover.width = w; cover.height = h;
        const format = navigator.gpu.getPreferredCanvasFormat();
        context.configure({device, format, alphaMode:"opaque"});
        const tex = device.createTexture({size:[width,height], format: bc ? "bc7-rgba-unorm" : "astc-4x4-unorm",
            usage:GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING});
        device.queue.writeTexture({texture:tex}, data,
            {bytesPerRow:width*4}, [width,height]);
        const module = device.createShaderModule({code:`
            @group(0) @binding(0) var img:texture_2d<f32>;
            @vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
                return vec4f(f32((i<<1u)&2u)*2.-1., f32(i&2u)*2.-1.,0.,1.);
            }
            @fragment fn fs(@builtin(position) p:vec4f)->@location(0) vec4f {
                return textureLoad(img,vec2i(p.xy),0);
            }`});
        const pipeline = await device.createRenderPipelineAsync({layout:"auto",vertex:{module,entryPoint:"vs"},
            fragment:{module,entryPoint:"fs",targets:[{format}]}});
        const encoder=device.createCommandEncoder();
        const pass=encoder.beginRenderPass({colorAttachments:[{view:context.getCurrentTexture().createView(),
            loadOp:"clear",storeOp:"store",clearValue:[0,0,0,1]}]});
        pass.setPipeline(pipeline);
        pass.setBindGroup(0,device.createBindGroup({layout:pipeline.getBindGroupLayout(0),
            entries:[{binding:0,resource:tex.createView()}]}));
        pass.draw(3); pass.end();
        device.queue.submit([encoder.finish()]);
        const error=await device.popErrorScope();
        if (error) throw new Error(error.message);
        releaseCover=()=>{context.unconfigure();tex.destroy();device.destroy()};
        await nextFrame();
    }

    // WebGL2 路径：同一份贴图用压缩纹理扩展上传，再用一个全屏三角形贴出。
    async function showLoginWebGl(data, w, h, width, height) {
        cover.width = w; cover.height = h;
        const gl = cover.getContext("webgl2", {alpha:false, antialias:false, depth:false});
        if (!gl) throw new Error("无法创建 WebGL2 上下文");
        const extension = gl.getExtension(textureSet === "bc" ? "EXT_texture_compression_bptc" : "WEBGL_compressed_texture_astc");
        const internal = extension?.[textureSet === "bc" ? "COMPRESSED_RGBA_BPTC_UNORM_EXT" : "COMPRESSED_RGBA_ASTC_4x4_KHR"];
        if (internal === undefined) throw new Error("浏览器缺少登录画面所需的贴图压缩扩展");
        const texture = gl.createTexture();
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.compressedTexImage2D(gl.TEXTURE_2D, 0, internal, width, height, 0, data);
        // 压缩纹理只能最近邻取样，边缘按夹取处理。
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        const program = gl.createProgram();
        for (const [type, source] of [[gl.VERTEX_SHADER, `#version 300 es
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`], [gl.FRAGMENT_SHADER, `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D img;
uniform int rows;
out vec4 color;
void main() {
    // GL 的纹理第 0 行在下方，翻转后与原图方向一致。
    int row = rows - 1 - int(gl_FragCoord.y);
    color = texelFetch(img, ivec2(int(gl_FragCoord.x), row), 0);
}`]]) {
            const shader = gl.createShader(type);
            gl.shaderSource(shader, source);
            gl.compileShader(shader);
            if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS))
                throw new Error(gl.getShaderInfoLog(shader) || "封面着色器编译失败");
            gl.attachShader(program, shader);
        }
        gl.linkProgram(program);
        if (!gl.getProgramParameter(program, gl.LINK_STATUS))
            throw new Error(gl.getProgramInfoLog(program) || "封面着色器链接失败");
        gl.useProgram(program);
        gl.uniform1i(gl.getUniformLocation(program, "img"), 0);
        gl.uniform1i(gl.getUniformLocation(program, "rows"), height);
        gl.viewport(0, 0, w, h);
        gl.clearColor(0, 0, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        const error = gl.getError();
        if (error) throw new Error("封面绘制失败 " + error);
        releaseCover=()=>{gl.getExtension("WEBGL_lose_context")?.loseContext();gl.deleteTexture(texture);gl.deleteProgram(program)};
        await nextFrame();
    }

    async function start(init) {
        started = performance.now();
        armStartupWatchdog();
        requestAnimationFrame(countFrames);
        if (requireAudioWorklet) {
            if (missing.length) {
                showPhase("检查独立音频环境");
                audioBlocked = true;
                throw new Error("独立音频线程不可用，缺少 " + missing.join("、") +
                    (embedded ? "。请在新标签页打开游戏" : "。请在支持这些能力的浏览器中直接打开游戏页"));
            }
        }
        showPhase("探测图形后端与读取资源清单");
        const probe = detectBackend(storageKey, undefined, graphicsMobile);
        const readManifest = path => fetchFile(versioned(path)).then(response => response.json());
        const selectedManifest = typeof manifestPath === "function"
            ? probe.then(backend => backend.backend ? readManifest(manifestPath(backend)) : undefined)
            : readManifest(manifestPath);
        const [backend, index] = await Promise.all([probe, selectedManifest]);
        backendNote = backend.backend
            ? backend.backend + " · " + backend.textures + " 贴图" + (backend.forced ? "（按指定）" : "") +
                (backend.reason ? "（" + backend.reason + "）" : "")
            : "没有可用后端（" + backend.reason + "）";
        chosenBackend = backend.backend;
        backendForced = Boolean(backend.forced);
        if (!backend.backend) throw "此设备无法进入：" + backend.reason
            + "。游戏贴图是 ASTC 或 BC7 压缩格式，需要支持其中一种的浏览器与图形设备";
        textureSet = backend.textures;
        manifest = index;
        port = manifest.port;
        resourceBase = manifest.resource_base || "";
        gameEndpoint = manifest.game || ("ws://127.0.0.1:" + port + "/game");
        onManifest?.(manifest, backend);
        if (batchStage) {
            const excluded = Object.entries(textureDirs).filter(([set]) => set !== textureSet).map(([, dir]) => dir);
            batches = prepareBatches(manifest, batchStage, key => !excluded.some(dir => key.startsWith(dir)));
        }
        if (retainAsset) {
            for (const [key, size] of manifest.files) {
                if (retainAsset(key) && textureKey(key) === key) retained.set(key, size);
            }
        }
        showPhase("加载封面资源");
        await loadStage("cover");
        showPhase("绘制登录画面");
        await showLogin(backend);
        performance.mark(storageKey + "-login-cover");
        showPhase("编译 Wasm 并加载登录资源");
        const [wasm] = await Promise.all([
            compileWasm(backend.backend),
            loadStage("login")
        ]);
        // 两份构建的导入表不同，胶水必须与各自的 Wasm 配对。
        // 入口把“取胶水”和“实例化 Wasm”分成两个阶段报回来，卡住时能看出停在哪一步。
        showPhase("初始化引擎");
        if (useFirstVertex && backend.backend === "webgl2") prepareWebGL2(canvas);
        await init(backend.backend === "webgl2" ? wasmBase + "_webgl.js" : wasmBase + ".js", {module_or_path:wasm}, showPhase);
        showPhase("等待进入登录场景");
    }

    return {bridge, files, loadStage, start: init => start(init).catch(failure)};
}
