// 音频上下文收到播放请求后，由浏览器的可信输入和前台事件恢复输出。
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
            if (this.state !== "closed" && !this.#pending) {
                this.#pending = new AbortController();
                const {signal} = this.#pending;
                const retry = () => {
                    if (this.state !== "suspended" && this.state !== "interrupted") return;
                    super.resume().catch(error => {
                        if (!signal.aborted) console.warn("音频恢复失败", error);
                    });
                };
                const gesture = event => {
                    if (event.isTrusted && !event.repeat && !event.isComposing) retry();
                };
                for (const name of ["pointerdown", "pointerup", "touchend", "keydown", "click"]) {
                    window.addEventListener(name, gesture, {capture: true, passive: true, signal});
                }
                document.addEventListener("visibilitychange", () => {
                    if (document.visibilityState === "visible") retry();
                }, {signal});
                this.addEventListener("statechange", () => {
                    if (this.state === "closed") this.#stopListening();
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

// 每段音频只解码和递交一次。两种传输均由同一个 AudioWorklet 独立混音。
export function createGameAudio(shared) {
    const Audio = installAudioGesture();
    const context = new Audio();
    const version = new URL(import.meta.url).search;
    const clips = new Map();
    const voices = new Map();
    const budget = 32 * 1024 * 1024;
    let nextClip = 0, nextVoice = 0, residentBytes = 0, node;

    const ready = context.audioWorklet.addModule(new URL('./audio-mixer.js' + version, import.meta.url)).then(() => {
        node = new AudioWorkletNode(context, 'GameAudioMixer', { numberOfInputs: 0, outputChannelCount: [2] });
        node.port.onmessage = ({ data }) => {
            if (data.kind === 'ended') {
                const voice = voices.get(data.id);
                if (voice) {
                    voice.ended = true;
                    voice.position = (data.frames || 0) / context.sampleRate;
                    releaseClip(voice);
                }
            } else if (data.kind === 'position') {
                for (const [id, frames] of data.positions) {
                    const voice = voices.get(id);
                    if (voice && !voice.ended) {
                        voice.position = frames / context.sampleRate;
                        voice.reportedAt = context.currentTime;
                    }
                }
            }
        };
        node.connect(context.destination);
    });
    ready.catch(error => console.error('音频混音线程启动失败', error));
    context.resume().catch(error => console.warn('音频恢复失败', error));

    function trim() {
        for (const [key, clip] of clips) {
            if (residentBytes <= budget) break;
            if (clip.users || !clip.bytes) continue;
            clips.delete(key);
            residentBytes -= clip.bytes;
            node?.port.postMessage({ kind: 'release', id: clip.id });
        }
    }

    function releaseClip(voice) {
        if (!voice.clip) return;
        voice.clip.users--;
        voice.clip = undefined;
        trim();
    }

    function clipFor(key, encoded) {
        let clip = clips.get(key);
        if (clip) {
            clips.delete(key);
            clips.set(key, clip);
            return clip;
        }
        clip = { id: ++nextClip, bytes: 0, users: 0, promise: undefined };
        clips.set(key, clip);
        const data = encoded.slice().buffer;
        clip.promise = Promise.all([ready, context.decodeAudioData(data)]).then(([, decoded]) => {
            const channels = Array.from({ length: Math.min(decoded.numberOfChannels, 2) }, (_, index) => {
                const ArrayType = shared ? SharedArrayBuffer : ArrayBuffer;
                const channel = new Float32Array(new ArrayType(decoded.length * 4));
                channel.set(decoded.getChannelData(index));
                return channel;
            });
            clip.bytes = channels.reduce((size, channel) => size + channel.byteLength, 0);
            residentBytes += clip.bytes;
            node.port.postMessage({ kind: 'clip', id: clip.id, channels }, shared ? [] : channels.map(channel => channel.buffer));
            trim();
        }).catch(error => {
            if (clips.get(key) === clip) clips.delete(key);
            throw error;
        });
        return clip;
    }

    function start(key, encoded, gain, speed, paused, repeat, startTime, duration) {
        const id = ++nextVoice;
        const clip = clipFor(key, encoded);
        clip.users++;
        const voice = { clip, gain, speed, paused, sent: false, ended: false, position: 0, reportedAt: undefined };
        voices.set(id, voice);
        clip.promise.then(() => {
            if (!voices.has(id)) return;
            voice.sent = true;
            node.port.postMessage({ kind: 'start', id, clip: clip.id, gain: voice.gain,
                speed: voice.speed, paused: voice.paused, repeat,
                start: Math.round(startTime * context.sampleRate), length: Math.round(duration * context.sampleRate) });
        }).catch(error => {
            voice.ended = true;
            releaseClip(voice);
            console.error('音频素材解码失败', key, error);
        });
        return id;
    }

    function position(id) {
        const voice = voices.get(id);
        if (!voice) return 0;
        const additional = voice.paused || voice.ended || voice.reportedAt === undefined ? 0 : context.currentTime - voice.reportedAt;
        return voice.position + additional;
    }

    function control(id, kind, value) {
        const voice = voices.get(id);
        if (!voice) return;
        if (kind === 'stop') {
            voices.delete(id);
            releaseClip(voice);
        } else if (kind === 'pause') {
            voice.position = position(id);
            voice.paused = value;
            if (voice.reportedAt !== undefined) voice.reportedAt = context.currentTime;
        } else {
            voice[kind] = value;
        }
        if (voice.sent) node.port.postMessage({ kind, id, value });
    }

    return { start, position, control, ended: id => voices.get(id)?.ended ?? true };
}

// 传输选择只影响 PCM 缓冲区，普通 Wasm 内存和图形后端与它无关。
export function audioSupport() {
    const Audio = globalThis.AudioContext ?? globalThis.webkitAudioContext;
    const audio = {
        "跨源隔离": globalThis.crossOriginIsolated === true,
        SharedArrayBuffer: typeof globalThis.SharedArrayBuffer === "function",
        "AudioContext.audioWorklet": typeof Audio === "function" && "audioWorklet" in Audio.prototype,
        AudioWorklet: typeof globalThis.AudioWorklet === "function",
        AudioWorkletNode: typeof globalThis.AudioWorkletNode === "function",
    };
    const sharedAudio = audio["跨源隔离"] && audio.SharedArrayBuffer;
    const missing = Object.keys(audio).filter(name => !audio[name] &&
        name !== "跨源隔离" && name !== "SharedArrayBuffer");
    return {capabilities: audio, shared: sharedAudio, missing};
}

export function audioBridge(sharedAudio) {
    let gameAudio;
    return {
        audio_start(...args) {
            gameAudio ??= createGameAudio(sharedAudio);
            return gameAudio.start(...args);
        },
        audio_position: id => gameAudio?.position(id) ?? 0,
        audio_ended: id => gameAudio?.ended(id) ?? true,
        audio_control: (id, name, value) => gameAudio?.control(id, name, name === "pause" ? value !== 0 : value),
    };
}
