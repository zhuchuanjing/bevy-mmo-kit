# 卧龙村 · Wolong Village

**[下载 0.1.2](https://github.com/zhuchuanjing/bevy-mmo-kit/releases/tag/wolong-demo-v0.1.2)**　[Windows x64](https://github.com/zhuchuanjing/bevy-mmo-kit/releases/download/wolong-demo-v0.1.2/bevy_mmo_demo-windows-x86_64.zip) · [macOS Apple Silicon](https://github.com/zhuchuanjing/bevy-mmo-kit/releases/download/wolong-demo-v0.1.2/bevy_mmo_demo-macos-arm64.zip) · [Linux x86_64](https://github.com/zhuchuanjing/bevy-mmo-kit/releases/download/wolong-demo-v0.1.2/bevy_mmo_demo-linux-x86_64.tar.gz)

解压整个压缩包。Windows 双击 `bevy_mmo_demo.exe`，macOS 打开「卧龙村」，Linux 进入解压目录运行 `./bevy_mmo_demo`。Windows 和 Linux 请保留程序旁的 `assets` 目录。应用从开场起就显示游戏界面，按 **U** 在常显、隐藏、只在跟拍时显示之间切换。

![村口的两名角色、马匹、状态栏和小地图](../docs/images/wolong-hud.png)

Linux 包在 Fedora 44 x86_64 上编译，需要 glibc 2.43、X11 或 XWayland、Fontconfig、ALSA 和支持 BC7 或 ASTC 的图形驱动。macOS 包使用本地临时签名，未经 Apple 公证。Windows 包在 64 位 Windows 上通过 MSVC 工具链编译，未做代码签名。

## 从源码运行

在仓库根目录运行以下命令。首次构建需要 Rust 1.97.1 或更新版本和 Cargo 依赖，启动后直接进入卧龙村，无需账号、游戏服、Redis 或网络连接。

```sh
cargo run --release -p bevy_mmo_demo
```

The standalone Bevy 0.20 desktop demo opens directly into Wolong Village. It uses the local kit crates and the assets in this directory. Run the command above from the repository root. To move the built executable to another machine with the same platform, copy the entire `assets` directory next to it. A GPU supporting ASTC or BC7 is required. Linux builds use X11. Install a system font with Simplified Chinese glyphs, such as Noto Sans CJK SC, to read the quest text.

Press **4** to follow the runner or **9** to join the rider. The portrait, health and mana bars, village map, weather and current quest are visible from the opening shot. **U** cycles through always visible, hidden and chase shots only. **H** toggles the separate performance readout.

## 自动演示

| Windows · 步行跟拍 | macOS · 骑乘抵达 |
| --- | --- |
| ![步行寻找晋陵](../docs/images/wolong-walk.png) | ![骑马抵达李芫处](../docs/images/wolong-rider.png) |

每轮 180 秒，开场看月亮、银河和人物。约第 12 秒出发，约第 15 秒由夜景切到清晨。镜头跟随空手跑步的角色，轮换追尾、侧跟、正面回望、低角度仰拍和远景。到达师傅身边时，镜头用 13 秒环绕一圈，从 5.60 米推近到 1.36 米。随后换另一名角色骑马继续，下一轮男女互换。

默认全程显示界面。选择只在跟拍时显示后，出发和骑马时各显示约 9 秒，长途骑行每 48 秒再显示一次。小地图随人物移动，箭头随人物转向。任务追踪显示到下一个交互点的剩余路程，按寻路结果计算。角色名“云骁”和“青鸾”仅用于离线演示，生命和法力取该轮职业的 1 级初始值。中文使用系统字体，Linux 可安装思源黑体或 Noto Sans CJK SC。

路程取自《将魂三国》卧龙村任务。两条职业线经过水镜先生、晋陵、王虎、青萍、童渊或王越、许劭、许岚，回师门后去钱掌柜、左慈和李芫处。程序读取随地图提供的任务点，使用玩家寻路和同样的 NPC 接近距离。两条线路分别约 800、813 米，包含约 152 米跑步。演示只展示行进过程，不交接任务。

分镜内世界时间每秒推进 10 秒。自动游览在行进中切换早晨、上午、正午、下午、傍晚等时段，保持当前天气和积水积雪连续。手动按 N、T 或设置起始小时后，改为连续 10 倍速时钟。晴、雾、小雨、大雨、暴雨、雪和阴天按随机顺序轮换。初始晴天持续 16 秒，之后每段 20.5 到 23.5 秒，前 7 秒过渡。可用整数环境变量 `WOLONG_SEED` 复现。

| 按键 | 操作 |
| --- | --- |
| 空格 | 暂停或继续巡村和镜头，时间和天气照常运行 |
| 1 / 2 / 3 | 固定村口、荷塘或全景机位 |
| 4 / 5 | 从起点跟跑 / 从师门开始环绕当前人物 |
| 6 / 7 | 固定看银河 / 固定看脚下石板和水洼 |
| 8 | 跟踪月亮，月亮在地平线下时看星空 |
| 9 | 直接从师门开始骑马 |
| M / V | 分别切换原版区域音乐和场景音效 |
| R | 依次切到小雨、大雨、暴雨和晴天，保留当前积水进度 |
| N | 推进 12 小时，快速对照日景和夜景 |
| T | 推进 6 小时，保持当前天气进度 |
| U | 依次切换为隐藏、只在跟拍时显示、全程显示 |
| H | 显示或隐藏左下角时间、天气和帧率，默认隐藏 |
| F12 | 截图保存到当前工作目录 |
| Esc | 退出 |

夜空中的星带随天球旋转，云层、雨幕和雾会遮挡星光。镜头位于村口时，按 7 再按 R 可以查看湿石、落雨和逐渐扩大的水洼。切回晴天后积水逐渐消退。演示默认请求完整后处理、草木和三级级联阴影。引擎在持续低于 30 FPS 时临时减轻效果，帧率稳定后逐档恢复。

![卧龙村大雪中的骑行与任务指引](../docs/images/wolong-snow-ride.png)

## 代码和资源

- [场景](src/village.rs)和[水面](src/river.rs)接入地形、草簇、光照、遮罩和反射。按设备能力选择 ASTC 4×4 或 BC7 纹理，数据图使用线性采样。
- [人物与马](src/cast.rs)沿用引擎的骨架、逆绑定矩阵和动画轨道。人物各带一套外观、待机与空手跑步动作，人物与马共用骑行相位，骑手跟随鞍点。人物与马推开近处草叶和低枝，经过后回弹。
- [巡村路线](src/route.rs)按弧长采样，用引擎的半米阻挡格、墙体和支撑面校验，跟拍先使用地图相机探针，再按地物实际绘制的三角面检查人物到镜头之间的空间。屋角或树干挡住视线时收近、上抬或侧移，离开后逐渐拉远。近处草叶沿视线弯开，阴影和水面倒影保留原来的草木轮廓。跑步速度为每秒 4 米，骑行速度为每秒 6 米，起步和收步时按路程采样并混合动作。
- [游戏界面](src/hud.rs)读取原版头像、血条和小地图布局，使用巡村人物的位置、方向和任务点更新显示。
- [天气](src/climate.rs)在本地生成环境快照，使用引擎的分区雾、屋顶遮挡、光照、积雨与积雪系统。[镜头](src/tour.rs)负责自动取景和显示运行信息。

- [音频](src/sound.rs)直接使用卧龙村区域音乐表、256×256 分区网格与 6 份原始 Ogg 文件。风雨、雷声、风雪、虫鸟和步态声由共用引擎生成。

Code is available under [MIT](../LICENSE-MIT) or [Apache-2.0](../LICENSE-APACHE). The [assets and attribution](assets/LICENSE.md) are licensed separately under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## 复测

`cargo test --release -p bevy_mmo_demo` 检查两条路线、任务顺序、小地图裁切、界面淡入淡出、镜头环绕范围、跟拍方向、天气连续性、随机轮次、昼夜方向和跳时。需要自动抓帧时，将 `WOLONG_CAPTURE_DIR` 设为新的输出目录。程序从第 4 秒起每 5 秒截图一次，另存步行和骑乘的界面镜头，记录世界时间、天气与地表参数，约 189 秒后退出。复测指定纹理时可设 `WOLONG_TEXTURE=astc` 或 `WOLONG_TEXTURE=bc7`，设备不支持所选格式会明确报错。

地形、树木建筑、草丛、角色与独立投影使用与经典版相同的 LOD。固定画质复测可用以下命令。`--benchmark shore` 固定河岸镜头，`--benchmark route` 从巡村起点跟拍。将 `BEVY_MMO_LOD` 分别设为 `0` 和 `1` 交替运行同一个可执行文件。

```sh
WOLONG_HOUR=13 WOLONG_SEED=782 WOLONG_WEATHER=cloud \
BEVY_MMO_BENCHMARK_FIXED_QUALITY=1 BEVY_MMO_LOD=1 \
cargo run --release -p bevy_mmo_demo -- --benchmark route --benchmark-size 1280x720 --benchmark-offscreen
```

默认从 21:30 开始，`WOLONG_HOUR` 可指定 0 到 23 的起始小时。`WOLONG_WEATHER` 支持 clear、mist、rain、heavy、storm、snow、cloud，指定后第一段持续 60 秒，随后恢复随机。下列命令固定石板机位，按当前随机数实现依次展示晴天、小雨、大雨、暴雨和雨后放晴。

```sh
WOLONG_HOUR=11 WOLONG_SEED=782 WOLONG_GROUND_VIEW=1 cargo run --release -p bevy_mmo_demo
```
