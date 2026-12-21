// 音频线程持有曲目与播放位置。页面线程只提交资源和控制事件。
class GameAudioMixer extends AudioWorkletProcessor {
    #clips = new Map();
    #voices = new Map();
    #reportFrames = 0;

    constructor() {
        super();
        this.port.onmessage = ({ data }) => this.#apply(data);
    }

    #apply(message) {
        const { kind, id } = message;
        if (kind === 'clip') {
            this.#clips.set(id, message.channels);
            return;
        }
        if (kind === 'release') {
            // 播放中的声源持有自己的剪辑引用，淘汰缓存不会中断播放。
            this.#clips.delete(id);
            return;
        }
        if (kind === 'start') {
            const channels = this.#clips.get(message.clip);
            if (!channels?.[0]?.length) {
                this.port.postMessage({ kind: 'ended', id });
                return;
            }
            const start = Math.min(message.start, channels[0].length);
            const end = Math.min(start + message.length, channels[0].length);
            this.#voices.set(id, {
                channels, start, end, cursor: start, frames: 0,
                repeat: message.repeat, gain: message.gain, speed: message.speed, paused: message.paused,
            });
            return;
        }
        const voice = this.#voices.get(id);
        if (!voice) return;
        if (kind === 'stop') this.#voices.delete(id);
        if (kind === 'gain') voice.gain = message.value;
        if (kind === 'speed') voice.speed = message.value;
        if (kind === 'pause') voice.paused = message.value;
    }

    process(_inputs, outputs) {
        const output = outputs[0];
        if (!output?.length) return true;
        const count = output[0].length;
        for (const channel of output) channel.fill(0);
        for (const [id, voice] of this.#voices) {
            if (voice.paused) continue;
            const { channels, start, end, repeat, gain, speed } = voice;
            let cursor = voice.cursor;
            let rendered = 0;
            while (rendered < count && end > start) {
                if (cursor >= end) {
                    if (!repeat) break;
                    cursor = start + (cursor - start) % (end - start);
                }
                const floor = Math.floor(cursor);
                const next = floor + 1 < end ? floor + 1 : (repeat ? start : floor);
                const fraction = cursor - floor;
                for (let index = 0; index < output.length; index++) {
                    const channel = channels[index % channels.length];
                    const sample = channel[floor] + (channel[next] - channel[floor]) * fraction;
                    output[index][rendered] += sample * gain;
                }
                cursor += speed;
                rendered++;
            }
            voice.cursor = cursor;
            voice.frames += rendered;
            if (end <= start || (!repeat && cursor >= end)) {
                this.#voices.delete(id);
                this.port.postMessage({ kind: 'ended', id, frames: voice.frames });
            }
        }
        this.#reportFrames += count;
        if (this.#reportFrames >= sampleRate / 20) {
            this.#reportFrames = 0;
            if (this.#voices.size) {
                const positions = Array.from(this.#voices, ([id, voice]) => [id, voice.frames]);
                this.port.postMessage({ kind: 'position', positions });
            }
        }
        return true;
    }
}

registerProcessor('GameAudioMixer', GameAudioMixer);
