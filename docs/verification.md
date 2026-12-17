# TaskFoot v0.1 独立验收记录

2026-12-15 在 Windows 11 x64 本机验收集成提交 `4f6ca98ba9349e1a268b3785e3a00a62d0ef0023`。先运行 release 公开命令，再核对故障注入和报告组装。仅使用本 worktree 下 `target` 内新建的隔离目录、普通用户令牌和合成数据。所有大小均为逻辑文件长度。

**12 项均有证据，未发现阻断项。** 10 项通过公开入口验证，A07、A08 结合模块测试通过。按编号计为通过 12、失败 0、整项跳过 0。A07 公开 CLI 故障注入、A08 公开 CLI 默认条目及时间上限压测和权限拒绝均未执行，具体覆盖见下文。

## 结果与复现索引

下表的 `aXX` 是 [CLI 测试](../tests/e2e_cli.rs) 的名称前缀。可在下方 Cargo 命令的 `--test e2e_cli` 后添加前缀单跑。首次报告、进程和文件的动态信息不作固定值断言。

| 编号 | 结论 | 复现方式和脱敏证据 |
| --- | --- | --- |
| A01 | 通过 | `a01_a09` 生成 8 MiB 依赖、64 MiB 归档、1 MiB 其他文件。留存 76546048 B，复核 75497472 B。单独扫描同型样本得到[实测 JSON](../fixtures/e2e/scan-a01.json)。`--top 1` 仅缩短清单，复核量仍为 72 MiB。 |
| A02 | 通过 | `a02` 的两个硬链接合计按 8 MiB 保护，嵌套第三方源码 1 MiB 只归入最外层一次。总量 9 MiB。根名与任务标签同为 review-75，仍显示 `attribution=unknown`，不建历史。 |
| A03 | 通过 | `a03` 的 junction 指向同一夹具内、扫描树外的 64 MiB 归档，跳过 1 项并返回 4。以 junction 为根返回 2。18 个哨兵和 64 MiB 交付归档均受保护，哨兵内容与修改时间不变。依赖包内仅有 17 B 第三方源码进入复核。覆盖 Git、未提交源码、环境文件、模拟数据库和伴随文件、PG_VERSION、容器数据目录名、虚拟盘及交付目录。 |
| A04 | 通过 | `a04` 并行跑两个 review-75，使用相同相对文件名，UUID、临时目录与报告各不相同。两份报告分别是 3145728 B 和 7340032 B。 |
| A05 | 通过 | `a05` 的两个样例各在专用目录外、夹具内写 9437184 B。混合写入仅计目录内 1 B，忽略 TEMP 时计 0 B。摘要写明不含目录外写入且无法证明写入者。 |
| A06 | 通过 | `a06` 根命令退出 7，包装器与历史均为 7。至少 2 秒后见 1 个子进程和 `live_descendant`。8 秒自退样例留下完成标志，再读历史仍是当时的快照。 |
| A07 | 通过，分层验证 | 下述真实关联失败注入与报告组装各通过 1 项。`a07` 仅回放合成的降级历史，中文输出为“当时仍运行 未知”，显示暂缓。 |
| A08 | 通过，分层验证 | `a08` 触达 256 层深度上限，报告为 `partial`，含 `scan_limit` 和 `incomplete_scan`，仅观察到 31 B。移出合成最终报告模拟只剩登记的中断状态，`show` 返回 0 并解释中断。两种状态的 `verify` 均返回 4，减少量为 null。权限和预算另有 3 项模块验证。 |
| A09 | 通过 | `a01_a09` 将归档移至同卷夹具内另一目录，仍可核对其长度。复测 73 → 9 MiB，减少 67108864 B。目录缺失和同名替换均得 4、`identity_changed`、`decrease_bytes=null`。初报字节不变。 |
| A10 | 通过 | `a10` 检查中文空格路径、空参数、引号、反斜杠和管道字符。越界 ID 返回 2，无历史的合法 UUID 返回 3。命令行及环境标记未出现在登记、报告、标准流和 JSON，失败启动不回显敏感路径。 |
| A11 | 通过 | release 基准测量 1 万个文件与 5 个空任务，见下表。所有被测包装器均退出，结束后按本轮可执行文件路径复查，驻留实例为 0。 |
| A12 | 通过 | 依 README 将两个 exe 放入独立空目录，普通用户运行帮助和三步演示。扫描 73 MiB，同标签任务分别 73 和 3 MiB，其中一个记录存活子进程。移出归档减少 64 MiB，替换目录拒绝比较。结束后该目录只剩两个 exe。 |

### A07、A08 证据的边界

- A07 的 `runner::tests::assignment_failure_executes_once_and_preserves_exit_and_files` 在挂起的真实探针上用无效 Job 句柄触发关联失败。启动计数只有一行，结果文件 317 B，退出码 7，`job_unavailable`，CPU、峰值提交、采样时间、进程列表四项均为 null。`store::tests::job_failure_is_partial_without_losing_the_exit_code` 以相同降级字段调用报告组装并验证 `partial`、`unknown_processes` 与退出码 7。公开 CLI 无故障开关。展示测试仅替换本轮合成报告，不能证明产品运行时触发过该故障。
- A08 的 `disk_scan` 单独对新文件拒绝读取元数据，跳过 1 项并保留已观察的 7 B，警告为 `permission_denied`。注入 3 项预算和零时间预算分别触发条目及时间上限。多页目录截断后已观察的 200 B 全部保护，复核清单为空。公开 CLI 用实际深度限制验证部分结果。没有创建 20 万项、等待 30 秒超时或强行终止进程。

