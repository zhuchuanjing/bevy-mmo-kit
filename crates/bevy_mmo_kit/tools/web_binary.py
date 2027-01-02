"""为单个 Wasm 构建生成成对的胶水、模块与预压缩文件。"""
import hashlib
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from .wasm_http import prepare, representation
from .wasm_size import report
from .wasm_strip import strip_name


def _stable_shaders(source, helper):
    call = "arg0.createShaderModule(arg1)"
    if ".createShaderModule(" not in source:
        return source
    if source.count(call) != 1 or source.count(".createShaderModule(") != 1:
        raise ValueError("WebGPU shader binding changed; check the generated glue")
    return source.replace(call, "arg0.createShaderModule(mmoShaderDescriptor(arg1))") + "\n" + helper


def build(module, output, base, *, bindgen, opt, audio, forbidden=()):
    if not base or base in (".", "..") or Path(base).name != base:
        raise ValueError(f"无效的模块名 {base!r}")
    output.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256(module.read_bytes())
    for program in (opt, bindgen):
        digest.update(subprocess.check_output([program, "--version"]))
    tools = Path(__file__).parent
    shader_helper = (tools/"stable_wgsl.js").read_bytes()
    digest.update(shader_helper)
    digest.update(repr((base, audio, forbidden)).encode())
    for source in (Path(__file__), tools/"audio_bindgen.py", tools/"wasm_http.py", tools/"wasm_strip.py", tools/"wasm_size.py"):
        digest.update(source.read_bytes())
    target = output/f"{base}_bg.wasm"
    js = output/f"{base}.js"
    stamp = output/f".{base}.build"
    def key():
        return " ".join((digest.hexdigest(), hashlib.sha256(target.read_bytes()).hexdigest(), hashlib.sha256(js.read_bytes()).hexdigest()))
    if stamp.exists() and target.exists() and js.exists() and stamp.read_text() == key():
        if representation(target, "br") != target:
            print(f"已核验并复用 {target}")
            return

    with TemporaryDirectory(dir=output, prefix=".wasm-") as tmp:
        folder = Path(tmp)
        subprocess.run([bindgen, "--target", "web", "--out-dir", folder, "--out-name", base, module], check=True)
        wasm = folder / target.name
        raw, _ = strip_name(wasm.read_bytes())
        optimized = folder / "small.wasm"
        # AudioWorklet 需要 atomics 与共享内存，wasm-opt 必须开启 threads 才能通过校验。
        flags = ["--enable-bulk-memory", "--enable-reference-types", "--enable-multivalue",
                 "--enable-sign-ext", "--enable-mutable-globals", "--enable-nontrapping-float-to-int",
                 "--enable-threads", "-Os", "--merge-similar-functions"]
        subprocess.run([opt, "-", *flags, "-o", optimized], input=raw, check=True)
        optimized.replace(wasm)
        report(wasm, forbidden=forbidden)
        subprocess.run(["node", "-e", "new WebAssembly.Module(require('node:fs').readFileSync(process.argv[1]))", wasm], check=True)
        # 两份构建的导入表不同，胶水必须与各自的 Wasm 一一对应，不能共用一份。
        if audio:
            subprocess.run([sys.executable, tools/"audio_bindgen.py", folder/f"{base}.js"], check=True)
        glue = folder / js.name
        source = glue.read_text(encoding="utf-8")
        stable = _stable_shaders(source, shader_helper.decode("utf-8"))
        if source != stable:
            glue.write_text(stable, encoding="utf-8", newline="\n")
        prepare(wasm)
        for file in folder.iterdir():
            file.replace(output/file.name)
        stamp.write_text(key())
