// RIDX v1. The MessagePack envelope holds small properties and byte views into
// the input. Large tables are LE columns, never arrays of JS objects.
export function readResourceIndex(input, low, hostTables = false) {
    const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
    const fail = () => { throw Error("Invalid resource index"); };
    if (bytes.length < 16 || view.getUint32(0) !== 0x52494458 || view.getUint16(4, true) !== 1 ||
        view.getUint16(6, true) !== (Number(low) | (hostTables ? 6 : 0)) ||
        view.getUint32(8, true) !== bytes.length - 16) fail();
    const crcTable = new Uint32Array(256);
    for (let i = 0; i < 256; i++) {
        let c = i;
        for (let j = 0; j < 8; j++) c = (c >>> 1) ^ ((c & 1) ? 0xedb88320 : 0);
        crcTable[i] = c;
    }
    let crc = -1;
    for (let i = 16; i < bytes.length; i++) crc = crcTable[(crc ^ bytes[i]) & 255] ^ (crc >>> 8);
    if ((~crc >>> 0) !== view.getUint32(12, true)) fail();

    const decoder = new TextDecoder("utf-8", {fatal: true, ignoreBOM: true});
    let cursor = 16;
    function take(n) {
        const start = cursor;
        cursor += n;
        if (cursor > bytes.length) fail();
        return start;
    }
    function length(n) {
        if (n === 1) return bytes[take(1)];
        if (n === 2) return view.getUint16(take(2));
        return view.getUint32(take(4));
    }
    function slice(n) {
        return bytes.subarray(take(n), cursor);
    }
    function value(depth) {
        if (depth > 32) fail();
        const t = length(1);
        if (t <= 127) return t;
        if (t >= 224) return t - 256;
        if (t === 192) return null;
        if (t === 194 || t === 195) return t === 195;
        if (t >= 196 && t <= 198) return slice(length(1 << (t - 196)));
        if (t === 203) return view.getFloat64(take(8));
        if (t >= 204 && t <= 206) return length(1 << (t - 204));
        if (t === 208) return view.getInt8(take(1));
        if (t === 209) return view.getInt16(take(2));
        if (t === 210) return view.getInt32(take(4));
        if (t === 207 || t === 211) {
            const hi = t === 207 ? length(4) : view.getInt32(take(4));
            const v = hi * 4294967296 + length(4);
            if (!Number.isSafeInteger(v)) fail();
            return v;
        }
        if (t >= 160 && t < 192) return decoder.decode(slice(t - 160));
        if (t >= 217 && t <= 219) return decoder.decode(slice(length(1 << (t - 217))));
        const map = (t >= 128 && t < 144) || t === 222 || t === 223;
        if (!map && !(t >= 144 && t < 160) && t !== 220 && t !== 221) fail();
        const count = t < 160 ? t & 15 : length(t & 1 ? 4 : 2);
        if (count > bytes.length - cursor) fail();
        if (!map) {
            const result = [];
            for (let i = 0; i < count; i++) result.push(value(depth + 1));
            return result;
        }
        const result = Object.create(null);
        for (let i = 0; i < count; i++) {
            const key = value(depth + 1);
            if (typeof key !== "string" || key in result) fail();
            result[key] = value(depth + 1);
        }
        return result;
    }
    const fields = value(0);
    if (cursor !== bytes.length || !Array.isArray(fields) || fields.length !== 10) fail();
    const [meta, paths, sizes, labels, starts, members, bases, codes, packed, pages] = fields;
    function column(data, count) {
        if (!(data instanceof Uint8Array) || data.length % 4 ||
            (count !== undefined && data.length !== count * 4)) fail();
        return new DataView(data.buffer, data.byteOffset, data.length);
    }
    const get = (col, i) => col.getUint32(i * 4, true);
    function bounds(data, count, end) {
        const offsets = column(data, count + 1);
        if (get(offsets, 0) !== 0 || get(offsets, count) !== end) fail();
        for (let i = 0; i < count; i++) if (get(offsets, i) > get(offsets, i + 1)) fail();
        return offsets;
    }
    function idColumn(data, limit) {
        const width = limit <= 65536 ? 2 : 4;
        if (!(data instanceof Uint8Array) || data.length % width) fail();
        const view = new DataView(data.buffer, data.byteOffset, data.length);
        const count = data.length / width;
        function at(i) {
            const id = width === 2 ? view.getUint16(i * 2, true) : get(view, i);
            if (id >= limit) fail();
            return id;
        }
        return {count, at};
    }
    const hex = Array.from({length: 256}, (_, x) => x.toString(16).padStart(2, "0"));
    function hexString(raw, start, n) {
        const pairs = [];
        for (let i = start; i < start + n; i++) pairs.push(hex[raw[i]]);
        return pairs.join("");
    }
    function names([offsets, raw, order, patterns]) {
        const count = offsets.length / 4 - 1, sorted = idColumn(order, count);
        if (sorted.count !== count || !(raw instanceof Uint8Array)) fail();
        const table = bounds(offsets, count, raw.length);
        const cache = new Array(count);
        function at(i) {
            if (!(i >= 0 && i < count)) fail();
            if (cache[i] === undefined) {
                const start = get(table, i), end = get(table, i + 1);
                if (raw[start] === 255) {
                    const pair = patterns[raw[start + 1]];
                    if (end !== start + 34 || !pair) fail();
                    cache[i] = pair[0] + hexString(raw, start + 2, 32) + pair[1];
                } else cache[i] = decoder.decode(raw.subarray(start, end));
            }
            return cache[i];
        }
        function find(name) {
            let left = 0, right = count;
            while (left < right) {
                const mid = (left + right) >>> 1, id = sorted.at(mid), s = at(id);
                if (s === name) return id;
                if (s < name) left = mid + 1;
                else right = mid;
            }
            return -1;
        }
        return {at, find, count};
    }
    const keys = names(paths), groups = names(labels), lengths = column(sizes);
    const count = lengths.byteLength / 4, ids = idColumn(members, count);
    const offsets = bounds(starts, groups.count, ids.count), urls = column(codes, keys.count);
    if (count > keys.count || Boolean(packed) !== hostTables || Boolean(pages) !== hostTables) fail();
    function fileAt(i) {
        if (!Number.isInteger(i) || i < 0 || i >= count) fail();
        return [keys.at(i), get(lengths, i)];
    }
    function stage(name, rows) {
        const id = groups.find(name);
        if (id < 0) return undefined;
        const result = [];
        for (let j = get(offsets, id); j < get(offsets, id + 1); j++) {
            const i = ids.at(j);
            result.push(rows ? rows[i] : fileAt(i));
        }
        return result;
    }
    function override(name) {
        const id = keys.find(name);
        if (id < 0) return undefined;
        const n = urls.getInt32(id * 4, true);
        if (!n) return undefined;
        const base = bases[Math.abs(n) - 1];
        if (typeof base !== "string") fail();
        return n > 0 ? base + name : base;
    }
    const index = {meta, count, fileAt, stage, override, hasOverrides: bases.length > 0,
        stageCount: groups.count, stageName: groups.at, keyCount: keys.count, keyAt: keys.at};
    if (hostTables) {
        const positions = column(packed[0], keys.count), hashes = packed[1];
        const sizes = column(packed[2]), n = sizes.byteLength / 4, raw = column(packed[3], n);
        if (hashes.length !== n * 16) fail();
        function digest(i) {
            if (i >= n) fail();
            return hexString(hashes, i * 16, 16);
        }
        function position(name) {
            const id = keys.find(name);
            return id < 0 ? -1 : get(positions, id) - 1;
        }
        index.hasCompressed = name => position(name) >= 0;
        index.compressed = name => {
            const i = position(name);
            if (i < 0) return undefined;
            const entry = [digest(i), get(sizes, i)];
            if (get(raw, i)) entry.push(get(raw, i));
            return entry;
        };
        index.digests = function* () { for (let i = 0; i < n; i++) yield digest(i); };
        const labels = idColumn(pages[0], keys.count), files = idColumn(pages[2], count), total = files.count;
        index.batchCount = labels.count;
        const starts = bounds(pages[1], index.batchCount, total);
        const from = column(pages[3], total), size = column(pages[4], total);
        index.batchName = i => keys.at(labels.at(i));
        index.batch = i => {
            if (!Number.isInteger(i) || i < 0 || i >= index.batchCount) fail();
            const rows = [];
            for (let j = get(starts, i); j < get(starts, i + 1); j++) {
                const id = files.at(j), offset = get(from, j), length = get(size, j);
                if (id >= count || !length || offset + length > get(lengths, id)) fail();
                rows.push([keys.at(id), offset, length]);
            }
            return [index.batchName(i), rows];
        };
    }
    return index;
}

// Browsers read only requested stages. Store host edits (e.g. a different
// login stage) separately, without modifying the immutable index.
export function webManifest(bytes, low) {
    const index = readResourceIndex(bytes, low);
    const edits = Object.create(null);
    const stages = new Proxy(edits, {
        get(target, key) {
            if (typeof key !== "string" || key in target) return target[key];
            return index.stage(key);
        },
    });
    const files = {
        *[Symbol.iterator]() {
            for (let i = 0; i < index.count; i++) yield index.fileAt(i);
        },
    };
    return {...index.meta, index, stages, files};
}
