# 卧龙村 · Wolong Village

在仓库根目录运行以下命令。首次构建需要 Rust 和 Cargo 依赖，启动后直接进入卧龙村，无需账号、游戏服、Redis 或网络连接。

```sh
cargo run --release -p bevy_mmo_demo
```

The standalone Bevy 0.20 desktop demo opens directly into Wolong Village. It uses the local kit crates and the assets in this directory. Run the command above from the repository root. To move the built executable to another machine with the same platform, copy the entire `assets` directory next to it. A GPU supporting ASTC or BC7 is required. Linux builds use X11.

## 自动演示

开场是村口的两名角色和小马。男女角色轮流沿村道跑一圈，路线分别约 125 米和 128 米。镜头从身后跟拍，经过院中时角色停下来，镜头在 13 秒内环绕人物一整圈，从 5.60 米远景推到 1.36 米近景，再拉回身后。跑回村口后镜头切到荷塘和全景。按 4 直接跟跑，按 5 直接进入人物环绕。

世界时钟每秒推进 10 秒，完整昼夜需要现实时间 2 小时 24 分钟。人物和马保留原始待机节奏。天空、日月、雾和降水由引擎的环境系统绘制。

从晴天开始，16 秒后进入第一段随机天气。晴、雾、雨、雪和阴天每五段随机排一次，避免连续重复。每段 20 到 30 秒，前 7 秒平滑过渡。地面湿度和积雪按整段时间变化。需要复现天气顺序时可设置整数环境变量 `WOLONG_SEED`。

| 按键 | 操作 |
| --- | --- |
| 空格 | 暂停或继续巡村和镜头，时间和天气照常运行 |
| 1 / 2 / 3 | 固定村口、荷塘或全景机位 |
| 4 / 5 | 从起点跟跑 / 从院中开始环绕当前人物 |
| T | 推进 6 小时，保持当前天气进度 |
| H | 隐藏或显示时间、天气和帧率 |
| F12 | 截图保存到当前工作目录 |
| Esc | 退出 |

## 代码和资源

- [场景](src/village.rs)和[水面](src/river.rs)接入地形、草簇、光照、遮罩和反射。按设备能力选择 ASTC 4×4 或 BC7 纹理，数据图使用线性采样。
- [人物与马](src/cast.rs)沿用引擎的骨架、逆绑定矩阵和动画轨道。人物各带一套外观、待机与跑步动作，小马保留待机动作。
- [巡村路线](src/route.rs)按弧长采样，用引擎的半米阻挡格、墙体和支撑面校验，跟拍使用地图相机探针。跑步速度为每秒 4 米，起步和收步时按路程采样并混合动作。
- [天气](src/climate.rs)在本地生成环境快照，使用引擎的插值、光照、积雨与积雪系统。[镜头](src/tour.rs)负责自动取景和显示运行信息。

Code is available under [MIT](../LICENSE-MIT) or [Apache-2.0](../LICENSE-APACHE). The [assets and attribution](assets/LICENSE.md) are licensed separately under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## 复测

`cargo test --release -p bevy_mmo_demo` 检查两条路线、镜头环绕范围、跟拍方向、天气连续性、随机轮次、昼夜方向和跳时。需要自动抓帧时，将 `WOLONG_CAPTURE_DIR` 设为新的输出目录。程序从第 4 秒起每 5 秒截图一次，记录世界时间、天气与地表参数，约 159 秒后退出。复测指定纹理时可设 `WOLONG_TEXTURE=astc` 或 `WOLONG_TEXTURE=bc7`，设备不支持所选格式会明确报错。
