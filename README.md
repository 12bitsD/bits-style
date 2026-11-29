# Bits’s Coding Style

[![CI](https://github.com/12bitsD/bits-style/actions/workflows/ci.yml/badge.svg)](https://github.com/12bitsD/bits-style/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Bits 是一套编码规范，外加一个用 Rust 写的命令行扫描器 `bits`。目标是让人和 AI Agent 写出简单、好读、好改的代码，并且能用工具低成本地检查出来。

## 为什么做这个

AI 生成代码很快，但默认容易多写：服务端明明会报错，本地还要再写一遍参数校验；一个简单的命令分发，也要拆出好几个转发函数和上下文对象。代码生成得越多，后面读代码、改代码的人负担越重。

官方 formatter 和编译器能管好格式和语法，但管不了多余的逻辑。如果只拿“函数不超过 48 行”卡 CI，Agent 就会靠拆碎函数、写豁免注释来过关，代码反而更难读。

Bits 把检查分成两部分：
- 能客观判断的结构与设计力学问题，由 `bits` 扫描器直接检查，比如嵌套太深、在 `assert` 里赋值、`nonlocal` 跨闭包改状态、宽异常静默吞错、透传胶水/数据团块/多出参容器，以及声明了纯函数或纯分层却调用 IO。
- 需要结合上下文判断的语义品味问题，比如这层校验是不是多余、单函数是不是混了多个故障域，交给配套的 [Agent Skill](skills/bits-style/SKILL.md) 按清单复核，不靠正则硬猜。

规范默认只约束代码本身，不强推特定设计模式或评审流程；需要约束模块边界时，可在 `bits.toml` 中按需声明 `[[layers]]` 分层与纯度契约。

## 快速上手

安装需要本机有 [Rust 工具链（Cargo）](https://rustup.rs/)，被扫描的项目不限语言。只阅读规范或使用 Skill 时，不需要安装扫描器。

```bash
cargo install --git https://github.com/12bitsD/bits-style --tag v0.7.1 --locked
```

常用命令：

```bash
bits style check src                 # 检查目录，有硬错误时返回 1
bits style check --diff              # 只检查本次改动（默认对比 HEAD）
bits style check src --format compact --violations-only  # Agent/CI 精简阻断视图
bits style report src --json         # 输出完整 JSON 报告（含警告）
bits style report --diff --format markdown               # PR 审查摘要（含 prove/allow 清单）
bits style baseline --prune bits-baseline.json .         # 清理过期基线条目
bits style fix src                   # 只修缩进、行尾空白和末尾换行
```

举个例子，下面这段代码有两个问题：三个分支开头都在重复调用 `harness.check()`；`assert` 里混入了赋值（Python 加 `-O` 运行时断言会被删掉，程序行为就变了）。

```python
async def run_command(harness, args):
    if args.cmd == "tools":
        await harness.check()
        return await harness.tools.list()
    elif args.cmd == "skills":
        await harness.check()
        return harness.skills.list()
    else:
        await harness.check()
        return None

def check_count(items):
    assert (count := len(items)) > 0
    return count
```

运行 `bits style check cli.py`，输出节选（硬错误自动置底聚合，提示按规则去重）：

```text
cli.py:2:5: BCS016: mutually exclusive branches repeat the same leading call ... severity=warning

Violations (blocking):
cli.py:13:5: BCS006: assertion condition must not contain explicit side effects ... severity=violation
hint: prefer refactoring; if unavoidable, register bits:prove(BCS016[, test=name]): ...
Result: FAIL
```

## 查什么，不查什么

**1. 官方工具能查的，Bits 不重复查**
- 格式与空白：交给 rustfmt、gofmt、Prettier、ClangFormat。
- 未使用变量、未使用导入、类型错误：交给编译器、Ruff、Mypy、TSC、go vet。
- Rust 的 `unwrap`、`expect`、`panic`：交给 Clippy 按项目需要开启。

**2. `bits` 扫描器查客观结构与设计力学**
- **硬错误**（返回 1，不能写 `bits:prove` 豁免）：超 80 列行宽（自动豁免多行字符串/模板/docstring、单条自身超过 64 列的长文案与 URL；行尾短字符串跨列不豁免）、控制流嵌套超过 3 层、圈复杂度超过 10（均附带 `hotspots` 热点行号）、嵌套三元（含括号包裹）、双重否定、空 `catch` 或宽异常（`except Exception:` 等）仅写裸 `return`/`continue`/`break`、`assert` 条件里带 `:=`/`=`/`++`、可变容器/调用链式赋值、可变全局变量、Python `nonlocal` 跨闭包改状态、给参数重新赋值、模块依赖环，以及 `bits:spec(pure)` / `[[layers]]` 纯层触 IO 或跨层禁导。
- **警告与设计力学**（不影响退出码，附带可执行重构处方 `prescription`）：
  - **规模与卫生**：函数超过 48 行或局部变量超过 10 个、非测试文件净代码超过 300 行、参数超过 4 个（Python 自动剔除 `self`/`cls`/裸 `*` 并区分 keyword-only / DI 构造器）、纯标量链式赋值、非入口读环境变量（自动放行 `main`/`run_cli`/`__main__` 及 `env` 注入回退）、未使用的私有函数/常量、命名不规范、可折叠双层 `if`、相邻同体分支、穷尽分支头部重复调用、Go `context.Context` 顺序/存 struct。
  - **设计力学**：多出参可变容器函数、跨函数数据团块（Data Clump）、透传胶水（Tramp Data）、相邻同基础类型位置参数、重复字符串 `if/elif` 分发、单调用瘦包装（Thin Wrapper）。
  - **类设计与封装边界（`BCS018`）**：Python 类级可变容器被实例方法共享修改为**硬错误**；Getter/Setter 贫血类（鼓励改用 `@dataclass(frozen=True)` / `interface` 或领域方法）、不碰 `self`/`this` 的假 OO 方法、构造器副作用/两阶段 `init()`、外部函数改写参数对象 ≥3 个字段（Feature Envy，Tell, Don't Ask；含 `_` 私有字段防改名绕过，模块自有 `ctx` 状态容器不在 L1 刷屏）、≥4 跳属性钻取、非异常超深继承均为带处方的 warning。9 库 10,658 函数基准实测 **0 违规、仅 1 条真实 Feature Envy**。
  - **常量与默认配置单一事实源（`BCS019`）**：扫出散落在多个函数里的重复领域字面量（环境变量名、状态/错误码、受保护路径、URL、CLI flag、协议事件）与重复默认配置（`timeout=30.0`、自定义端口、`0o600`、字节/时长上限、WS `4000..=4999`），并在**同语言**内跨文件聚合内联读取的环境变量名，提示提取为命名常量集中管理；自动豁免 `row["todo_id"]` / `todo_id` / `created_at` 等 Schema 字段名、HTTP `100..=599` 状态码、CSS 选择器、纯扩展名和 `60 * 60` 等算法结构数，避免诱导 `FIELD_TODO_ID` 式过度抽象。
- 同时计算 Sonar 的**认知复杂度**：嵌套越深扣分越多，扁平的 `switch/match` 扣分少。在 9 个开源库、10,658 个函数上实测，超过 15 分的函数占 1.67%，目前作为带热点的参考警告。

**3. 设计判断交给 Agent Skill 或人复核**
只看本次改动的函数/类和扫描器报了警告的地方，问五个问题：
- **层级**：函数是不是一会儿在做流程编排，一会儿又在手拼底层字段？
- **控制流**：能不能用查表、提前返回或直接绑定处理函数，代替一长串 `if/else`？
- **信息**：是不是在替下游重复做校验，或者解析了根本没人用的字段？
- **对称性**：同样的事有没有两种写法？`assert` 是不是只用来检查内部不变量，而不是拦截外部输入？
- **类角色与内聚**：这个类型到底是不可变**值对象**（按字段定义），还是守护状态与不变量的**行为类**？有没有把状态塞给一堆外部函数随意改写的“拆散了的类”或空壳 `*Manager`？

完整规则见 [STYLE.md](STYLE.md)，各语言支持范围见[支持矩阵](docs/language-support.md)。

## 冲突时的取舍顺序

> **正确 > 清晰 > 可修改 > 一致 > 简短**

| 优先级 | 原则 | 发生冲突时怎么做 |
|---|---|---|
| 1. 正确 | 行为符合契约，错误路径、资源释放和并发边界明确 | 宁可多写显式处理，也不吞错、伪造成功或依赖隐式假设 |
| 2. 清晰 | 不调试就能读懂主流程、输入输出和副作用 | 不用 one-liner、双重否定或花哨技巧省行数 |
| 3. 可修改 | 状态、依赖和所有权显式，局部修改不牵动全局 | 不用可变全局和隐式上下文，不为假想需求提前抽象 |
| 4. 一致 | 遵循语言生态惯例和项目统一约定 | 格式交给 formatter，外部 API/FFI/框架要求的命名不强行改 |
| 5. 简短 | 删掉没用的状态、分支、依赖和包装层 | 排在最后，不靠拆散内聚逻辑或删必要注释凑行数 |

## 豁免与举证

豁免只认行级注释，作用于当前行或下一行，不支持按文件或目录统一关闭。

```python
# bits:allow(BCS010): FFI 要求保留原始符号名
# bits:prove(BCS003, test=test_step_atomicity): 持锁期间完成状态迁移；拆成两个函数会提前释放锁
```

- `bits:allow(RULE): 理由`：只用于外部硬约束，比如 FFI 符号名、公开 JSON 字段。
- `bits:prove(RULE[, test=测试名]): 最简理由；具体风险`：只用于警告。为了防止 Agent 写套话过关，每次 diff 最多新增 1 条；填了 `test=` 必须能对上真实的测试函数；写代码的 Agent 不能自己审自己，必须由另一个 Critic Agent 或人确认。
- 代码改完后，如果注释下面已经没有对应问题，`bits` 会报错要求删掉注释，避免留下过期说明。
- 旧版的 `bits:explain` 在全量扫描时仍兼容，但在 `--diff` 中新增会直接报错。

## 在老项目里渐进启用

接入 Bits 不需要一次性重构整个仓库：

```bash
bits style check --diff --commit HEAD~3 --format compact
bits style report . --output bits-baseline.json
bits style check . --baseline bits-baseline.json
bits style baseline --prune bits-baseline.json .
```

- `--diff` 只报告新增或修改行相关的问题，同时会按需读取关联的未改动文件来检查依赖环。
- `--baseline` 隐藏已有的存量问题，并统计已修复或文件已删除的过期条目（`stale_baseline_entries`）；新文件和新增问题仍会被拦下。用 `bits style baseline --prune` 可一键清理死条目，保持债务清单收敛。
- `--diff` 模式下，如果一个老函数的嵌套或复杂度比改动前下降了，即使仍然超标也会降级为警告（标记为 `improving`）；新函数和越改越复杂的函数仍按硬错误处理。
- 一键初始化（自动生成 `bits.toml`、`AGENTS.md`、CI workflow 和初始 `bits-baseline.json`，不覆盖已有文件）：
  ```bash
  ./skills/bits-style/scripts/bootstrap.sh /path/to/your-project origin/main
  ```

## 扫描与配置

当前支持：C、C++、Python、JavaScript、TypeScript、TSX、Rust（部分规则）、Go（部分规则）。目录扫描和 `--diff` 遇到尚未支持的源码文件（如 `.java`、`.kt`、`.sh`）会默认静默跳过并如实记录在报告的 `unsupported` 字段中（不阻断多语言仓库）；传 `--strict-unsupported` 或命令行直接点名单个未支持文件时，`check` 返回 2。

扫描默认遵循 `.gitignore`，跳过 `.git`、依赖目录、构建目录和常见生成文件。扫描只解析语法树，不执行项目代码，也不访问网络。

```bash
bits style check . --all                     # 全量扫描
bits style check . --changed                 # 扫描工作区改动的文件（按整文件检查）
bits style check . --staged                  # 扫描已暂存的文件（按整文件检查）
bits style check . --format compact          # Agent/CI 精简单行输出（violation 置底聚合）
bits style report src --format sarif         # 支持 text / compact / json / jsonl / sarif / markdown
bits style report src --jobs 8 --include-passed
```

配置文件 `bits.toml`（用 `--config bits.toml` 指定）：

```toml
min_version = "0.7.1"                         # 防止本地与 CI 扫描器版本静默漂移
exclude = ["**/generated/**", "vendor/**"]
io_sources = ["Client.request", "db.query"]  # 补充项目自己的 IO 调用，供 bits:spec(pure) 检查

# 可选：声明架构分层与纯层契约（跨层禁导或纯层触 IO 报 BCS017 硬错误）
[[layers]]
name = "domain"
paths = ["src/*/domain/**"]
pure = true
forbid_imports = ["infra", "ui", "httpx"]

[[layers]]
name = "infra"
paths = ["src/*/infra/**"]
forbid_imports = ["ui"]
```

| 退出码 | 含义 |
|---|---|
| `0` | 无硬错误；或 `report` / `baseline --prune` 成功完成 |
| `1` | 存在硬错误（`severity = violation`） |
| `2` | 参数、配置（含 `min_version` 不满足）、读取或解析错误，或显式点名/`--strict-unsupported` 遇到未支持的源码文件 |

性能与自动修复：
- 默认按 CPU 核数并行（上限 8），输出顺序固定，串行与并行结果一致。详见 [PERFORMANCE.md](docs/PERFORMANCE.md)。
- `bits style fix` 只处理缩进、行尾空白和文件末尾换行，不改字符串内容，也不会重命名、删代码、拆函数或改控制流。重复执行不会产生新改动。

## 规则是怎么定出来的

规则只从实际代码评审遇到的问题里提炼。一条新规则进入扫描器前，先在 `corpus/bad/` 的真实反面案例上验证（修改前命中、修改后消除），再用 `bits bench` 在 9 个锁定 commit 的开源库上检查误报：

- Python：`click`、`httpx`、`rich`
- Rust：`serde`、`ripgrep`、`tokio`
- Go：`cobra`、`zap`、`go-tools`

硬错误要求零误报；新复杂度指标先看全量分布再定阈值。误报压不下来的规则会收窄条件、降为警告或删掉，不让用户靠打豁免消化。实测数据见 [benchmarks/BASELINE.md](benchmarks/BASELINE.md)。

## 文档与开发

- [STYLE.md](STYLE.md)：编码规范与评审清单（Style V0.4）
- [PROTOCOL.md](PROTOCOL.md)：扫描输出与豁免协议（Protocol V0.4，当前扫描器 v0.7.1）
- [docs/agent-integration.md](docs/agent-integration.md)：在项目与 CI 中接入 Agent Skill
- [docs/language-support.md](docs/language-support.md)：逐语言、逐规则支持矩阵
- [docs/profiles.md](docs/profiles.md)、[profiles/go.md](profiles/go.md)、[docs/rust-support.md](docs/rust-support.md)：各语言配置与边界
- [schemas/report.schema.json](schemas/report.schema.json)：JSON 报告 Schema

本地构建与验证（当前共 156 个测试）：

```bash
cargo build --release
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
./target/release/bits style check src --config bits.toml --format compact
```

## License

[MIT](LICENSE)，版权主体为 Bits contributors。
