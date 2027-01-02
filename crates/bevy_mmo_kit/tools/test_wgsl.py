from pathlib import Path
import subprocess
import unittest

from .web_binary import _stable_shaders


class ShaderGlue(unittest.TestCase):
    def test_other_bindings(self):
        gl = "arg0.shaderSource(arg1, arg2);"
        self.assertEqual(gl, _stable_shaders(gl, "unused"))
        with self.assertRaises(ValueError):
            _stable_shaders("device.createShaderModule(options)", "")

    def test_wgsl(self):
        glue = "function make(arg0,arg1){return arg0.createShaderModule(arg1);}"
        helper = Path(__file__).with_name("stable_wgsl.js").read_text(encoding="utf-8")
        script = _stable_shaders(glue, helper) + r"""
const assert = require("node:assert/strict");
const device = {createShaderModule: options => options};
const fn = "@fragment\nfn main() -> @location(0) vec4f {\n    return color;\n}";
const c = "const color = vec4f(1.0);";
const a = [fn,c].join("\n\n");
const b = [c,fn].join("\n\n");
const descriptor = Object.freeze({label:"test", code:b});
assert.deepEqual(make(device, descriptor), {label:"test",code:a+"\n"});
assert.equal(make(device, {code:a}).code,make(device, descriptor).code);
for (const source of ["override width:u32;", "enable f16;", "// comment",
                      "/* comment */", "diagnostic(off,derivative_uniformity);",
                      "fn f() {\n let x = 1;\n\n let y = 2;\n}", "@fragment"]) {
    const d = {code:source+"\n\n"+b};
    assert.equal(make(device,d),d);
}
"""
        subprocess.run(["node", "-e", script], check=True)
