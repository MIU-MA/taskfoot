# TaskFoot v0.1 本地交付记录

2026-12-15 在 Windows 11 专业版 26200、普通用户、x86_64-pc-windows-msvc、Rust 1.96.1 上复测。机器使用 Ryzen 9 7940HX、32 个逻辑处理器和本地 NVMe SSD，测试卷为 NTFS。所有工作仅在本工具仓库与隔离的合成目录内完成。未推送或发布。

## 交付物

- 程序为 `target\release\taskfoot.exe`，726016 字节。SHA-256 为 `0612CC86810EC4F909034D18FF36212A03CA8A816467DD7C95DA953AD9894C53`。本地编译，未签名。已核对 x64 导入表，静态链接 C 运行库，未导入 VCRUNTIME140.dll。
- 本地压缩包 `target\TaskFoot-v0.1-windows-x64.zip` 含源代码、锁文件、说明、合成样例以及根目录下的 taskfoot.exe 和 demo.exe。解压后在普通可写目录执行 `.\demo.exe`。独立使用产品只需 taskfoot.exe。
- [独立验收](verification.md)、[实测清单](../fixtures/e2e/scan-a01.json)、[报告契约示例](../fixtures/contracts/report-v1.json)、[设计与限制](design.md)。

## 本地提交与分工

各行的测试数单独统计，包含重复运行，不相加。未改动依赖和冻结的数据接口。未缓存 clap，四条命令使用标准库的 OsString 解析，保留命令参数边界。

| 任务 | 起点 → 成果 | 实际路径和证据 | 交接 |
| --- | --- | --- | --- |
| T0 完成 | 9311d9c → 9ccfcbd3821469f9bd3a670181f5c1172f8bf194 | MVP-Orca.md、Cargo.toml、Cargo.lock、src、fixtures/contracts、.gitignore。check 通过，契约 3 通过 | T1、T2、T3 |
| T1 完成 | 9ccfcbd → 5315e1342d2070ca58720bcfc2cc4ad323d8afec | src/disk、tests/disk_scan.rs、fixtures/disk。磁盘 13 通过，含 ACL、junction、硬链接和阈值 | T4 |
| T2 完成 | 9ccfcbd → 9edc57cc7802c36a1304f330278ead2595b6f82c | src/runner、tests/runner_windows.rs、examples/taskfoot_probe.rs。进程 6 通过，含失败注入与子进程自退 | T4 |
| T3 完成 | 9ccfcbd → ad5964a，集成准备至 026e20b | src/main.rs、src/cli、src/report、src/store、tests/cli_*、.gitignore。先验证契约、显示和参数，依赖真实进程与扫描的历史测试随 T4 跑。另备 README、docs/design.md、examples/demo.rs 和 bench.rs | T4 |
| T4 完成 | 026e20b → c83d7e9 → 4f6ca98ba9349e1a268b3785e3a00a62d0ef0023 | 依次合入 T1 与 T2。30 通过。release 跑 run、show、verify、scan，根程序退出 7，73 MiB 中复核 72 MiB，未改变目录时差值为 0，Top 1 仍为全量摘要 | T5 |
| T5 完成 | 4f6ca98 → 874f2d8ee08a1274c40aa99b31c47165c4d36991 | tests/e2e_cli.rs、fixtures/e2e、examples/review.cjs、docs/verification.md。debug 和 release 各 9 通过，另有模块 5 通过。A01–A12 的验证层次见独立记录 | T6 |
| T6 完成 | 4f6ca98 → 297455e91ef502d406a971f58a26bc8ccafc155c | 合入 T5，更新 .cargo/config.toml、src/main.rs、src/report、进程测试夹具、tests 和 README。最终代码及检查结果见下文 | 本地交付 |

三个受监督的 Orca worker 分别使用独立的子 worktree。T5 依赖 T1、T2，并以集成提交为起点。已核对三份提交都在主分支历史中，三个工作区无未提交的受跟踪改动。三名 worker 已释放，平台确认会话已归档，进程均为 exited。保留分支、工作区和忽略的构建目录。T5 对手工样本的清理及逐文件重试遭自动审批拒绝，仅得到 `blocked by policy`，未继续删除。该子工作区的 target 中仍有合成文件。早期 T2 探针与样本也保留在其子工作区的 target 中。主分支测试已采用目录身份校验后回收本轮夹具。

## 最终复测

以下五条检查均通过。全目标测试 41 通过、0 失败、0 忽略。另运行 release 端到端测试 9 通过、0 失败、0 忽略。计数不含空测试目标。

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
.\target\release\taskfoot.exe --help
```

独立验收未发现发布阻断项。协调者另复现调用方读到编号就关闭 stderr 后包装器返回 101 的问题，已改成诊断写入失败时仍透传根退出码。回归确认根程序返回 3 时历史和进程结果都为 3。另将报告目标预先占用，确认报错含任务编号、原文件未覆盖、根退出码 0 保留。T5 使用的测试辅助接口已适配目录身份校验，保留全部验收断言。

只复制两个 exe 到空目录后，演示依次得到 73 MiB 留存、72 MiB 复核，两个同标签任务分别为 73 和 3 MiB，有一个进程在观察点仍存活。合成归档移出后目录减少 64 MiB，替换目录后差值为 null。演示结束只剩两个 exe。本轮可执行文件路径下的常驻实例为 0。

| 发布版基准 | 墙钟 ms | 扣除固定 2 秒后 ms | 包装器峰值工作集 MiB |
| --- | ---: | ---: | ---: |
| 1 万文件首扫 | 414.61 | 不适用 | 7.99 |
| 热扫 1 | 276.38 | 不适用 | 7.04 |
| 热扫 2 | 277.28 | 不适用 | 7.99 |
| 空任务 1 | 2074.95 | 74.95 | 4.86 |
| 空任务 2 | 2045.45 | 45.45 | 5.03 |
| 空任务 3 | 2035.66 | 35.66 | 4.74 |
| 空任务 4 | 2037.90 | 37.90 | 4.76 |
| 空任务 5 | 2041.67 | 41.67 | 4.81 |

首扫未强制清空系统缓存。独立验收和最后一轮测量来自同机的不同运行。A07 的关联失败在测试构建中注入。A08 的条目、时间预算和权限拒绝通过模块验证，公开命令触发深度截断并模拟中断记录。没有对真实云文件或真实数据库做实验。扫描根之外的 PG_VERSION 不可见。若恢复挂起线程的系统调用本身失败，包装器报错，不能保证操作系统中没有挂起进程，且不会重试或终止。两周真实工作流试用不在本轮范围内。
