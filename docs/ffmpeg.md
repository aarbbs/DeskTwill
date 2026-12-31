# 录屏编码器

DeskTwill 在单个可执行文件中包含 [Gyan 的 FFmpeg 9.1 Essentials Windows x64 构建](https://www.gyan.dev/ffmpeg/builds/)。录屏使用独立进程，通过标准输入传入已经合成的画面。FFmpeg 不直接访问桌面或麦克风，也不从 PATH 加载。

## 构建

- 主程序和 MCP 共用[构建脚本](../scripts/ffmpeg.rs)。首次构建会下载[固定版本的 ZIP](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip)。离线构建可事先放入 `.local/ffmpeg-9.1-essentials_build.zip`。SHA-256 为 `b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd`。
- 仅嵌入归档中的 ffmpeg.exe 和 LICENSE 两个压缩条目。启动录制时解压到本段专用临时目录，额外占用约 106 MiB。结束预览后随本段临时文件释放。启动 DeskTwill、截图和普通文字处理不会解压或启动编码器。
- 升级时同时更新版本和摘要，核对压缩条目、许可证及编解码选项。运行 `scripts/check-toolchains.ps1` 和 `build.ps1 -Previews`，检查有声和无声样例、帧率、硬件探测、软件回退、导出和预览。

## 本地图片解码

图片工具在 Windows 无法解码非分块 HEIC、HEIF、AVIF 时尝试使用内置 FFmpeg。PSD 和 JPEG 2000 直接使用内置 FFmpeg。首次用到时在临时目录解压程序和许可，关闭看图窗口或结束格式转换后释放。每张图启动一次进程，只读取本地文件，使用固定的封装格式和首画面，像素通过有大小限制的管道传回。20 秒超时即停止解码。

## 本机验证

- `build.ps1 -VideoPreview` 在隔离桌面操作录制面板、暂停、静音、预览、跳转和格式选择。用模拟键态和静音音轨得到的 360 × 200 样片有 162 帧，60 fps。[解码首帧](screenshots/recording-comparison.png)能看到 Ctrl + S、指针和点击环。用 FFmpeg 的 `streamhash` 分别核对 MP4 和 MKV，解码后的视频和音频散列均一致。测试不读取用户桌面、真实按键或麦克风。
- 编解码测试覆盖 15、24、30、60 fps 与 MP4、MKV、MOV 的 12 种组合，以及奇数尺寸补边、首尾帧定位和 48 kHz 单声道 AAC。小选区走 x264，本机高清样例选中 NVENC。Intel 和 AMD 路径尚缺实机验证。
- 120 帧 BGRA 合成图（`testsrc2`，60 fps，编码后输出至空设备）单次计时如下。1080p 的 NVENC 用时 476 ms，x264 用时 813 ms。3840 × 2160 分别为 1,128 ms 和 1,542 ms。测试包含进程启动和测试图生成，未覆盖桌面取帧、跨进程传输、写盘或长时间温升。实际录制可能出现重复帧。
- 同机 `build.ps1 -Benchmark` 测试插件和剪贴板。1 万条记录的冷搜索中位数由 355.64 ms 变为 361.05 ms，热搜索由 1.54 ms 变为 1.47 ms。满库追加中位数由 3.16 ms 增至 3.35 ms，P95 由 4.66 ms 增至 14.48 ms。并行构建时第一次复测 P95 达到 18.89 ms。写入延迟波动较大，尚未确定原因。此基准不运行录屏编码器。
- 本次本地构建的单文件体积由约 22.1 MiB 增至 59.4 MiB。录制时还需为临时视频、可选音轨和最终导出文件预留空间。

## 分发

该构建包含 libx264，随包附带 GNU GPL 第 3 版许可文本，录制时解压为 FFmpeg-LICENSE.txt。参见 [FFmpeg 许可说明](https://ffmpeg.org/legal.html)、[上游源代码](https://github.com/FFmpeg/FFmpeg/tree/74e4393595) 和 [Windows 构建说明](https://www.gyan.dev/ffmpeg/builds/)。分发包含该二进制的版本前，应提供与所分发构建匹配的完整对应源代码、所含库的对应源码、构建脚本和许可信息，并核对实际分发安排。单独的 FFmpeg 上游源码链接不覆盖全部依赖。
