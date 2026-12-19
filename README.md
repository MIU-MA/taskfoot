# TaskFoot v0.348

**哪个程序占内存？一次构建留下了哪些文件？** TaskFoot 把程序的内存曲线和专用目录的大小画在同一条时间线上。没记过账的旧文件，也能直接找出来。

![Windows 工作台，用合成进程展示内存排行和示例入口](docs/workbench-welcome.png)

## 第一次打开

在 Windows 11 x64 上双击 `taskfoot-gui.exe`，直接进入「实时总览」。点 **预览 10 秒示例 → 开始追踪**，不用填命令。示例分两次申请内存再释放，结束后自动打开账单。追踪器会保留一条本地记录和空的专用目录。

在任何页面按 **F1** 或点左下角的 **使用指南**，选择 **带我看本页**，跟着高亮找到按钮。按 Esc 随时退出。关掉首页提示后，指南里仍能打开示例。

| 想做什么 | 从这里开始 |
|---|---|
| 看哪个程序占内存 | **实时总览** 里搜索名称或 PID，展开进程组，看近 60 秒的曲线。一次上涨不能证明泄漏。 |
| 找占空间的文件 | **磁盘空间 → 临时文件**，也可以选择或拖入本机文件夹。点色块进入目录，切到「最大文件」找单个文件，点放大镜定位。扫描只读。 |
| 看自己程序的内存变化 | **启动追踪**，选工作目录、可信程序并填参数。回到 **任务账单 → 程序**，沿曲线移动鼠标看读数。需要交互、命令输出或退出码时使用 CLI。 |
| 读懂一条 Codex 或 Orca 记录 | **任务账单 → 选中会话 → 查看当前占用**。自动登记只记目录，没有进程曲线。多次操作可能共用目录，不能把这些文件都归给一次操作。 |
| 担心缓存清错 | **隔离与恢复 → 查找任务缓存 → 检查缓存**。只看有候选记录的程序。通过检查且确认后才能隔离 Vite 或 Prisma 缓存。项目出问题可原地恢复。隔离仍占空间。 |

[图解使用指南](docs/v0.348.md) · [会话记录](docs/workbench-session.png) · [逐步引导](docs/workbench-tour.png) · [任务时间轴](docs/workbench-timeline.png) · [磁盘矩形图](docs/workbench-disk.png) · [旭日图](docs/workbench-sun.png)

### 常用操作和运行条件

