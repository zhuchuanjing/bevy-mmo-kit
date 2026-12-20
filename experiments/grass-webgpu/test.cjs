// 用小网格验证材质边界、拓扑切换、批内索引偏移和坏输入。
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");

function patch(material, x, planes) {
  const n = planes * 4;
  const out = Buffer.alloc(16 + 2 * (56 * n + 24 * planes));
  let at = 0;
  for (const v of [material, 2, n, 6 * planes]) at = out.writeUInt32LE(v, at);
  for (let k = 0; k < 2; k++) {
    for (let j = 0; j < n; j++) {
      const u = j & 1, v = (j >> 1) & 1;
      const p = [x + k + u * 0.5, v, j >> 2];
      for (const f of [...p, 0, 0, 1, u, v, x + k, 0, 0, 1, 0, 1]) at = out.writeFloatLE(f, at);
    }
  }
  for (let i = 0; i < planes * 2; i++) {
    for (const j of [0, 1, 2, 2, 1, 3]) at = out.writeUInt32LE(4 * i + j, at);
  }
  return out;
}

test("四种提交方式得到相同图像，拒绝截断网格", (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "grass-webgpu-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, "grass.raw");
  const run = () => spawnSync(process.execPath, [path.join(__dirname, "replay.cjs"), file], { encoding: "utf8" });
  const data = Buffer.concat([patch(1, 0, 1), patch(1, 2, 1), patch(2, 4, 1), patch(2, 6, 2), patch(2, 8, 3)]);
  fs.writeFileSync(file, data);
  const good = run();
  assert.equal(good.status, 0, good.stderr);
  const result = JSON.parse(good.stdout);
  assert.deepEqual(result.draws, [5, 4, 5, 4]);
  assert.deepEqual(result.indexed, [96, 96, 96, 96]);
  assert.equal(new Set(result.hashes).size, 1);
  fs.truncateSync(file, data.length - 4);
  const bad = run();
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /网格批头或长度无效/);
});
