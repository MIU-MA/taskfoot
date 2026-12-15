# TaskFoot v0.310

**一次构建结束后，哪些文件留了下来，还有哪些进程没退出？** TaskFoot 为 Windows 开发任务登记专用目录，生成可核对的本地账单。没有历史记录，也能先盘点旧的临时副本。

支持 Windows 11 x64、本机 NTFS 和普通用户权限。核心是单个 `taskfoot.exe`，无后台服务。不会自动删除文件、终止进程或上传账单。Git 检查、Orca 和 Codex 接入按需使用。

[本次实测和复现方法](docs/v0.310.md)包含实际内存、真实 Cargo 命令和隔离失败用例。命令行显示 `0.310`，Cargo 与插件使用三段版本号 `0.3.10`。

| 现在要做什么 | 从这里开始 |
| --- | --- |
| 看一遍合成实验 | 在交付目录运行 `.\demo.exe`，无需模型账号、Node 或真实项目 |
| 找占用空间最大的位置 | `.\taskfoot.exe scan --root "$env:TEMP" --deep --space --top 5`，包含未分类和受保护内容 |
| 找旧副本 | `.\taskfoot.exe scan --root "$env:TEMP" --deep --top 5` |
| 检查特定目录 | `.\taskfoot.exe review --root .\work --top 10`，核对 Git、依赖清单、锁文件以及共享冲突 |
| 观察一次测试 | `.\taskfoot.exe run --label smoke -- .\taskfoot.exe --help` |
| 自动登记 Agent 事件 | 选择 [Orca 插件或 Codex 项目钩子](docs/v0.3.md#接入宿主)，均需先审阅启用 |
| 查任务账单 | `.\taskfoot.exe history` 查编号，再执行 `.\taskfoot.exe bill <run-id>` |
| 查看磁盘趋势 | `.\taskfoot.exe dashboard --out .\tasks.html`，自行打开生成的离线页面 |
| 找回已隔离的缓存 | `.\taskfoot.exe vault`，再按提示用 `plan` 复核原位置 |

GitHub 仓库存放源码。源码构建见[下方](#从源码构建)。命令里的 `<run-id>`、`<token>` 请替换为本机输出的值。示例默认从包含可执行文件的目录运行。

## 先找出最值得复核的五处

解压本地交付包，在含 `taskfoot.exe` 的目录打开 PowerShell。以下命令只读当前用户指定的 TEMP 目录元数据，不读取文件内容，不写历史，也不执行清理。

```powershell
.\taskfoot.exe scan --root "$env:TEMP" --deep --space --top 5
```

先看首行覆盖范围。`--space` 在同一次扫描中把顶层文件和目录按全部已观察字节排名，能看见未分类的大文件。接下来的“优先复核”只按依赖和归档排名。两张表会重叠，不能相加。去掉 `--space` 就只看复核排行。

再看前五处占已观察复核量的比例。同一顶层目录里多份依赖和归档合并排名，直接位于扫描根下的归档各占一行。每行给出相对位置、类别和复核项最近的修改时间，必要时标出最大的子项、保护理由和跳过情况。不要整目录处理。归档可能是唯一成果，手动盘点无法判断创建者和当前使用者。

| 想看什么 | 用法 |
| --- | --- |
| 比较小的目录 | 省略 `--deep`，默认最多 20 万项或 30 秒 |
| 较大的 TEMP | `--deep` 提高到 100 万项或 120 秒，仍会跳过无权限对象和重解析点 |
| 自选上限 | `--max-entries 400000 --max-seconds 60`，分别接受 1 至 100 万、1 至 300 的整数，显式值覆盖预设 |
| 单个依赖目录、归档和保护清单 | 加 `--details`，位置、单项、保护明细分别取前 N，默认 N 为 10。用 `--top 0` 仅看文字摘要 |
| 交给脚本分析 | 加 `--json`。先检查 `complete`、`warnings` 和 `stats`，再读 `review_groups`。`space` 只在有留存排行时输出。单项 `findings` 已计入分组，不能相加 |

条目或时间任一先到就停止继续扩展。耗时包含正在完成的系统调用和汇总，可能略超设定值。遇到上限时，按提示提高上限可从头重扫。**退出码 4 表示结果不完整**，统计仅覆盖已观察部分。提高上限不能解决权限拒绝、链接跳过或扫描中发生的变化。详见 [v0.2 验证记录](docs/v0.2.md)。

## 在空目录运行演示

使用本地交付包时，在解压后的可写目录运行。也可以把构建得到的 `target\release\taskfoot.exe` 和 `target\release\examples\demo.exe` 放在同一个可写的普通 NTFS 空目录。在该目录的 PowerShell 中执行以下命令。

```powershell
.\taskfoot.exe --help
.\demo.exe
```

演示约 10 秒。请预留 160 MiB。演示程序在当前目录新建随机命名的合成目录，将子进程的 LOCALAPPDATA 指向这里。它不访问你的任务历史。正常结束会清理这次合成夹具，异常中断可能留下 `taskfoot-demo-<UUID>`，可自行复核。

1. `scan` 盘点一个模拟的旧目录。3 MiB 和 5 MiB 的两份依赖合为一处，64 MiB 归档单列。1 MiB 环境配置与模拟数据库受保护。合计 73 MiB，值得复核 72 MiB，归属未知。
2. 并发运行两个名为 review-75 的任务。用 `show` 读取两个不同编号的报告，分别留存 73 MiB 和 3 MiB。其中一个任务有意让子进程继续运行 8 秒。报告应显示暂缓原因。
3. 小任务另有 128 KiB 工作成果。夹具验证 1 MiB 合成缓存可以隔离并恢复，释放 0 B。等大任务的子进程自行退出，夹具把归档移到同卷另一目录，`verify` 应显示目录减少 64 MiB。夹具再换入一个同名空目录，复测应拒绝比较。

## 任务账单与趋势

`run` 保留原工作目录。遵循临时目录环境变量的程序会写入本次 `tmp`。任务也可以主动将可分离的工作文件写到 `$env:TASKFOOT_WORK_DIR`。`bill` 分列两处留存，显示开始与结束时的 Git 状态、进程指标和暂缓原因。工作目录里的成果不会进入隔离范围。

对 Rust 项目，默认的 Cargo 产物通常在项目的 `target`。想把这次构建的留存单列，可在你的项目目录中指定 TaskFoot 的实际路径，并运行下面的命令。这里假定程序在 PATH 中。

```powershell
taskfoot run --label smoke --cargo-target -- cargo.exe test --locked --offline
```

`--cargo-target` 只为新进程设置 `CARGO_TARGET_DIR`，指向本次 `work\cargo-target`。每次都创建新位置，可能导致重编译及额外磁盘占用，默认关闭。原有项目目录和共享缓存仍在计量范围外。工作产物不会自动移除。

`history` 默认显示最近 30 条。`dashboard` 默认导出最近 100 条。两者都支持 `--limit 1..500` 和 `--json`。HTML 按标签、编号、来源筛选，点选柱形或任务行查看详情。它包含本机标签和任务编号，不含本机目录路径。导出只新建文件。遇到中断、丢失或旧版本无法提供的指标，界面显示未知。多轮共用的目录快照不能相加。

## 复核与可恢复隔离

`review` 适合检查你已选定的**可信项目根**，也可以对单个候选目录核对重装线索。它可调用已安装的 Git 查看根目录状态。只有 `scan` 专门用于纯元数据盘点。检测到清单和锁文件仍需自己确认依赖可以重装。没有发现文件共享冲突也不能排除全部活动引用。

`review --root <dir> --top 5` 按依赖或归档**单项**检查。`--json` 的 `deletion` 针对整个所选根，给出 `hold` 或 `not_proven` 及原因。`safe_bytes: null` 表示无法确定。即使退出码为 0，也只代表复核完成。两份依赖字节数相同不能证明内容相同。

`plan` 只预览。仅当一次 `run` 成功、作业观测完整且没有存活进程、复核通过时，才可能为其专用 `tmp` 中特定 Vite 或 Prisma 缓存给出单项确认码。新增附加数据流、只读或隐藏等特殊属性、目录替换、身份不明都会阻止移动。请从原启动目录预览，确认无人使用且缓存可重建后，再手动执行相应命令。

```powershell
.\taskfoot.exe plan <run-id>
.\taskfoot.exe quarantine <run-id> --confirm <token>
.\taskfoot.exe vault
.\taskfoot.exe restore <run-id> --confirm <token>
```

隔离采用同卷目录改名，**释放空间为 0 B**。恢复前再次检查身份和内容元数据，原位置被占时拒绝覆盖。不会移动手动扫描的 TEMP 内容、Agent 事件目录、整个依赖树、交付物或归档。详见[隔离条件与失败处理](docs/v0.3.md#隔离与恢复)。

## 盘点、启动与复测

```powershell
.\taskfoot.exe scan --root .\work --top 10
.\taskfoot.exe run --label review-75 -- node.exe .\examples\review.cjs
.\taskfoot.exe show <run-id>
.\taskfoot.exe verify <run-id> --json
```

将 `work` 换成你明确要盘点的目录。第二行需要旁边有 `examples\review.cjs`，该示例需要 Node。从源码仓库根目录运行时，把开头的 `.\taskfoot.exe` 换为 `.\target\release\taskfoot.exe`。也可以在独立目录执行 `.\taskfoot.exe run --label smoke -- .\taskfoot.exe --help`。把后两行的 `<run-id>` 替换为运行时打印的完整 UUID。路径中有空格时请加双引号。

- **scan** 拒绝盘根、用户主目录本身、系统目录、设备路径、UNC、重解析根和非本地 NTFS。`--top` 只限制清单，汇总使用整个已观察范围。
- **run** 保留工作目录和标准流。默认只给子进程设置 TEMP、TMP、TASKFOOT_RUN_ID 和 TASKFOOT_WORK_DIR。请显式指定解释器，命令自行决定写入位置，包装器不提供沙箱。任务编号和摘要写 stderr，子进程输出不进入报告。
- **show** 只读历史。中文输出给出可复制路径和历史进程快照。历史 PID 可能已经复用。任务中断时保留登记，不自动重放。
- **verify** 只在原目录身份匹配且两次扫描完整时给出差值。负数表示增长。缺失、换名后被替换或无法确认时输出 null，首次报告始终保留。

上述命令中除 run 外都可加 `--json`，stdout 只含一份 JSON。参数错误或无法启动返回 2，报告缺失或损坏返回 3，扫描不完整或复测不可比返回 4。show 可读即返回 0。命令实际执行后 run 优先透传根程序退出码，仍请留意 stderr 的写报告错误。

## 如何读报告

文件长度按卷序列号和 128 位文件 ID 去重。多硬链接按共享保护。先剔除项目源码、交付目录、密钥配置、数据库及伴随文件、虚拟盘和已识别的数据树。复核清单只包括最外层 node_modules 的普通第三方依赖和依赖外至少 64 MiB 的 zip、tar、tar.gz、tgz。包内数据库仍受保护，归档可能是唯一成果。文件名和目录规则无法覆盖所有自定义布局，不能按上层目录整体处置。

`show` 和 `verify` 只统计专用临时目录，`bill` 另列工作目录。项目内依赖、共享缓存、硬编码路径、WSL 和 Docker 内的写入通常不在范围内。目录归属不能证明每个文件的写入者。文件长度、复核量和目录减少量都不能用来推断已释放的物理空间。

`scan`、`review` 和命令账单会显示 TaskFoot 自身的峰值工作集与峰值提交内存。两者不相加。旧账单和纯事件观察没有这些读数。`bill --json` 的 `tool_memory` 在写出报告前采集，外部测到的完整进程峰值可能略高。

根进程用时单独报告。退出后等待 2 秒再采样 Job 累计 CPU 和峰值提交内存，以及当时仍在作业内的 PID。累计 CPU 可以超过墙钟时间。提交内存与实际物理内存占用不同。脱离 Job 的进程不在观测范围。作业关联失败时指标为 null，进程列表为空数组才表示当时未见残留。请在确认用途和活动引用后自行处理。

## 本地状态与隐私

每次登记使用 `%LOCALAPPDATA%\TaskFoot\runs\<UUID>\`，包括 `started.json`、`context.json`、`tmp\`、`work\`。`run` 另存 `report.json`，结算后有 `bill.json`，符合隔离条件时保存 `receipts.json`。Orca 同一终端的后续回合使用首次登记的目录。登记保存本地目录身份，报告只记相对路径和观察结果。JSON 包含本地标签、相对文件名和进程名，请勿把敏感内容放入标签，分享前自行脱敏。示例见 [合成报告](fixtures/contracts/report-v1.json)。

工具没有自动清理或过期策略。历史和专用目录会累积，请定期人工检查，保留需要的文件。已在运行的子进程可能仍在使用目录。删除或移动状态可能使历史无法读取或复测。请勿将 LOCALAPPDATA 指向不受信任的位置。

## 从源码构建

完整测试需要 Git for Windows。使用稳定版 Rust 的 x86_64-pc-windows-msvc 工具链和 Visual Studio C++ 构建工具。依赖已缓存时可离线运行。构建产品与演示分别执行最后两条构建命令。

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
cargo build --locked --release --examples
.\target\release\taskfoot.exe --help
.\target\release\examples\demo.exe
```

若准备分发本地构建，可在最后执行 `.\scripts\build-local.ps1 -Verify`。脚本为本次构建重映射 Rust 源路径，再对主程序和演示程序检查用户主目录、Cargo 目录和仓库路径，打印 SHA-256。普通 `cargo build` 可能把依赖源码的本机路径嵌入程序，重新构建后请再次运行脚本。脚本不修改全局设置。

用 `cargo run --locked --release --example bench_workflow` 在合成项目上复跑 5 次真实的离线 Cargo 构建和测试。记录临时目录、独立工作目录和原项目目标目录的大小，分列工具进程与作业的内存。

用 `cargo run --locked --release --example bench_scan` 复跑手动扫描基准。加 `-- --large` 会在本仓库的 target 下新建 217,828 项合成样本，分别验证默认上限、一秒上限和深扫。造样和移除文件需要额外时间，正常结束自动移除本轮样本。

用 `cargo run --locked --release --example bench` 复跑 A11。每轮在当前目录新建 1 万个 128 字节文件，分别测首次扫描、两次紧接的扫描和 5 个空任务。首次扫描未强制清空系统缓存。计时包含进程启动和报告写入，另列扣除固定 2 秒后的耗时。峰值工作集由外部测量程序采样包装器进程，和报告里的作业峰值提交内存分开。正常结束自动移除本轮基准夹具。

本仓库使用静态 C 运行库。本地开发构建未签名。测试和演示中断时可能留下合成目录。扫描额外限制为 256 层，保守拒绝含 `..` 的路径、SUBST 和重解析祖先。名称为 src、outputs 等的祖先可能让其下方的整个样本受到保护，建议在普通空目录复现实验。

详见 [v0.310 实测与安全边界](docs/v0.310.md)、[v0.3 使用与验证](docs/v0.3.md)、[v0.2 实测与交付](docs/v0.2.md)、[初版设计取舍与边界](docs/design.md) 和 [原始方案](MVP-Orca.md)。v0.1 的 [独立验收](docs/verification.md) 与 [交付记录](docs/delivery.md) 作为历史资料保留。
