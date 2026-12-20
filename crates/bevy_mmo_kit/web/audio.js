// 仅供当前 wasm-bindgen 模块的 lAudioContext 使用。播放意图来自 CPAL 的 resume()。
export function installAudioGesture() {
    const Native = globalThis.AudioContext ?? globalThis.webkitAudioContext;
    if (!Native) return undefined;

    // CPAL 在 ended 时续接下一段混音。浏览器关闭上下文后仍可能派发最后两段的 ended。
    // 在 CPAL 注册回调前安装检查，只拦截本模块已关闭的输出流。
    function checkStream(event) {
        if (event.currentTarget.context.state === "closed") event.stopImmediatePropagation();
    }

    return class GameAudioContext extends Native {
        createBufferSource() {
            const source = super.createBufferSource();
            source.addEventListener("ended", checkStream, {once: true});
            return source;
        }

        #pending;

        #stopListening() {
            this.#pending?.abort();
            this.#pending = undefined;
        }

        resume() {
            const result = super.resume();
            if (this.state === "suspended" && !this.#pending) {
                this.#pending = new AbortController();
                const {signal} = this.#pending;
                const retry = event => {
                    if (!event.isTrusted || event.repeat || event.isComposing) return;
                    if (this.state !== "suspended") return;
                    // 第一次请求可能一直未完成，必须在可信事件回调内同步重试。
                    super.resume().catch(error => {
                        if (!signal.aborted) console.warn("音频恢复失败", error);
                    });
                };
                for (const name of ["pointerdown", "pointerup", "touchend", "keydown", "click"]) {
                    window.addEventListener(name, retry, {capture: true, passive: true, signal});
                }
                this.addEventListener("statechange", () => {
                    if (this.state === "running" || this.state === "closed") this.#stopListening();
                }, {signal});
                window.addEventListener("pagehide", event => {
                    if (!event.persisted) this.#stopListening();
                }, {signal});
            }
            return result;
        }

        suspend() {
            this.#stopListening();
            return super.suspend();
        }

        close() {
            this.#stopListening();
            return super.close();
        }
    };
}