- **快速查找**　按 Ctrl+K 搜索进程、操作、任务或上次扫描结果。按 Ctrl+1 到 Ctrl+4 切换四个页面。选「最小化到托盘」后可单击托盘图标看[设备概况](docs/workbench-compact.png)。开关仅本次生效。
- **省内存**　最小化或离开总览会暂停采样。保持初始总览、没有输入或待处理工作时，最小化约一分钟会释放网页视图，恢复后重新采样。改过筛选、切过页、展开了进程或启用了托盘时会保留现场。关窗退出界面，已经启动的任务继续运行。
- **启动参数**　`.\taskfoot-gui.exe "$env:TEMP"` 直接盘点指定位置。`--full` 与默认启动相同。`--scan`、`--history`、`--timeline`、`--trace` 和 `--bill` 仍可直达指定页面。旧快捷方式的 `--lite` 仍能显式打开备用界面。
- **本机运行**　普通用户权限即可，Windows 文件计量支持本地 NTFS。工作台使用系统 WebView2。若图形进程异常，最小化时会保留页面。如果持续闪屏，可关闭窗口再用 `--lite` 启动。另有[本地软件绘制测试版](docs/v0.347.md#软件绘制对照)。本地便携包未签名。

## 先看一次完整的追踪

**比较四份账单**。在可写的 Windows 便携包目录里打开 PowerShell，运行 `.\demo.exe --timeline`。等待约 18 秒，时间轴会显示四个真实跑过的合成样本。先比较内存峰值相近的“持续写入”和“保留缓存”，再打开“短期写入”，看文件如何从 8 MiB 涨到 12 MiB，最后回到 1 MiB。加上 `--long` 可用约 4 分钟对比缓慢增长和周期回落。演示使用独立目录，关窗后只处理本轮核验过的合成样本。

用 `.\taskfoot-gui.exe --timeline` 打开自己的本机时间轴。选择任务后可以核对初查与末次进程读数。末次采样已空时会显示后续退出，首次结算时的进程证据和保护条件仍会保留。

在可写的本地交付目录打开 PowerShell，运行 `.\demo.exe --trace`。演示新建独立的状态目录。一个合成进程分次申请内存、写入文件，约 11 秒后自行退出。窗口会显示任务账单。关窗后演示程序核对身份并移除本次夹具。请使用同一包内的程序。

记录自己的任务时，用下面的第一行包住一次构建或测试。程序名和参数由你指定。等它显示编号后，可在同一登录会话的另一个窗口运行第二行查看实时读数。第三行只读复测，第四行还会列出当前分配量最大的五个符合条件的文件。

```powershell
.\taskfoot.exe run --label local-test --watch 30 -- cargo.exe test
.\taskfoot-gui.exe --trace <run-id>
.\taskfoot.exe trace <run-id> --now
.\taskfoot.exe trace <run-id> --now --top 5
```

- 把 `<run-id>` 换成完整编号。点击“任务账单”按全部、异常或命令筛选，或使用 `--history` 直接打开。`--bill` 会展开账单依据。
- **看内存**，用进程名切换个体和合计，用私有内存趋势判断是否值得排查。工作集反映驻留页，多个进程相加可能重复计算共享内存。持续增长、反复抬升和慢涨值得复跑同一负载，观察空闲后能否回落。缓存预热也会推高内存，单靠曲线无法诊断泄漏。
- **看磁盘**，移动鼠标或用方向键对齐内存和磁盘读数。图上标着根命令退出时刻。下方按 `tmp` 和 `work` 展示增长区间。点“复测当前占用”查看现在的分配排行，点“核对临时目录”单独对照首次 `verify` 基线。
- **定位当前文件**，命令行加 `--now --top N`，`N` 为 1 到 128。Windows 工作台点击复测时最多列出 8 个文件。排序采用 NTFS 分配量，排除受保护文件及硬链接。排行不写入追踪历史，分享前请检查文件名。
- **看证据**。原始快照保留根命令退出约 2 秒时的作业指标和保护理由。默认观察到这里。`--watch 30` 将观察上限延至退出后 30 秒，确认作业已空便提前返回。历史读数不证明某个 PID 现在仍在运行。
- **看边界**。每条命令只有经 `run` 启动并成功关联 Windows 作业，才有相应进程数据。仅有 Orca 或 Codex 事件的任务沿用目录快照，可以复测登记目录。不会把整个宿主的内存算给某一轮对话。

命令行显示 `0.348`，Cargo 与插件源码版本为 `0.3.48`。此前的集成与回归见[自动接入指南](docs/connections.md)、[真实试用与 v0.339 回放](docs/v0.339.md)、[回调开销](docs/v0.337.md)、[两种入口实测](docs/v0.335.md)、[桌面验证](docs/v0.332.md)、[v0.327 实测](docs/v0.327.md)、[离线开发验证](docs/v0.326.md)和[性能与安全回归](docs/v0.324.md)。

[追踪指标与本机实测](docs/v0.340.md) · [慢涨与回落](docs/v0.341.md) · [分目录增长](docs/v0.342.md) · [当前大文件](docs/v0.343.md)

## 让 Orca 和 Codex 自动记账

在可信项目根目录打开 PowerShell，把下面的路径换成长期保留的程序位置。若只想查看状态，运行第一、三行即可。

```powershell
$tf = 'D:\Tools\TaskFoot\taskfoot.exe'
& $tf connect setup
& $tf connect status
```

- **首次准备**会在项目里新建 Codex 钩子文件，并为当前工作区生成本机 Orca 插件包。已有不同配置时会暂停，不会覆盖。独立接入一项或停用请看[接入指南](docs/connections.md)。
- **授权后生效**。Codex 在可信项目中用 `/hooks` 检查三项定义。Orca 按程序打印的命令检查插件和安装请求，自行决定是否授权。未授权前，状态页不会把文件存在视为宿主已接入。
- **新任务结束后**，用 `& $tf connect status` 核对当前项目最近的账单，或用 `taskfoot-gui.exe --history` 打开历史。Orca 终端里的 Codex 同时接入时，Orca 分配会话目录，Codex 的回合事件结算。独立 Codex 只提供建议目录。空目录不代表项目或共享缓存没有写入。这两类账单都不能直接隔离文件。

## 其他入口

| 现在要做什么 | 从这里开始 |
| --- | --- |
| 在终端看前五处 | `.\taskfoot.exe scan --brief --root "$env:TEMP" --deep --by-allocated`，按 NTFS 分配量排序 |
| 看日常构建摘要 | `.\taskfoot.exe run --brief -- cargo.exe test`，在可信项目中指定可执行文件，完成后按需打开本次账单 |
| 第一次盘点 TEMP | 点“磁盘空间 → 临时文件”。点锁查看保护理由，点心电图检查占用 |
| 看一遍合成实验 | 在交付目录运行 `.\demo.exe`，无需模型账号、Node 或真实项目 |
| 找占用空间最大的位置 | `.\taskfoot.exe scan --root "$env:TEMP" --deep --space --top 5`，包含未分类和受保护内容 |
| 构建或更新正在进行 | 给上一行加 `--out .\inventory.html`，生成仅含盘点信息的离线页面，不探测文件共享冲突 |
| 把稀疏、压缩文件的影响考虑进去 | 给 `scan --space` 或 `review --space` 加 `--by-allocated`，改按 NTFS 报告的分配量排序 |
| 检查这些位置有哪些风险 | `.\taskfoot.exe review --root "$env:TEMP" --space --top 5`，显示已检查文件数、共享冲突、保护理由和下一步 |
| 在浏览器里逐处复核 | 给上一行加 `--out .\review.html`，输出到盘点范围外的新文件 |
| 一次看变化和占用 | 有基线时给 `review --space` 加 `--since latest`，可在离线页面筛选“有变化” |
| 找旧副本 | `.\taskfoot.exe scan --root "$env:TEMP" --deep --top 5` |
| 过几天复查同一批位置 | `.\taskfoot.exe baseline --root "$env:TEMP" --top 5` 保存，再用 `.\taskfoot.exe changes --root "$env:TEMP" --since latest` 对比 |
| 检查特定目录 | `.\taskfoot.exe review --root .\work --top 10`，核对 Git、依赖清单、锁文件以及共享冲突 |
| 盘点 Rust 调试产物 | 在工具目录里把 `scan --root` 的参数换成需要盘点的 `target\debug` 路径，带上 `--space --deep` |
| 观察一次测试 | `.\taskfoot.exe run --label smoke -- .\taskfoot.exe --help` |
| 自动登记 Agent 事件 | 在项目目录执行 `taskfoot connect setup`，按[接入指南](docs/connections.md)审核，然后用 `taskfoot connect status` 看最近记录 |
| 查任务账单 | `.\taskfoot.exe history` 查编号，再执行 `.\taskfoot.exe bill <run-id>` |
| 查 TaskFoot 登记区现在还有多大 | `.\taskfoot.exe audit --top 5`，再用 `.\taskfoot.exe audit <run-id>` 核对单处 |
| 查看磁盘趋势 | `.\taskfoot.exe dashboard --out .\tasks.html`，自行打开生成的离线页面 |
| 找回已隔离的缓存 | `.\taskfoot.exe vault`，再按提示用 `plan` 复核原位置 |

源码构建见[下方](#从源码构建)。命令里的 `<run-id>`、`<token>` 请替换为本机输出的值。示例默认从包含可执行文件的目录运行。

## 从终端开始，按需查看账单

只看现有目录用 `scan --brief`。要记录一次命令的临时目录和子进程，才需要 `run`。根命令结束后默认有 2 秒进程观察期，可用 `--watch 2..3600` 设置退出后的总观察秒数。对于耗时很短的命令，这段等待可能超过命令本身的用时。

`run --brief` 只缩短 TaskFoot 写到标准错误的摘要。命令参数、标准流、退出码、完整记录和观察时长不变。按原样保存专用临时目录与工作目录，不启动图形界面。示例在可写的本地交付目录里用另一个 TaskFoot 进程显示版本号。

```powershell
.\taskfoot.exe run --brief --label first-run -- .\taskfoot.exe --version
.\taskfoot.exe bill <run-id>
.\taskfoot-gui.exe --bill <run-id>
```

后两行任选其一。把 `<run-id>` 替换为同一次运行的完整 UUID。终端提示中的程序名适用于已在可信 PATH 中的程序，便携包里请加 `.\` 或用程序的完整路径。只需单份账单时可以跳过历史列表，编号缺失或错误不会回退到别的任务。`taskfoot-gui.exe --history` 可直接打开任务记录。手动盘点不会补记历史，宿主接入仍需自行启用。

## 在桌面工作台里盘点目录

1. 按 `Ctrl+2` 或运行 `.\taskfoot-gui.exe --scan`。选临时目录、应用数据、下载目录或一个自选位置。“个人文件夹”打开选择器，选一个具体子目录。拖入目录或用完整路径启动会直接开始扫描。
2. 选择矩形图、旭日图或列表。外圈按依赖、归档、受保护、其他内容分段。悬停看占比，单击图中的目录或双击列表进入，点击圆心、面包屑或按退格键返回。搜索和排序只作用于保留的排行。两个口径各保留前 128 个位置的并集，百分比按整个已观测范围计算。最大文件页按当前口径显示至多 50 个可定位文件，不列受保护项、硬链接或分配量未知的文件。
3. 按 `F5` 重新扫描，点大小变化查看依据。仅当两次扫描完整且根目录身份相同才计算差值。单项比较以排行内的身份为准，跌出排行不能说明文件已经消失。换路径或关窗后，这份比较不写入历史。跨天比较可用下方 CLI 基线。
4. 点击**开发产物**看 Rust、Node、Python 和 Git 工作树线索。这里根据路径归类。旧目录可能仍有用途，工作树可能含未提交内容。检查占用会短暂尝试独占打开，遇到共享冲突再向系统查询进程名和 PID。读数只代表当时。
5. 在 Windows 上，绿色表示识别到合规的 Python 字节码和对应源码，黄色需要自行判断，红色禁止勾选。清单最多 64 项、来自 12 次扫描，支持跨目录选择。通过预览、勾选确认、再次核验后才调用系统回收站。无法核验或回收失败就保留，程序没有永久删除的后备操作。**回收站仍可能占用原磁盘，清单按文件长度估算，不能视为已释放空间。**

在可信的 Git 仓库根盘点后，点**Git 工作树体检**，或用 `taskfoot worktrees --root <仓库目录>`。可查看未提交修改、分支是否合入、关联工作树占用和可能重复的构建缓存。只读取本地引用，远程状态取决于上次同步。缓存类型相同不代表文件内容相同，已合入也不保证目录可以删除。账单有 Git 基准时可核对分支和提交。体检的 `--json` 可能包含本机绝对路径、分支名和建议命令，分享前请检查。

允许复核的范围很窄，包括单个普通临时文件或日志、只含这些文件的单层目录、有源码可核对的特定字节码目录和大型归档。归档可能是唯一成果。项目标志、敏感内容、共享、链接、任务状态、应用配置、疑似数据库日志、无法确认的引用等会阻止操作。预览有 90 秒时限。不要在其他程序仍可能改写目标时回收。[详细边界和失败处理](docs/v0.344.md) · [新增保护与复核实验](docs/v0.345.md)

快捷键有 `Ctrl+K` 快速查找、完整工作台内用 `Ctrl+1…4` 切页、`Ctrl+F` 页内搜索、`Ctrl+O` 选择目录、`Ctrl+H` 隐藏盘点根路径、`Esc` 取消扫描或关闭弹窗、`F1` 帮助。隐藏根路径后，文件名和确认框内的位置仍可见。界面支持跟随系统、深色、浅色，启动时也可在其他参数前加 `--light` 或 `--dark`。

### 自测桌面程序的开销

想知道完整工作台此时独占了多少物理内存，先看基准中的**整组私有工作集**。排查长期增长时，再对照**整组私有提交**和句柄数。工作集直接相加会重复计算共享页。系统不提供私有工作集、或没读全整组进程时，对应合计显示未知。

在可写的独立交付目录运行 `.\bench_desktop.exe --stress --compare`，用一万个 128 B 合成文件比较 70 次窗口刷新和 70 个独立 CLI 进程。只看窗口可省略 `--compare`，省略 `--stress` 则为 8 轮。使用 `.\bench_desktop.exe --resources` 复现追踪过程、自动切回账单和刷新历史。需要同版本程序、Windows 图形会话和 WebView2。

`.\bench_desktop.exe --overview --stress` 观察轻量首页 120 秒，再最小化 10 秒。换成 `--full --stress` 可按相同口径观察完整总览。`--switch` 检查三次往返，`--switch --stress` 检查十次，再静置两分钟。基准输出本轮合成目录的位置、进程计数和资源读数，不输出开发进程清单。

用 `.\bench_desktop.exe --soak 60` 观察完整总览一小时，再看最小化与恢复。加 `--lite` 单测轻量首页，加 `--idle` 对照未开始扫描的盘点页。可用 `--standby 3` 检查三次长时间最小化、`--minimize 10` 对照两种界面的短时恢复，或用 `--cycles 30` 反复按 F6 并静置十分钟。请在本地可写目录运行，长测期间无需操作测试窗口。网页视图关闭后，辅助进程可能延迟退出。[v0.347 长测与复现方法](docs/v0.347.md) · [v0.346 短测](docs/v0.346.md)

用 `.\bench_desktop.exe --repeat 1000` 连续刷新同一份合成盘点，或用 `.\bench_desktop.exe --resources --repeat 1000` 反复请求刷新账单。可选 1 到 1,000 次。超过 70 次会追加 3 分钟静置，并在完整工作台最小化 75 秒后检查原页面是否保留。

用 `.\bench_desktop.exe --folders --compare` 可复测轻量盘点和命令行。加 `--stress` 执行 70 轮。轻量盘点只保留当前层按分配量排序的前 128 处、保护原因和计量状态。需要切换文件长度排行或处理文件时，打开完整工作台重新盘点。

基准在独立桌面运行测试窗口，采集主进程计数和包含 WebView2 的整组计数，工作集合计可能重复统计共享页。首次运行不清空系统缓存。窗口计时从请求刷新到回到结果页，CLI 计时包括进程启动和退出。只在身份和内容核验通过后移除本轮合成样本。

## 先找出最值得复核的五处

解压本地交付包，在含 `taskfoot.exe` 的目录打开 PowerShell。以下命令只读当前用户指定的 TEMP 目录元数据，不读取文件内容，不写历史，也不执行清理。只需快速查看时，先运行这一条。

```powershell
.\taskfoot.exe scan --root "$env:TEMP" --brief --deep --by-allocated
```

`scan --brief` 默认展示最大的 5 处，按位置给出保留或核对建议。`--top` 可选 0 到 128，0 只看摘要。默认按文件长度排序，加 `--by-allocated` 后与桌面默认排行一致。`--deep` 让扫描上限与桌面相同。该模式不检查占用，不能与 `--details`、`--out` 或 `--json` 混用。部分结果仍返回 4。要看文件长度、类型、时间和保护原因，可用完整文本。

```powershell
.\taskfoot.exe scan --root "$env:TEMP" --deep --space --top 5
```

先看首行覆盖范围。`--space` 在同一次扫描中把顶层文件和目录按全部已观察字节排名，能看见未分类的大文件。接下来的“优先复核”只按依赖和归档排名。两张表会重叠，不能相加。去掉 `--space` 就只看复核排行。

`--space` 还会解释未分类内容。每个位置显示主要文件类型、文件数、保护原因和最近文件修改时间。加 `--details` 可定位最大的未分类文件，最多 128 个。`--json` 中的 `stats.other_types` 按去重后的未分类字节汇总，`space[].other_types` 给出每处的构成，`other_files` 只列排名靠前的相对路径。各项都已计入 `other_bytes`。类型只根据名称推测，未读取文件内容，不能证明安装来源、文件用途或重建能力。`stats.other_hint_bytes` 排除通用数据后缀、临时后缀、无扩展名及未知后缀。

再看前五处占已观察复核量的比例。同一顶层目录里多份依赖和归档合并排名，直接位于扫描根下的归档各占一行。每行给出相对位置、类别和复核项最近的修改时间，必要时标出最大的子项、保护理由和跳过情况。不要整目录处理。归档可能是唯一成果，手动盘点无法判断创建者和当前使用者。

**文件长度和分配量分开看。** `--space` 默认按逻辑长度排序，`--by-allocated` 调整顶层位置的排行和检查顺序。复核、保护、分类、64 MiB 阈值及基线变化仍按逻辑长度。普通文件取 [FileStandardInfo 的 AllocationSize](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_standard_info)，稀疏和压缩文件在同一已核验句柄上查 [FileCompressionInfo](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_compression_info)。[NTFS 稀疏文件](https://learn.microsoft.com/en-us/windows/win32/fileio/sparse-files)的长度可以远大于分配量。

`stats.allocated_bytes` 是已观察文件默认数据流的分配量合计。缺读时省略该合计，`stats.allocation` 保留已知字节数和缺读文件数。单处未知为 `allocated_bytes: null`。按分配量排序时未核实的位置排在已知结果后，存在缺读则退出 4。硬链接按文件身份只计一次。未计目录和文件系统自身开销、附加数据流等。分配量也不能直接作为可释放空间。

| 想看什么 | 用法 |
| --- | --- |
| 比较小的目录 | 省略 `--deep`，默认最多 20 万项或 30 秒 |
| 较大的 TEMP | `--deep` 提高到 100 万项或 120 秒，仍会跳过无权限对象和重解析点 |
| 自选上限 | `--max-entries 400000 --max-seconds 60`，分别接受 1 至 100 万、1 至 300 的整数，显式值覆盖预设 |
| 单个依赖目录、归档和保护清单 | 加 `--details`，位置、单项、保护明细分别取前 N，默认 N 为 10。用 `--top 0` 仅看文字摘要 |
| 交给脚本分析 | 加 `--json`。先检查 `complete`、`warnings` 和 `stats`，再读 `review_groups`。`space` 只在有留存排行时输出。单项 `findings` 已计入分组，不能相加 |

条目或时间任一先到就停止继续扩展。耗时包含正在完成的系统调用和汇总，可能略超设定值。遇到上限时，按提示提高上限可从头重扫。**退出码 4 表示结果不完整**，统计仅覆盖已观察部分。提高上限不能解决权限拒绝、链接跳过或扫描中发生的变化。详见 [v0.2 验证记录](docs/v0.2.md)。

## 离线盘点和复核页面

构建或更新进行中，建议先用 `scan`。在盘点范围外的可写目录运行下方命令。只看合成样例时可以打开交付包的 `scan-example.html`，或运行 `.\demo.exe scan`。

```powershell
.\taskfoot.exe scan --root "$env:TEMP" --deep --space --top 5 --by-allocated --out .\inventory.html
```

`scan --space --out` 使用同一轮盘点结果，支持前 1 至 128 处。不会尝试独占打开文件或运行 Git。页面标明“未检查文件占用”，支持按保护原因、依赖和大归档筛选。退出码 0 表示扫描完成，无法证明文件空闲。部分扫描返回 4 并提示遗漏。导出成功时，`--json` 会额外给出 `written: true`。页面含选中的顶层相对名称，不嵌入未分类大文件的路径清单。命令行详细输出和 JSON 可能含更深的相对路径。

需要检查文件是否有共享冲突时，另用 `review`。可打开交付包的 `review-example.html`，或执行 `.\demo.exe review` 重新生成合成样例。

```powershell
.\taskfoot.exe review --root "$env:TEMP" --space --top 5 --probe-seconds 15 --out .\review.html
```

自行打开新生成的 HTML。左侧能按占用、保护和未查完筛选，也能搜相对名称或类型。选中位置后查看已检查路径、共享冲突示例、保护原因、留存构成和复核建议。上方是整个已观察范围的汇总，筛选只改变下方清单。截断时仍输出报告，退出码为 4。加 `--json` 可检查 `written`。仅使用内嵌样式和脚本，无外部资源、文件跳转或清理按钮。

报告含本机相对名称，分享前请复核。工具拒绝覆盖已有文件、写到扫描范围内或者经联接写入。需要重新导出时请另取新文件名。

## 过几天，原来那几处还在吗

只有主动保存基线才登记手动盘点结果。先运行第一条，之后用第二条对比。需要回看更早的结果时，用第三条找编号，把 `latest` 换成该编号。

```powershell
.\taskfoot.exe baseline --root "$env:TEMP" --top 5 --by-allocated
.\taskfoot.exe changes --root "$env:TEMP" --since latest
.\taskfoot.exe baselines --root "$env:TEMP"
```

保存和复测采用深度扫描预算。省略 `--by-allocated` 时按文件长度选择前 N 处，复测沿用原基线的排序方式。三条命令都支持 `--json`。基线在 `%LOCALAPPDATA%\TaskFoot\baselines\<编号>\baseline.json`，含根和前 N 处的本机身份、相对名称、计量与元数据摘要，不存绝对路径和文件内容。默认前 10 处，最多 128 处。基线保留到人工处理，不覆盖旧记录，不能与所选根重叠。`changes` 和 `baselines` 不写盘。身份只用于本机核对，不随默认 JSON 导出。

`baselines` 按目录身份查找，默认显示最近 10 份，可加 `--top 1..128`，不重扫目录内容。查找最多读取 512 份登记、用时预算 5 秒。若列表被截断、发生变化或存在损坏登记，`latest` 不自动退回较早的数据，可明确指定有效编号。最新记录本身可能只覆盖部分文件。

复测跟踪原排行，能识别跌出排行、变空、同层改名、同名替换和本次新进入排行的位置。只在两次扫描完整且根身份相同的情况下计算总量变化。`decrease_bytes` 为负表示增长。缺失、改名、替换、含共享文件的位置不计算单处变化。`same_observed_metadata` 仅比较已观察到的去重文件身份、长度及修改时间，不检测目录内所有改名或保持时间戳的改写。含跳过项时返回 4，仍可核对观测证据。移动至同盘其他位置也会改变目录量。任何变化都不能证明物理空间已释放。

`changes --json` 的 `allocated_decrease_bytes` 是两次 NTFS 分配量的差。旧基线缺读或有一次不完整时返回 `null`。分配量减少同样不能归功于工具或当作已回收空间。

如果只关心**现在最大的几处**，已有基线时可以在一次盘点中复核这些位置的变化、保护原因和文件占用。下面这条命令按当前分配量选择前五处，复核探测另有 15 秒共享预算。

```powershell
.\taskfoot.exe review --root "$env:TEMP" --space --by-allocated --top 5 --probe-seconds 15 --since latest --out .\review-since.html
```

命令不会创建或覆盖基线。`--since` 也接受具体基线编号。`--json` 的 `baseline` 给出所选基线摘要，`checks.items[].history` 记录各处的对照结论。先用卷和文件身份匹配，遇到同名替换、换名、共享文件或任一次目录扫描有遗漏时不计算单处变化量。基线排行未收录的位置可能早已存在，不能据此归因。筛选“有变化”可定位观察到文件信息、名称、对象或分配量变化的位置。查看上次入选、这次跌出排行的位置请用 `changes`。

## 在空目录运行演示

使用本地交付包时，在解压后的可写目录运行。也可以把构建得到的 `target\release\taskfoot.exe` 和 `target\release\examples\demo.exe` 放在同一个可写的普通 NTFS 空目录。在该目录的 PowerShell 中执行以下命令。

```powershell
.\taskfoot.exe --help
.\demo.exe
```

演示约 10 秒。请预留 160 MiB。演示程序在当前目录新建随机命名的合成目录，将子进程的 LOCALAPPDATA 指向这里。它不访问你的任务历史。正常结束会清理这次合成夹具，异常中断可能留下 `taskfoot-demo-<UUID>`，可自行复核。

1. `scan` 盘点一个模拟的旧目录。3 MiB 和 5 MiB 的两份依赖合为一处，64 MiB 归档单列。1 MiB 环境配置与模拟数据库受保护。合计 73 MiB，值得复核 72 MiB，归属未知。保存基线后由夹具把归档移出，`changes` 验证原目录减少 64 MiB。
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

## TaskFoot 自己留下了多少

`audit --top 5` 只读重扫本机 `%LOCALAPPDATA%\TaskFoot\runs`，显示当前最大的五处，默认 10 处，最多 128 处。总数包括隔离目录、记录文件及未能对应登记的内容，不包含 WebView2 配置和缓存、程序、源码、基线、手动导出的文件或仓库编译目录。各轮账单可能指向同一目录，因此工具只对当前文件按身份汇总一次。

`audit <run-id>` 分列 `tmp`、`work`、同卷隔离区、记录文件和其他项目。都会使用深度扫描预算，支持 `--json`。当原账单、当前计量及身份均可核验时，分列两个专用目录的变化。负值表示增长。硬链接会影响分区归属，此时不计算分区变化。含无法辨认的隔离项、顶层超过 256 项、缺失账单、跳过项或身份异常时返回 4。会话回合显示真正使用的目录编号，不计算单轮变化。

`verify` 只对比 `tmp`。例如一个 1 MiB 的缓存移到同卷隔离目录后，`verify` 报告临时目录减少 1 MiB，`audit` 同时显示隔离目录还有 1 MiB。登记区留存总量不变。`audit` 仅核对隔离目录身份与长度，恢复前还要用 `plan` 重新检查。两种盘点都不授权删除。

## 复核与可恢复隔离

先用 `scan` 只读盘点。需要检查具体位置时，可以选择下列两种方式。

- **TEMP 等混合目录**用 `review --root "$env:TEMP" --space --top 5`。按全部已观察字节排名，分别检查共享冲突、特殊属性与附加数据流，给出下一步。此模式不执行 Git、不读取文件内容、不创建历史。共享检查会尝试短暂独占打开文件，可能与同时打开文件的程序冲突，繁忙系统优先用 `scan`。默认在扫描后共用 5 秒、20 万项预算，可加 `--probe-seconds 15`（1 至 30 秒）。系统调用可能超时返回。核对已检查路径数与去重文件数时，注意硬链接可有多个路径。预算耗尽、检查不完整或仅覆盖部分位置时返回 4。
- **可信项目根**用 `review --root .\work --top 5`。它可调用已安装的 Git 查看根目录状态，检查依赖与归档。检测到清单和锁文件仍需自己确认依赖可以重装。没有发现文件共享冲突也不能排除全部活动引用。

`review --root <dir> --top 5` 按依赖或归档**单项**检查。`--json` 的 `deletion` 针对整个所选根，给出 `hold` 或 `not_proven` 及原因。`safe_bytes: null` 表示无法确定。即使退出码为 0，也只代表复核完成。两份依赖字节数相同不能证明内容相同。

**Git 范围**仅限当前明确指定的可信仓库根。未发现 `.git` 标志时不向上查找。识别普通仓库和可相互核对的 Git 工作树。v0.327 起，损坏的标志不能再借用上级仓库的状态。索引中有子模块、`assume-unchanged` 或 `skip-worktree` 文件时，不进入子模块或推断被跳过文件没有变化。`git.state` 返回 `unknown`，`git.limitation` 说明原因，暂缓隔离。即使正常也不包含被 Git 忽略的文件。切换版本后，请使用新版本重新预览和确认。

`review --space` 遇到共享冲突仍会尝试通过只读属性核验同一文件，继续核对整组文件身份，避免一个被占用的文件掩盖其他文件的替换。`checks.items[].probe.busy_logical_bytes` 是发生冲突的文件长度合计，仅在该处检查完整、与盘点相符且无共享文件时给出。一个硬链接文件可能有多条冲突路径，无法去重核实时显示未知。占用是当时的观测，无法据此推断哪个程序可以关闭。

`plan` 只预览。仅当一次 `run` 成功、作业观测完整且没有存活进程、复核通过时，才可能为其专用 `tmp` 中特定 Vite 或 Prisma 缓存给出单项确认码。新增附加数据流、只读或隐藏等特殊属性、目录替换、身份不明都会阻止移动。请从原启动目录预览，确认无人使用且缓存可重建后，再手动执行相应命令。

`.ssh`、`.npmrc`、常用密钥和证书后缀、数据库文件、虚拟磁盘与备份名称等在依赖树内仍优先保护。专用临时目录出现凭据、环境配置、备份或数据文件等迹象时，暂缓隔离。确认时再次检查，已有缓存仍可按原条件尝试恢复。会跳过带文字方向控制符等无法安全显示的名称并标注不完整。识别按名称进行，存在误判和遗漏。完整示例见[保护规则](fixtures/contracts/rules.json)。

从 v0.321 起，`src` 或 `outputs` 下的凭据、数据库等会按更具体的原因保护，`.docker`、`.yarnrc.yml` 和 `NuGet.Config` 等可能含凭据的配置也纳入。旧版本可能仍为同一任务中其他缓存给出确认码。请用新版重新运行 `plan`，新版确认时也会重扫这些位置。

```powershell
.\taskfoot.exe plan <run-id>
.\taskfoot.exe quarantine <run-id> --confirm <token>
.\taskfoot.exe vault
.\taskfoot.exe restore <run-id> --confirm <token>
```

隔离采用同卷目录改名，**释放空间为 0 B**。恢复前再次检查身份和内容元数据，原位置被占时拒绝覆盖。CLI 隔离命令不会移动手动扫描的 TEMP 内容、Agent 事件目录、整个依赖树、交付物或归档。详见[隔离条件与失败处理](docs/v0.3.md#隔离与恢复)。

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

上述命令中除 run 外都可加 `--json`，stdout 只含一份 JSON。参数错误或无法启动返回 2，报告缺失或损坏返回 3，扫描不完整或复测不可比返回 4。`trace` 对实时预览、纯事件、旧版缺少采样或部分读数也返回 4，仍输出可用结果。show 可读即返回 0。命令实际执行后 run 优先透传根程序退出码，仍请留意 stderr 的写报告错误。

## 如何读报告

文件长度按卷序列号和 128 位文件 ID 去重。多硬链接按共享保护。先剔除项目源码、交付目录、密钥配置、数据库及伴随文件、虚拟盘和已识别的数据树。复核清单只包括最外层 node_modules 的普通第三方依赖和依赖外至少 64 MiB 的 zip、tar、tar.gz、tgz。包内数据库仍受保护，归档可能是唯一成果。文件名和目录规则无法覆盖所有自定义布局，不能按上层目录整体处置。

`show` 和 `verify` 只统计专用临时目录，`bill` 另列工作目录。项目内依赖、共享缓存、硬编码路径、WSL 和 Docker 内的写入通常不在范围内。目录归属不能证明每个文件的写入者。文件长度、复核量和目录减少量都不能用来推断已释放的物理空间。

`scan`、`review` 和命令账单会显示 TaskFoot 自身的峰值工作集与峰值提交内存。两者不相加。旧账单和纯事件观察没有这些读数。`bill --json` 的 `tool_memory` 在写出报告前采集，外部测到的完整进程峰值可能略高。

根进程用时单独报告。退出后等待 2 秒再采样 Job 累计 CPU 和峰值提交内存，以及当时仍在作业内的 PID。累计 CPU 可以超过墙钟时间。提交内存与实际物理内存占用不同。脱离 Job 的进程不在观测范围。作业关联失败时指标为 null，进程列表为空数组才表示当时未见残留。请在确认用途和活动引用后自行处理。

## 本地状态与隐私

每次登记使用 `%LOCALAPPDATA%\TaskFoot\runs\<UUID>\`，包括 `started.json`、`context.json`、`tmp\`、`work\`。`run` 另存 `report.json`，结算后有 `bill.json`，观测结束后另写有上限的 `trace.json`，符合隔离条件时保存 `receipts.json`。Orca 同一终端的后续回合使用首次登记的目录。登记保存本地目录身份，报告只记相对路径和观察结果。JSON 包含本地标签、相对文件名和进程名，请勿把敏感内容放入标签，分享前自行脱敏。示例见 [合成报告](fixtures/contracts/report-v1.json)。

工具没有自动清理或过期策略。历史和专用目录会累积，请定期人工检查，保留需要的文件。已在运行的子进程可能仍在使用目录。删除或移动状态可能使历史无法读取或复测。请勿将 LOCALAPPDATA 指向不受信任的位置。

Windows 工作台会在 `%LOCALAPPDATA%\TaskFoot\WebView` 下建立 WebView2 配置和缓存。关闭首次提示时只记住这项选择。它们与 `runs` 分开。总览只显示匹配的进程名称、PID 和资源指标，不读取进程命令行。图形启动使用独立后台命令，不保存输入的程序参数和输出。可选的 Orca 插件由 Orca 另启 Node 宿主。安装新版本不会替换现有插件和受信任的钩子。

## 从源码构建

产品可通过 `cargo build --locked --release` 构建，HTML、CSS 和 JavaScript 嵌在桌面程序里，不需要 Node、Vite 或前端构建步骤。Windows 的完整工作台需要系统 WebView2。macOS 与 Linux 的桌面端目前为预览，使用本机 WebKit。平台依赖和只读限制见[运行环境](docs/v0.344.md#运行环境)，本轮的测试步骤与结果见[验证记录](docs/v0.348.md)。

**频繁改版本时**，在仓库根目录运行 `.\scripts\build-local.ps1 -Check`。这个入口直接使用已安装的本地 Windows x64 MSVC 工具链，要求依赖已缓存。默认查找 Rustup 的稳定版目录，其他安装位置可加 `-Toolchain 'D:\Rust\本机工具链目录'`，该目录下须有 `bin\cargo.exe` 和对应标准库。脚本只在本进程设置工具路径和离线参数，退出时恢复。缺少工具时会报错，不尝试安装或更新。脚本与测试只适合自己信任的本地项目和编译器。

内层验证会在本轮新建的 `target\local-check-<UUID>` 下执行格式检查、编译检查、Clippy 和测试。关闭增量编译和调试符号，保留调试断言。完成后报告文件总长度，核验目录身份和扫描完整度，再移除本次夹具。若发生错误，请核对保留的验证目录。外层 release 编译产物及既有 debug 缓存保留。`check_local.exe` 和 `bench_workflow.exe` 是开发样例，请通过构建脚本启动。使用 `.\scripts\build-local.ps1 -Verify` 可离线构建并测试发布版。两个主程序在 `target\release`，演示、样例和基准在 `target\release\examples`。

**已有 Rust 环境的常规流程**可按下列命令构建。Cargo 的 `--offline` 仅控制 Cargo 联网行为。若 PATH 上的命令由 Rustup 转发，工具链管理器仍可能尝试安装或刷新组件。希望避免此行为时请使用上面的脚本。

`scan --space` 对符合 Rust 编译会话目录布局的 `dep-graph.bin`、`query-cache.bin`、`work-products.bin` 和相关目标文件单列 `rust_incremental` 类型线索。不同工具链的命名可能不同，单个 `.bin` 文件不足以识别。它仍属于未分类内容，不提供隔离或删除授权。

完整测试需要 Git for Windows。使用稳定版 Rust 的 x86_64-pc-windows-msvc 工具链和 Visual Studio C++ 构建工具。依赖已缓存时可离线运行。构建产品与演示分别执行最后两条构建命令。

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
cargo build --locked --release --examples
.\target\release\taskfoot.exe --help
.\target\release\taskfoot-gui.exe
.\target\release\examples\demo.exe --trace
.\target\release\examples\demo.exe
```

若准备分发本地构建，可在最后执行 `.\scripts\build-local.ps1 -Verify`。脚本为本次构建重映射 Rust 源路径，再对主程序和演示程序检查用户主目录、Cargo 目录和仓库路径，打印 SHA-256。普通 `cargo build` 可能把依赖源码的本机路径嵌入程序，重新构建后请再次运行脚本。脚本不修改全局设置。

用 `.\scripts\build-local.ps1 -BenchHooks` 测量两种入口下各 6 轮合成任务的回调时间和进程内存，详见[自动接入验证](docs/v0.337.md)。

用 `.\scripts\build-local.ps1 -BenchWorkflow` 在合成项目上复跑 5 次真实的离线 Cargo 构建和测试。记录临时目录、独立工作目录和原项目目标目录的大小，分列工具进程与作业的内存。

用 `cargo run --locked --release --example bench_scan` 复跑手动扫描基准。加 `-- --large` 会在本仓库的 target 下新建 217,828 项合成样本，分别验证默认上限、一秒上限和深扫。造样和移除文件需要额外时间，正常结束自动移除本轮样本。

仅一棵依赖树很大时，空闲读线程可参与同一层子目录的扫描，最多 4 个读线程，仍共用一套条目上限和文件身份表。用 `cargo run --locked --release --example bench_scan -- --nested` 可在单个顶层位置复跑 102,806 项实验。对照已有旧版时另加 `--baseline <旧版程序路径>`。只使用你自己构建或信任的程序。

`--nested --large` 组合会建立 328,966 项合成树，每版交叉扫描 3 次，用独立进程读取 TaskFoot 峰值工作集和提交量。v0.322 起，文件记录按需分块存放，扩容时只重新排列索引，核对同卷完整文件身份。条目数、目录结构和路径长度仍会影响内存。

用 `cargo run --locked --release --example bench` 复跑 A11。每轮在当前目录新建 1 万个 128 字节文件，分别测首次扫描、两次紧接的扫描和 5 个空任务。首次扫描未强制清空系统缓存。计时包含进程启动和报告写入，另列扣除固定 2 秒后的耗时。峰值工作集由外部测量程序采样包装器进程，和报告里的作业峰值提交内存分开。正常结束自动移除本轮基准夹具。

本仓库使用静态 C 运行库。本地开发构建未签名。测试和演示中断时可能留下合成目录。扫描额外限制为 256 层，保守拒绝含 `..` 的路径、SUBST 和重解析祖先。名称为 src、outputs 等的祖先可能让其下方的整个样本受到保护，建议在普通空目录复现实验。

详见 [v0.310 实测与安全边界](docs/v0.310.md)、[v0.3 使用与验证](docs/v0.3.md)、[v0.2 实测与交付](docs/v0.2.md)、[初版设计取舍与边界](docs/design.md) 和 [原始方案](MVP-Orca.md)。v0.1 的 [独立验收](docs/verification.md) 与 [交付记录](docs/delivery.md) 作为历史资料保留。
