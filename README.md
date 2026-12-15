# wh

ROS Hub 的 Rust 命令行客户端。下载指定版本的 Wasm ROS 应用，检查主模块和预加载库，调用本地 WROS 工具链验证签名，在用户确认后运行一次，并向 Hub 发送带签名的执行回执。

当前版本面向 Linux。发布包包含 `wh` 和本文档。部署还需要本机已配置的 `wros-deployer`、`uwvm2-ros`、`wasm-cosign`、相应策略和 Hub 注册目标。

## 安装

从 [GitHub Releases](https://github.com/UlteSoft/wh/releases) 下载 Linux x86-64 压缩包和同版 `SHA256SUMS`，在下载目录运行以下命令。

```sh
sha256sum -c SHA256SUMS
tar -xzf wh-v0.3.0-linux-x86_64.tar.gz
./wh-v0.3.0-linux-x86_64/wh --version
install -Dm755 wh-v0.3.0-linux-x86_64/wh "$HOME/.local/bin/wh"
```

也可从仓库根目录构建。使用支持 Rust 2024 的工具链，开发环境为 Rust 1.98。

```sh
cargo test --locked
cargo build --release --locked
./target/release/wh --help
```

## 查看已下载的包

```sh
wh inspect release.tar
```

该命令离线读取 ROS Hub v1 tar 中的清单、各模块 SHA-256 和 Wasm 导入名，不运行模块。签名和目标策略由 `plan` 校验。

## 配置部署目标

1. 在目标机的私有目录中生成 Ed25519 密钥。已有密钥文件不会被覆盖。

   ```sh
   umask 077
   mkdir -p "$HOME/.config/wh" "$HOME/.local/state/wh"
   cd "$HOME/.config/wh"
   wh keygen target.pem > target-public.pem
   ```

2. 在 ROS Hub 的消费项目中，用公钥、目标 ID 和策略摘要注册并启用目标。保留私钥在本机。下载需要该项目的短期服务账号令牌，操作范围为 `artifacts.package.manifest`、`artifacts.package.range`、`artifacts.package.handoff` 和 `artifacts.package.deployment`。将纯令牌放在 `tokenFile`，不要加 `Bearer` 前缀。
3. 仅使用自己信任的工具和策略，按下方结构写入 `target.json`。替换所有示例路径、UUID、域名和摘要。摘要为 64 位小写十六进制，只有 `policyDigest` 带 `sha256:` 前缀。若使用内部 CA，将 `caFile` 设为该 CA 的 PEM 绝对路径。
4. 配置、令牌、私钥的权限设为 `0600`，已有的状态目录设为 `0700`。工具文件不能允许组或其他人写入。保护配置及其父目录，配置指定了本机执行的程序。

```json
{
  "version": 1,
  "hub": "https://hub.example.org",
  "region": "CN",
  "workspaceId": "<消费工作空间 UUID>",
  "projectId": "<消费项目 UUID>",
  "targetId": "local/guest",
  "caFile": null,
  "tokenFile": "/home/user/.config/wh/hub.token",
  "keyFile": "/home/user/.config/wh/target.pem",
  "stateDir": "/home/user/.local/state/wh",
  "policyRoot": "/opt/wros/policies",
  "policyDigest": "sha256:<policy 的 SHA-256>",
  "checksSha256": "<checks.policy 的 SHA-256>",
  "vmSha256": "<vm.policy 的 SHA-256>",
  "deployer": { "path": "/opt/wros/bin/wros-deployer", "sha256": "<部署器摘要>" },
  "runtime": { "path": "/opt/wros/bin/uwvm2-ros", "sha256": "<运行时摘要>" },
  "cosign": { "path": "/opt/wros/bin/wasm-cosign", "sha256": "<验签工具摘要>" }
}
```

## 下载、验证、运行

用实际的资源 UUID 和发布版本 UUID 设置 `RESOURCE_ID` 和 `RELEASE_ID`。输出目录必须尚不存在。

```sh
wh pull target.json "$RESOURCE_ID" "$RELEASE_ID" -o ./run-1
wh plan target.json ./run-1/handoff.json ./run-1/release.tar
wh deploy target.json ./run-1/handoff.json ./run-1/release.tar
```

- `pull` 通过 HTTPS 请求指定公开版本，校验分段响应、完整包与清单，向 Hub 申请有时限的目标交接单。
- `plan` 对照交接单检查目标、版本、模块顺序和摘要，按实际导入关系生成部署 XML，调用部署器验证签名。核对目标、模块和 `Deployment SHA256`。
- `deploy` 再次验证，并要求在终端输入确认的 XML 摘要。自动化时可传 `--approve <已审核的部署摘要>`，勿直接把未经审核的输出传给它。省略本地 tar 路径会重新下载同一版本。
- 每张交接单只允许一次部署尝试。请保留 `stateDir`，其中按尝试 UUID 保存交接单、签名回执及部署器生成的 `audit.json`。成功时可检查 `PASS`、运行时摘要、VM 退出码及库数量。

如果网络中断，使用 `wh sync target.json "$ATTEMPT_ID"` 按顺序重发已保存的签名回执。它不会启动 VM，也不会补造缺失的回执。若运行结果未知，先核查本地审计和目标状态。确需再次执行时，用新的输出目录重新 `pull` 并审核。

## 从外部来源拉取模型等内容

若发布者提供了可信的来源锁文件，可将独立的 HTTPS 文件拼回已发布 tar 中的指定位置。其余区间仍由 Hub 提供。

```sh
wh pull target.json "$RESOURCE_ID" "$RELEASE_ID" -o ./run-2 --sources sources.json
wh plan target.json ./run-2/handoff.json ./run-2/release.tar
wh deploy target.json ./run-2/handoff.json --sources sources.json
```

`sources.json` 的结构如下。偏移量从未压缩 tar 的第一个字节开始计算，随版本变化。以下数字仅作格式示例。

```json
{
  "version": 1,
  "bundleSha256": "<完整 tar 的 SHA-256>",
  "parts": [{
    "offset": 4194,
    "bytes": 3164,
    "sha256": "<外部文件的 SHA-256>",
    "url": "https://models.example.org/releases/v1/model.tflite"
  }]
}
```

仅使用经过审核的来源锁文件。最多 32 个按偏移递增、互不重叠的区间。每个 URL 应直接返回完整文件，客户端不跟随重定向，不向外部站点发送 Hub 令牌。所有外部内容和最终 tar 都必须匹配指定摘要。当前需要显式提供锁文件，不会从 README 或仓库链接推断依赖。

## 当前范围

- 面向公开的 Wasm ROS v1 发布包。支持一个主模块和最多七个预加载库，预加载库按依赖在前的顺序排列。每个模块上限 32 MiB，归档上限 257 MiB。
- 使用单个无宿主权限的 VM，内存上限 256 MiB、进程数上限 8。需要具有签名身份的模块。拒绝未解析的导入、循环依赖、闲置的库、非函数导入和需要额外开发隔离的交接单。
- 该客户端负责消费已发布的包。应用的编译、签署、发布和 Native ROS 的命令行安装由相应工具完成。
