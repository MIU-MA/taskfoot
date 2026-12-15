# T1 · 本机合成夹具

在 Windows 11 x64、普通用户、本地 NTFS 上运行以下命令。测试程序只在本工作树的 `target/<UUID>/` 下建数据，逐个解除自己建的文件和目录。junction 的目标是同一个 UUID 下、扫描根以外的兄弟目录。测试结束时只移除 junction 本身。测试的权限拒绝仅应用于新建的合成文件。

```powershell
cargo test --locked --offline -j 2 --test disk_scan -- --nocapture
cargo test --locked --offline -j 2 --test manual_scan
cargo test --locked --offline -j 2 --lib disk
```

## 可复核的计量

| 测试 | 合成输入 | 观测值 |
| --- | --- | --- |
| A01 | 中文与空格路径，8 MiB 依赖、64 MiB ZIP、1 MiB 其他 | 总计 76,546,048 B，复核 75,497,472 B，其他 1,048,576 B |
| A02 | 同树两条路径共享 8 MiB，另有 3 B 与树外共享，嵌套依赖 5 MiB，依赖内 TGZ 64 MiB | 总计 80,740,355 B，共享保护 8,388,611 B，最外层依赖 72,351,744 B，归档复核 0 B |
| A03 | 项目标志、源码、输出、凭据、数据库、卷与虚拟磁盘，包内源码 7 B | 仅包内源码 7 B 进入复核，保护样本内容和修改时间保持不变 |
| A03 | 树内文件 9 B，树外归档 64 MiB，junction 指向树外 | 仅 9 B，跳过 1 项并报 `reparse_skipped`，直接指定 junction 或其下层作根均被拒绝 |
| A08 | 可读 7 B，拒绝同步打开和读取属性 123 B | 仅 7 B，跳过 1 项并报 `permission_denied` |
| A08 | 301 个 1 B 依赖文件，预算 201 项，含目录自身 | 观测 200 B，因同级清单被截断而保护，复核 0 B |
| 数据读取受限 | 独占打开 4,321 B 文件，第二次数据读取打开失败 | 元数据可用，扫描完整，计量 4,321 B |

## 警告与保护

- `project_detected` 只提示项目存在，不会独自使计量不完整。不得把整个上级目录当作清理对象。
- `cloud_skipped`、`reparse_skipped`、`invalid_name`、`permission_denied`、`sharing_violation`、`identity_unavailable`、`identity_changed` 表示遇到占位、重解析、不安全名称、拒绝访问、共享冲突、身份不可用或变化。
- `scan_limit` 附加 `entry_limit`、`time_limit` 或 `depth_limit`。同级条目枚举时占用预算，已保留的文件仍可计量。深度上限为 256 层，避免过多同时打开的目录句柄。跳过数仅表示已知跳过项，未遍历的后代无从计数。
- 保护原因包括 `shared_file`、`git`、`environment`、`source`、`outputs`、`database`、`virtual_disk`、`docker_data`、`postgres_data`、`incomplete_tree`。保护按目录与原因汇总。v0.2 对同一共享文件只计一次，归入已观察父路径中字典序最小的一处，跨目录的相关复核行均会提示共享。目录名为 `.` 时指扫描根本身。

## 适用范围与误判

- 规则依赖目录名、文件名和元数据。普通目录恰好叫 `src`、`outputs` 或 `volumes` 会被保守保护，路径祖先也会影响判定。自定义交付目录、改名数据库以及只在授权根外存在的 PostgreSQL 标志可能无法识别。大归档可能含唯一成果。
- 不读文件数据，不比较内容，按文件默认数据流逻辑长度计量。硬链接保护与内容重复无关。云文件只对离线及召回属性做合成规则测试，未连接实际云服务。
- 仅接受直接映射到本机磁盘卷的路径，保守拒绝 SUBST、带 `..` 的路径、设备和网络名称、重解析祖先以及无法安全展示的名称。目录身份和卷号不进入扫描导出。
- 目录枚举和按句柄取属性之间会校验身份，结束时检查目录变化。并发写入仍可能发生在观测点之外。扫描不是原子快照，同步系统调用耗时也可能跨过预算截止点。
