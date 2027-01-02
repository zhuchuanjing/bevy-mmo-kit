// WESL emits independent module declarations in varying import order. WebKit can
// reuse the compiled library only when the generated shader stays stable.
// This helper is private to the generated WebGPU bindings.
function mmoShaderDescriptor(descriptor) {
    const code = descriptor.code;
    if (typeof code !== "string" || descriptor.sourceMap ||
        /\/\/|\/\*|\b(?:override|enable|requires|diagnostic|const_assert)\b/.test(code)) {
        return descriptor;
    }
    const blocks = code.trim().split(/\n\n+/);
    if (blocks.length < 2) return descriptor;
    for (const block of blocks) {
        // Accept only complete declarations. Never separate a function from
        // its attributes or reorder statements, members or binding arrays.
        if (!/^(?:@|fn |struct |var[ <]|const |alias )/.test(block) || !/[};]$/.test(block))
            return descriptor;
        let depth = 0;
        for (let i = 0; i < block.length; ++i) {
            const ch = block.charCodeAt(i);
            if (ch === 123) ++depth;
            if (ch === 125 && --depth < 0) return descriptor;
        }
        if (depth !== 0) return descriptor;
    }
    return {...descriptor, code: blocks.sort().join("\n\n") + "\n"};
}