### A11 实测

Windows build 26200，AMD64 Family 25 Model 97，32 个逻辑处理器，NVMe SSD，本地 NTFS，Rust 1.96.1。每个文件 128 B。首次扫描紧随造样，未强制清空系统缓存，只代表本轮首扫。峰值工作集由基准程序从包装器进程采样，作业内子进程峰值提交内存另计。

| 场景 | 墙钟 ms | 固定观察 ms | 扣固定观察后 ms | 包装器峰值工作集 MiB |
| --- | ---: | ---: | ---: | ---: |
| 首扫 | 284.63 | 0 | 284.63 | 8.07 |
| 热扫 1 | 280.75 | 0 | 280.75 | 7.11 |
| 热扫 2 | 279.52 | 0 | 279.52 | 7.11 |
| 空任务 1 | 2056.81 | 2000 | 56.81 | 4.83 |
| 空任务 2 | 2038.19 | 2000 | 38.19 | 4.84 |
| 空任务 3 | 2061.90 | 2000 | 61.90 | 5.13 |
| 空任务 4 | 2036.74 | 2000 | 36.74 | 4.80 |
| 空任务 5 | 2037.78 | 2000 | 37.78 | 4.90 |

扣固定观察后仍含进程启动、空命令执行、文件计量和报告写入。单机短测不构成性能保证。

## 离线复跑

预备已缓存依赖、MSVC 工具链、可写的普通本地 NTFS 工作区和已构建的 `target` 目录。使用新的 PowerShell 会话，在仓库根执行。下面的临时变量只在该会话有效。运行后关闭该会话，按需人工检查本轮随机目录。若工作区本身位于 `src`、`outputs` 或 `node_modules` 等规则目录中，祖先分类可能影响合成结果。

```powershell
$ErrorActionPreference = 'Stop'
$target = Get-Item -LiteralPath .\target
if ($target.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'reparse point' }
$case = (New-Item -ItemType Directory -Path (Join-Path $target.FullName ([guid]::NewGuid().ToString()))).FullName
$env:TEMP = $env:TMP = $case
$env:CARGO_TARGET_DIR = $target.FullName
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_BUILD_JOBS = '2'
cargo build --locked --offline --release --bin taskfoot --examples
cargo test --locked --offline --test e2e_cli -- --test-threads=2
cargo test --locked --offline --release --test e2e_cli -- --test-threads=2
cargo test --locked --offline --lib assignment_failure
cargo test --locked --offline --bin taskfoot job_failure
cargo test --locked --offline --test disk_scan a08_ -- --nocapture
cargo test --locked --offline --test disk_scan listing_spans
cargo fmt --all -- --check
cargo clippy --locked --offline --test e2e_cli -- -D warnings
```

实测 debug、release 各 9 项 CLI 测试通过，分别 0 失败、0 忽略。定向模块测试 5 项通过、0 失败、0 忽略。格式和本测试目标的 Clippy 均通过。未将其他被过滤掉的用例计入通过数。集成全套检查由协调者复跑。

接着复跑 A12 和 A11。测量程序和演示各自清理自己的样本，无需管理员、网络服务、模型、Docker、业务仓库或 Node。

```powershell
$bin = Join-Path $target.FullName 'release'
$demo = (New-Item -ItemType Directory -Path (Join-Path $case 'demo')).FullName
Copy-Item -LiteralPath "$bin\taskfoot.exe","$bin\examples\demo.exe" -Destination $demo
$env:LOCALAPPDATA = $case
Push-Location -LiteralPath $demo
try {
    .\taskfoot.exe --help
    .\demo.exe
} finally { Pop-Location }
Push-Location -LiteralPath $case
try { & "$bin\examples\bench.exe" } finally { Pop-Location }
```

### 可选 Node 示例

仍在同一隔离会话下执行。脚本只使用 Node 内置模块。公开命令按 README 运行，随后把输出的 UUID 传给 `show` 和 `verify`。本例会保留该轮合成报告和 73 MiB 逻辑内容，位于 `$case` 下。不得用真实临时目录代替。

```powershell
$env:TASKFOOT_RUN_ID = $null
node.exe .\examples\review.cjs  # 预期返回 2，不写入
& "$bin\taskfoot.exe" run --label review-75 -- node.exe .\examples\review.cjs
```

Node v24.16.0 实测缺少 ID、随机 ID 加不匹配的 TEMP、复用已完成的目录均返回 2。正常运行留存 73 MiB、复核 72 MiB，2 秒快照有 1 个 `node.exe`，子进程设置 8 秒定时器并自行退出。随后复测减少量为 0，仍保留原快照警告。脚本校验专用目录、登记和空目录状态，并以独占新建方式写入。它无法认证恶意伪造的整套环境和历史，也不提供沙箱。

## 复现的边界

在夹具中放置 `node_modules/pkg/PG/PG_VERSION` 和 `node_modules/pkg/PG/base/nested.zip`。以 `PG` 为根时整树受保护。只选 `PG/base` 时，标志在授权范围外，归档会按祖先 `node_modules` 归入依赖。这与[已声明的扫描边界](design.md)一致。要验证这类保护，应选包含标志的目录。复核量不能用作删除依据。标签、相对文件名、可读进程名仍可能出现在输出中，分享报告前需人工脱敏。

## 后续本地回归

参见 [v0.324 实测与复现步骤](v0.324.md)。后续结果由实现者在本机验证，未计入上面的 v0.1 独立验收。
