# 静止视角下的水面遮挡反馈

实验针对 Bevy 重复写入相同视角导致的回读失效。每个反射相机只使用所属水面自己的近期遮挡证据。机位、投影、分辨率、开关与水面可见性变化时立即重建观察窗口。没有回读的 WebGL2 保留几何可见性判断。

在干净的独立工作树根目录执行以下命令即可运行实验及相机移动、可见像素、陈旧样本和恢复绘制测试。实验不改变发布版插件。

```sh
git apply --check experiments/reflection/stationary.patch
git apply experiments/reflection/stationary.patch
cargo test -p bevy_mmo_render --lib
git apply -R experiments/reflection/stationary.patch
```

在 Apple M5、Chrome 硬件 WebGPU、1280×720、ASTC 固定画质下，卧龙村出生点静止机位的视图数 3 → 1，级联阴影通道 9 → 3，索引绘制 3688 → 2057。两轮交替测量的汇总帧率 11.61 → 19.41 FPS。岸边有水面像素露出时仍绘制两路视图和六个级联通道。前两轮岸边汇总 26.61 → 27.64 FPS，P95 帧时 48.82 → 53.28 ms。追加交替测量 20.89 → 19.38 FPS，P95 57.70 → 61.35 ms。测试期间有并发编译，无法排除回退。等待独占机器同画质复测。
