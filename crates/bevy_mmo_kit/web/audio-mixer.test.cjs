const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, 'audio-mixer.js'), 'utf8');

function processor() {
    let Mixer;
    class Worklet {
        constructor() {
            this.messages = [];
            this.port = { postMessage: message => this.messages.push(message) };
        }
    }
    vm.runInNewContext(source, {
        AudioWorkletProcessor: Worklet,
        sampleRate: 48000,
        registerProcessor(name, constructor) {
            assert.equal(name, 'GameAudioMixer');
            Mixer = constructor;
        },
    });
    const mixer = new Mixer();
    return {
        send(data, transfer = []) { mixer.port.onmessage({ data: structuredClone(data, { transfer }) }); },
        render(frames) {
            const channels = [new Float32Array(frames), new Float32Array(frames)];
            assert(mixer.process([], [channels]));
            return channels.map(channel => Array.from(channel));
        },
        messages: mixer.messages,
    };
}

for (const shared of [false, true]) {
    test(`${shared ? '共享' : '转移'}音频缓冲只上传一次并在 Worklet 持续混音`, () => {
        const out = processor();
        const buffer = new (shared ? SharedArrayBuffer : ArrayBuffer)(4 * 4);
        const clip = new Float32Array(buffer);
        clip.set([0.25, 0.5, 0.75, 1]);
        out.send({ kind: 'clip', id: 1, channels: [clip] }, shared ? [] : [buffer]);
        assert.equal(buffer.byteLength, shared ? 16 : 0);
        out.send({ kind: 'start', id: 2, clip: 1, start: 1, length: 2, repeat: true, gain: 0.5, speed: 1, paused: false });
        out.send({ kind: 'release', id: 1 });
        assert.deepEqual(out.render(5), [[0.25, 0.375, 0.25, 0.375, 0.25], [0.25, 0.375, 0.25, 0.375, 0.25]]);
        out.send({ kind: 'pause', id: 2, value: true });
        assert.deepEqual(out.render(1), [[0], [0]]);
        out.send({ kind: 'pause', id: 2, value: false });
        assert.deepEqual(out.render(1), [[0.375], [0.375]]);
        out.send({ kind: 'stop', id: 2 });
        assert.deepEqual(out.render(1), [[0], [0]]);
    });
}

test('一次性声源按速度推进并通知游戏清理', () => {
    const out = processor();
    out.send({ kind: 'clip', id: 1, channels: [Float32Array.of(0, 1, 0), Float32Array.of(1, 0, 1)] });
    out.send({ kind: 'start', id: 2, clip: 1, start: 0, length: 3, repeat: false, gain: 1, speed: 0.5, paused: false });
    assert.deepEqual(out.render(7), [[0, 0.5, 1, 0.5, 0, 0, 0], [1, 0.5, 0, 0.5, 1, 1, 0]]);
    assert.equal(out.messages.length, 1);
    assert.equal(out.messages[0].kind, 'ended');
    assert.equal(out.messages[0].frames, 6);
});
