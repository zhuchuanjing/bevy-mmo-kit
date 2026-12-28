// Browser catalog for interface text, including pages shown before Wasm starts.
export function language(preferences) {
    for (const tag of preferences) {
        if (typeof tag !== "string") continue;
        try {
            const locale = new Intl.Locale(tag.replaceAll("_", "-"));
            if (locale.language === "zh") return locale.maximize().script === "Hant" ? "zh-Hant" : "zh";
            if (locale.language && locale.language !== "und") return locale.language;
        } catch {}
    }
}

// A field is a decimal argument index. Substitute exactly once, even for values containing braces.
const field = /\{(0|[1-9][0-9]*)\}/g;
function fields(text) {
    if (!/[{}]/.test(text)) return "";
    if (/[{}]/.test(text.replace(field, ""))) return null;
    return (text.match(field) || []).sort().join("");
}
export function compatible(source, value) {
    const ids = fields(source);
    return ids !== null && typeof value === "string" && !!value.trim() && fields(value) === ids;
}

export function format(template, args = []) {
    if (!/[{}]/.test(template)) return template;
    let valid = fields(template) !== null;
    const output = template.replace(field, (_, i) => {
        if (args[i] === undefined) valid = false;
        return args[i];
    });
    return valid ? output : undefined;
}

// Callers define which tokens must remain local, e.g. amounts, timestamps or names.
export function template(text, pattern) {
    if (/[{}]/.test(text)) throw new TypeError("Source contains reserved braces");
    const args = [];
    const source = text.replace(pattern, part => "{" + (args.push(part) - 1) + "}");
    return {source, args};
}

export class MemoryCache {
    #data = new Map();
    get(lang, source) { return this.#data.get(lang)?.get(source); }
    put(lang, source, value) {
        if (!this.#data.has(lang)) this.#data.set(lang, new Map());
        this.#data.get(lang).set(source, value);
    }
}

export class Catalog {
    #source;
    #language;
    #terms = new MemoryCache();
    #cache;
    #queue = new Set();
    #flight;
    #failed = new Set();
    #absent = new Set();
    #revision = 0;
    constructor(source, target, cache = new MemoryCache()) {
        this.#source = source;
        this.#language = target;
        this.#cache = cache;
    }
    get language() { return this.#language; }
    get revision() { return this.#revision; }
    get queued() { return this.#queue.size; }
    get failed() { return this.#failed.size; }
    select(lang) {
        if (lang === this.#language) return;
        this.#language = lang;
        this.reset();
    }
    reset() {
        this.#flight = undefined;
        this.#queue.clear();
        this.#failed.clear();
        this.#absent.clear();
        this.#revision++;
    }
    retry() {
        this.#failed.clear();
        this.#revision++;
    }
    insert(lang, source, value) {
        if (!compatible(source, value)) return false;
        this.#terms.put(lang, source, value);
        this.#revision++;
        return true;
    }
    // An empty result means that the provider explicitly has no such entry.
    render(source, args = []) {
        if (this.#source === this.#language) return format(source, args);
        const lang = this.#language;
        const value = this.#terms.get(lang, source) ?? this.#cache.get(lang, source);
        if (value !== undefined && compatible(source, value)) return format(value, args);
        if (this.#absent.has(source)) return "";
        const original = format(source, args);
        if (original !== undefined && source && this.#queue.size < 2048 &&
            !this.#failed.has(source) && !this.#flight?.words.includes(source)) this.#queue.add(source);
        return original;
    }
    take(limit, maxUnits = Infinity) {
        if (this.#flight || !this.queued || !(limit > 0)) return;
        const words = [];
        let size = 0;
        for (const word of this.#queue) {
            if (words.length >= limit) break;
            if (size + word.length > maxUnits) {
                if (words.length) break;
                throw new RangeError("Template exceeds batch capacity");
            }
            words.push(word);
            size += word.length;
            this.#queue.delete(word);
        }
        return this.#flight = Object.freeze({language:this.#language, words:Object.freeze(words)});
    }
    // Answers are ordered like batch.words. Omitted answers can be retried later.
    finish(batch, answers = []) {
        if (!batch || this.#flight !== batch) return 0;
        this.#flight = undefined;
        let accepted = 0;
        for (const [i, word] of batch.words.entries()) {
            const value = answers[i];
            if (value === "") this.#absent.add(word);
            else if (compatible(word, value)) {
                this.#cache.put(batch.language, word, value);
                accepted++;
            } else this.#failed.add(word);
        }
        this.#revision++;
        return accepted;
    }
}

// 保留原文，避免译文再次入队。仅刷新发生变化的子树，切换语言或收到词条后由宿主刷新全部。
export function observeText(roots, translate, exclude = "") {
    const original = new WeakMap();
    const skip = "script,style,select,textarea,[hidden],[contenteditable]" + (exclude ? "," + exclude : "");
    function update(node, refresh) {
        if (!node.parentElement || node.parentElement.closest(skip)) return;
        let row = original.get(node);
        if (!row || row.shown !== node.data) {
            row = {source:node.data};
            original.set(node, row);
        } else if (!refresh) return;
        row.shown = translate(row.source);
        if (row.shown !== node.data) node.data = row.shown;
    }
    function scan(root) {
        if (root.nodeType === Node.TEXT_NODE) return update(root, true);
        const nodes = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        for (let node; node = nodes.nextNode();) update(node, true);
    }
    const observer = new MutationObserver(changes => {
        const added = new Set();
        for (const change of changes) {
            if (change.type === "characterData") {
                if (roots.some(root => root.contains(change.target))) update(change.target, false);
            } else if (change.type === "attributes") {
                if (!change.target.hidden) added.add(change.target);
            } else {
                for (const node of change.addedNodes) added.add(node);
            }
        }
        for (const node of added) {
            if (roots.some(root => root.contains(node))) scan(node);
        }
    });
    for (const root of roots) observer.observe(root, {
        subtree:true, childList:true, characterData:true, attributes:true, attributeFilter:["hidden"],
    });
    return {refresh: () => roots.forEach(scan), disconnect: () => observer.disconnect()};
}
