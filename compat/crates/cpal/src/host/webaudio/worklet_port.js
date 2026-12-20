registerProcessor("CpalPortProcessor", class extends AudioWorkletProcessor {
    constructor() {
        super();
        this.queue = [];
        this.offset = 0;
        this.port.onmessage = ({data}) => this.queue.push(new Float32Array(data));
    }

    process(_inputs, [channels]) {
        if (!channels.length) return true;
        let written = 0;
        while (written < channels[0].length && this.queue.length) {
            const samples = this.queue[0];
            const count = Math.min(channels[0].length - written, (samples.length - this.offset) / channels.length);
            for (let i = 0; i < count; ++i) {
                for (let channel = 0; channel < channels.length; ++channel) {
                    channels[channel][written + i] = samples[this.offset++];
                }
            }
            written += count;
            if (this.offset === samples.length) {
                this.queue.shift();
                this.offset = 0;
                this.port.postMessage(samples.buffer, [samples.buffer]);
            }
        }
        return true;
    }
});
