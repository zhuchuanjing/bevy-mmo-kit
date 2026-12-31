"""Exercise the reader shipped to clients with bytes from the actual encoder."""
from pathlib import Path
import subprocess
import unittest

from resource_index import encode_index


class ResourceIndex(unittest.TestCase):
    def setUp(self):
        self.hash_path = 'parts/' + '0a' * 32 + '.data'
        self.data = dict(files=[["water", 9], ["草🌱", 41], [self.hash_path, 5]],
                         stages={"1": [["water", 9], ["草🌱", 41]], "all": [[self.hash_path, 5]]},
                         resource_overrides={"water": "r/1/water", "草🌱": "b/7"},
                         count=2**45 + 1, signed=-500, scale=0.125)

    def read(self, blob, checks):
        script = r"""
import fs from 'node:fs';
import assert from 'node:assert/strict';
const url = 'data:text/javascript;base64,' + fs.readFileSync('../web/resource-index.js').toString('base64');
const {readResourceIndex: read, webManifest} = await import(url);
const bytes = fs.readFileSync(0);
const view = Buffer.concat([Buffer.alloc(3), bytes]).subarray(3);
""" + checks
        subprocess.run(["node", "--input-type=module", "-e", script], input=blob, check=True,
                       cwd=Path(__file__).resolve().parent)

    def test_web(self):
        self.read(encode_index(self.data, low=True), """
const m = webManifest(view,true);
assert.deepEqual([...m.files], [['water',9],['草🌱',41],['parts/'+'0a'.repeat(32)+'.data',5]]);
assert.deepEqual(m.stages[1], [['water',9],['草🌱',41]]);
assert.equal(m.index.override('草🌱'),'b/7');
assert.equal(m.index.override('water'),'r/1/water');
assert.equal(m.index.override('absent'),undefined);
assert.equal(m.stages.unknown,undefined);
assert.equal(m.count,2**45+1);
assert.equal(m.signed,-500);
assert.equal(m.scale,0.125);
m.stages['1'] = [];
assert.deepEqual(m.stages[1],[]);
assert.equal(m.index.stage('1').length,2);
assert.throws(()=>read(bytes,false));
assert.throws(()=>read(bytes,true,true));
for (const i of [0,1,15,16,bytes.length-1]) assert.throws(()=>read(bytes.subarray(0,i),true));
for (const i of [0,4,8,12,bytes.length-1]) {
    const bad=Buffer.from(bytes); bad[i]^=2;
    assert.throws(()=>read(bad,true));
}
""")

    def test_ranges(self):
        blob = encode_index(self.data, low=False,
                            compressed={"pack": ["a0" * 16, 11], self.hash_path: ["03" * 16, 4, 5]},
                            batches=[["pack", [["water", 2, 7], ["草🌱", 0, 5]]]])
        self.read(blob, """
const m=read(view,false,true);
assert.equal(m.batchCount,1);
assert.deepEqual(m.batch(0),['pack',[['water',2,7],['草🌱',0,5]]]);
assert.deepEqual(m.compressed('pack'),['a0'.repeat(16),11]);
assert.deepEqual(m.compressed(m.fileAt(2)[0]),['03'.repeat(16),4,5]);
assert.deepEqual([...m.digests()],['a0'.repeat(16),'03'.repeat(16)]);
assert.equal(m.compressed('missing'),undefined);
assert.throws(()=>m.batch(1));
assert.throws(()=>m.fileAt(-1));
""")

    def test_wide_ordinals(self):
        files = [[str(i), i] for i in range(65537)]
        self.read(encode_index(dict(files=files, stages={'last':[files[-1]]}), low=False),
                  "assert.deepEqual(read(view,false).stage('last'),[['65536',65536]])")

    def test_invalid(self):
        for data in [
            dict(self.data, files=[["water", 9], ["water", 9]]),
            dict(self.data, stages={"a": [["unknown", 1]]}),
            dict(self.data, stages={"a": [["water", 8]]}),
            dict(self.data, web_batches={"pack":[[3]]}),
            dict(self.data, files=[["file", -1]], stages={}),
        ]:
            with self.assertRaises(ValueError):
                encode_index(data, low=False)
        for row in (["water", 0, 10], ["water", -1, 1], ["unknown", 0, 1]):
            with self.assertRaises(ValueError):
                encode_index(self.data, low=False, compressed={}, batches=[["pack", [row]]])
