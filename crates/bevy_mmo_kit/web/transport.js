// 每个网页入口各自创建一组连接。保活消息由游戏在需要时开启。
function localEndpoint(port) {
    if (!Number.isInteger(port) || port < 1 || port > 65535) throw "本机游戏端口无效";
    return "ws://127.0.0.1:" + port + "/game";
}

export function createTransport(onWrite, endpointForPort = localEndpoint) {
    const sockets = new Map();
    const disconnected = "游戏服已断开，请检查网络或角色是否已在线";
    let serial = 0;

    function close(id) {
        const link = sockets.get(id);
        if (!link) return;
        clearInterval(link.heartbeat);
        sockets.delete(id);
        link.error ??= "游戏连接已断开";
        link.wake?.();
        link.ws.close();
    }

    function connection(id, reading = false) {
        const link = sockets.get(id);
        if (!link || link.error) throw link?.error || "游戏连接已断开";
        // 对端关闭后仍要按序交付已经收到的完整包。主动关闭和协议异常仍立即失败。
        if (link.closed && !(reading && link.head < link.queue.length)) throw disconnected;
        return link;
    }

    function until(link, test) {
        return new Promise((resolve, reject) => {
            const finish = error => {
                clearTimeout(timer);
                link.wake = null;
                if (error) reject(error);
                else resolve();
            };
            const timer = setTimeout(() => finish("等待游戏服响应超时"), 8000);
            link.wake = () => {
                if (link.error || test()) finish(link.error);
                else if (link.closed) finish(disconnected);
            };
            link.wake();
        });
    }

    async function connect(endpoint) {
        const id = ++serial;
        // 在用的 Wasm 传入本机端口。完整地址则直接使用，避免把端口解析成网页相对路径。
        const url = typeof endpoint === "number" ? endpointForPort(endpoint) : endpoint;
        const ws = new WebSocket(url);
        ws.binaryType = "arraybuffer";
        const link = {ws, queue: [], head: 0};
        sockets.set(id, link);
        ws.onmessage = ({data}) => {
            if (!(data instanceof ArrayBuffer) || data.byteLength > 65535 || link.queue.length - link.head >= 4096) {
                link.error = "游戏服消息格式或队列长度异常";
                ws.close();
            } else link.queue.push(new Uint8Array(data));
            link.wake?.();
        };
        ws.onclose = ws.onerror = () => {
            clearInterval(link.heartbeat);
            link.closed = true;
            link.wake?.();
        };
        ws.onopen = () => link.wake?.();
        try {
            await until(link, () => ws.readyState === WebSocket.OPEN);
            return id;
        } catch (error) {
            close(id);
            throw error;
        }
    }

    const closeAll = () => { for (const id of sockets.keys()) close(id); };
    window.addEventListener("pagehide", closeAll);
    return {
        connect, close, closeAll, game_endpoint: endpointForPort,
        wait(id) {
            const link = connection(id, true);
            return until(link, () => link.head < link.queue.length);
        },
        read(id) {
            const link = connection(id, true);
            if (link.head === link.queue.length) return;
            const packet = link.queue[link.head];
            link.queue[link.head++] = undefined;
            if (link.head === link.queue.length) {
                link.queue.length = 0;
                link.head = 0;
            } else if (link.head >= 256 && link.head * 2 >= link.queue.length) {
                // 连续收包时队列可能始终非空，只在读掉至少一半时移动剩余引用。
                link.queue = link.queue.slice(link.head);
                link.head = 0;
            }
            return packet;
        },
        write(id, bytes) {
            const link = connection(id);
            const {ws} = link;
            if (ws.readyState !== WebSocket.OPEN || ws.bufferedAmount > 65536) throw "游戏连接不可写";
            // WebSocket 不接收指向 Wasm 共享内存的视图，只在这一边界复制待发包。
            const packet = typeof SharedArrayBuffer === "function" && bytes.buffer instanceof SharedArrayBuffer
                ? Uint8Array.from(bytes) : bytes;
            ws.send(packet);
            link.sent = performance.now();
            onWrite?.(link, packet);
        }
    };
}

// 与 text_input.rs 配套。保留完整实体代次，销毁后复用同一索引也不能接收上个框的文字。
// 桌面端用 EditContext；触摸设备与没有 EditContext 的浏览器改用一个隐藏输入框，
// 软键盘只认这样的输入框，没有它平板上根本弹不出键盘。
export function createTextInput(canvas, displayScale = () => 1) {
    let field = 0, generation, allowIme, ctx, caretX, caretY, caretScale;
    let composing = false, edits = [];
    let proxy = null;
    let focusingProxy = false;
    const touch = globalThis.matchMedia?.("(hover: none), (pointer: coarse)").matches ?? false;
    let useProxy = touch || !globalThis.EditContext;

    // 退出文字编辑时浏览器可能把焦点留给正文。winit 此时会暂停前台帧时采样。
    // 不抢走页面其他控件的焦点，也不在切到后台或切换输入框时唤起画布。
    function resumeCanvas() {
        if (document.activeElement === document.body && !document.hidden && document.hasFocus()) {
            canvas.focus({preventScroll: true});
        }
    }

    function detach(keepProxyFocus = false) {
        field = 0;
        composing = false;
        edits = [];
        caretX = caretY = undefined;
        if (ctx) {
            ctx = null;
            canvas.editContext = null;
        }
        if (proxy) {
            if (!keepProxyFocus) proxy.blur();
            proxy.value = "";
        }
    }
    function attach() {
        const current = new EditContext();
        ctx = current;
        canvas.editContext = current;
        function clear() {
            current.updateText(0, current.text.length, "");
            current.updateSelection(0, 0);
        }
        current.addEventListener("compositionstart", () => {
            if (ctx === current) composing = true;
        });
        current.addEventListener("textupdate", event => {
            if (ctx !== current) return;
            edits.push(composing, composing ? current.text : event.text);
            if (!composing) clear();
        });
        current.addEventListener("compositionend", event => {
            if (ctx !== current) return;
            composing = false;
            edits.push(true, "");
            if (event.data) edits.push(false, event.data);
            clear();
        });
    }

    // 隐藏输入框：始终保持为空，文字与删除都交给游戏自己维护的文本。
    // 软键盘只认可见且可聚焦的输入框，所以不能用 display:none；字体小于 16 像素时 iOS 会缩放页面。
    function attachProxy() {
        if (proxy) return;
        const input = document.createElement("input");
        input.type = "text";
        input.autocomplete = "off";
        input.autocapitalize = "off";
        input.spellcheck = false;
        input.setAttribute("autocorrect", "off");
        input.setAttribute("aria-label", "游戏文字输入");
        input.style.cssText = "position:fixed;left:0;bottom:0;width:1px;height:1px;padding:0;border:0;margin:0;" +
            "opacity:0;font-size:16px;pointer-events:none;z-index:-1";
        document.body.append(input);
        proxy = input;
        // 焦点在代理时，画布收不到提交、取消与切换控件的按键。组合选词仍交给输入法。
        const forwarded = new Set();
        for (const type of ["keydown", "keyup"]) {
            input.addEventListener(type, event => {
                const code = event.code || event.key;
                if (type === "keydown") {
                    if (!field || composing || event.isComposing || event.keyCode === 229 ||
                        !["Enter", "NumpadEnter", "Escape", "Tab"].includes(code)) return;
                    forwarded.add(code);
                } else if (!forwarded.delete(code)) return;
                event.preventDefault();
                event.stopPropagation();
                canvas.dispatchEvent(new KeyboardEvent(type, event));
            });
        }
        input.addEventListener("blur", () => {
            for (const code of forwarded) {
                canvas.dispatchEvent(new KeyboardEvent("keyup", {code, key: code === "NumpadEnter" ? "Enter" : code, bubbles: true}));
            }
            forwarded.clear();
        });
        input.addEventListener("keydown", event => {
            if (!field || composing || event.isComposing) return;
            const shortcut = (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey;
            let kind;
            if (shortcut && event.code === "KeyA" && generation !== undefined) {
                kind = "all";
            } else if (!event.metaKey && !event.ctrlKey && !event.altKey) {
                if (event.key === "Backspace") kind = "backspace";
                if (event.key === "Delete") kind = "delete";
            }
            if (!kind) return;
            event.preventDefault();
            event.stopPropagation();
            edits.push(kind, "");
        });
        input.addEventListener("beforeinput", event => {
            if (!field) return;
            const kind = {
                deleteContentBackward: "backspace",
                deleteContentForward: "delete",
                deleteWordBackward: "backspace-word",
                deleteWordForward: "delete-word"
            }[event.inputType];
            if (!kind) return;
            // 输入框里没有内容可删，删除只能由游戏按自己的光标执行。
            event.preventDefault();
            edits.push(kind, "");
        });
        input.addEventListener("compositionstart", () => {
            if (field && allowIme) composing = true;
        });
        input.addEventListener("compositionupdate", event => {
            if (field && allowIme) edits.push(true, event.data ?? "");
        });
        input.addEventListener("compositionend", event => {
            if (!field || !allowIme) return;
            composing = false;
            edits.push(true, "");
            if (event.data) edits.push(false, event.data);
            input.value = "";
        });
        input.addEventListener("input", event => {
            // 预编辑期间改写 value 会使 Chromium 丢失组合区，后续收不到 compositionend。
            if (composing || event.isComposing) return;
            const value = input.value;
            input.value = "";
            if (field && value) edits.push(allowIme ? false : "paste", value);
        });
    }

    function focusProxy() {
        if (!proxy || !field || document.activeElement === proxy) return;
        focusingProxy = true;
        try {
            proxy.focus({preventScroll: true});
        } finally {
            focusingProxy = false;
        }
    }

    // 软键盘只在用户手势里聚焦的输入框上弹出，而字段要等游戏处理完这次点按才激活，
    // 所以手势结束时先试一次，再在随后的几帧里补。
    function focusSoon(event) {
        const touchGesture = event.pointerType === "touch" || event.type === "touchend" ||
            event.sourceCapabilities?.firesTouchEvents;
        if (!useProxy && touchGesture) {
            useProxy = true;
            if (field) {
                attachProxy();
                proxy.type = allowIme ? "text" : "password";
            }
        }
        if (!useProxy) return;
        if (!touchGesture) {
            // 鼠标松开先交给游戏处理，再恢复仍在编辑的输入框焦点。
            if (event.type === "pointerup") requestAnimationFrame(() => requestAnimationFrame(() => {
                if (document.activeElement === canvas) focusProxy();
            }));
            return;
        }
        focusProxy();
        requestAnimationFrame(focusProxy);
        setTimeout(focusProxy, 60);
        setTimeout(focusProxy, 180);
    }
    for (const type of ["pointerup", "touchend", "click"]) {
        canvas.addEventListener(type, focusSoon, {capture: true, passive: true});
    }

    canvas.addEventListener("keydown", event => {
        if (!field) return;
        if (composing || event.isComposing || event.keyCode === 229) {
            event.stopImmediatePropagation();
            return;
        }
        if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey) {
            // 浏览器可能在同一帧送达修饰键的按下与释放。按事件本身的状态判定全选。
            if (event.code === "KeyA" || event.key.toLowerCase() === "a") {
                // 已运行的三参数 Wasm 只认识组合输入事件，全选仍交由它自己的键盘处理。
                if (generation === undefined) return;
                event.preventDefault();
                event.stopImmediatePropagation();
                edits.push("all", "");
            } else if (event.code === "KeyV" || event.key.toLowerCase() === "v") {
                // 交给浏览器产生 paste，不让 winit 同时排队一次剪贴板读取。
                event.stopImmediatePropagation();
            }
        } else if (ctx && edits.length && !event.ctrlKey && !event.metaKey && !event.altKey && [...event.key].length === 1) {
            // 同帧的后续字符由 EditContext.textupdate 按发生次序交付。
            event.stopImmediatePropagation();
        }
    }, true);
    canvas.addEventListener("paste", event => {
        if (!field || !event.clipboardData) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        const value = event.clipboardData.getData("text/plain");
        if (value && !composing) edits.push(generation === undefined ? false : "paste", value);
    }, true);
    window.addEventListener("pagehide", () => detach());
    function text_edits(next, x, y, version, ime = true) {
        if (next !== field || generation !== version || ime !== allowIme || (ctx && useProxy)) {
            // 密码控件关闭 IME，但触屏仍需原生密码输入框才能打开软键盘。
            // 切换账号与密码时复用焦点，避免在触摸手势结束后重新打开软键盘。
            const finished = field && !next;
            detach(Boolean(next && useProxy));
            if (finished) resumeCanvas();
            field = next;
            generation = version;
            allowIme = ime;
            if (field && useProxy) {
                attachProxy();
                proxy.type = ime ? "text" : "password";
                focusProxy();
            } else if (field && ime) {
                attach();
            }
        }
        const scale = displayScale();
        if (ctx && (x !== caretX || y !== caretY || scale !== caretScale)) {
            const box = canvas.getBoundingClientRect();
            ctx.updateControlBounds(box);
            ctx.updateSelectionBounds(new DOMRect(box.left + x * scale, box.top + y * scale, 1, 1));
            caretX = x;
            caretY = y;
            caretScale = scale;
        }
        if (edits.length) {
            const batch = edits;
            edits = [];
            return batch;
        }
    }
    text_edits.isProxyFocus = target => (proxy !== null && target === proxy) || (target === null && focusingProxy);
    return text_edits;
}
