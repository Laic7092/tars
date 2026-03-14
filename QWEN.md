# Tars - AI 代理项目

## 项目概述

Tars 是一个基于 Ollama 的 AI 代理系统，支持 CLI 和 Web 两种交互方式。项目采用前后端分离架构，后端使用 Bun + TypeScript，前端使用 React + TypeScript + Vite + Ant Design。

### 核心功能

- **AI 对话代理**：通过 Ollama 提供本地大模型支持
- **工具系统**：内置文件系统、Shell 命令、Web 工具
- **会话管理**：支持多会话持久化存储
- **双通道交互**：CLI 命令行和 Web UI 两种方式
- **事件总线**：基于 Bus 的发布订阅模式进行模块通信

### 技术栈

| 模块 | 技术 |
|------|------|
| 后端运行时 | Bun |
| 后端语言 | TypeScript (ESNext) |
| AI 提供商 | Ollama |
| 前端框架 | React 19 |
| UI 组件库 | Ant Design 6.x |
| 构建工具 | Vite 8 |
| 容器化 | Docker (多阶段构建) |

### 目录结构

```
brk/
├── backend/           # 后端服务
│   ├── index.ts       # 入口文件（CLI 命令：onboard/gateway/agent）
│   ├── loop.ts        # AI 代理循环
│   ├── provider.ts    # Ollama 提供商
│   ├── context.ts     # 上下文构建器
│   ├── session.ts     # 会话管理
│   ├── config.ts      # 配置加载
│   ├── bus.ts         # 事件总线
│   ├── channel.ts     # 通信通道（CLI/Web）
│   ├── tools/         # 工具系统
│   │   ├── registry.ts # 工具注册表
│   │   ├── fs.ts      # 文件系统工具
│   │   ├── shell.ts   # Shell 命令工具
│   │   └── web.ts     # Web 工具
│   └── service/       # Web 服务
├── client/            # 前端应用
│   ├── src/           # React 源码
│   ├── public/        # 静态资源
│   └── dist/          # 构建输出
├── Dockerfile         # 多阶段 Docker 构建
├── dev.sh             # 开发启动脚本
└── docker.sh          # Docker 构建/运行脚本
```

## 构建和运行

### 开发环境

```bash
# 启动开发环境（前端热重载 + 后端服务）
./dev.sh

# 或手动启动
cd client && bun run dev        # 前端开发服务器
bun backend/index.ts onboard    # 初始化配置
bun backend/index.ts gateway    # 启动 Web 服务
```

### CLI 模式

```bash
# 初始化配置
bun backend/index.ts onboard

# 启动交互式 CLI 对话
bun backend/index.ts agent
```

### Docker 部署

```bash
# 构建并运行 Docker 镜像
./docker.sh

# 或手动执行
docker build -t tars .
docker run -p 3000:3000 tars
```

### 关键命令

| 命令 | 说明 |
|------|------|
| `bun backend/index.ts onboard` | 执行一次性初始化配置 |
| `bun backend/index.ts gateway` | 启动 Web 服务（端口 3000） |
| `bun backend/index.ts agent` | 启动 CLI 交互式对话 |
| `cd client && bun run dev` | 前端开发服务器 |
| `cd client && bun run build` | 前端生产构建 |

## 开发规范

### 代码风格

- **TypeScript**：严格模式 (`strict: true`)，使用 ESNext 特性
- **模块系统**：ESM (`"type": "module"`)，bundler 模式
- **命名约定**：PascalCase 用于类/接口，camelCase 用于函数/变量

### 架构模式

- **事件驱动**：使用 `Bus` 进行模块间通信（`InMsg`/`OutMsg` 事件）
- **工具注册表**：通过 `ToolRegistry` 统一管理工具定义和处理函数
- **会话持久化**：使用 JSON 文件存储会话历史（`~/.tars/sessions/`）

### 配置路径

所有配置和会话数据存储在 `~/.tars/` 目录下：

```
~/.tars/
├── config.json        # 配置文件
├── sessions/          # 会话历史
└── workspace/         # 工作空间（含 memory）
```

### 测试实践

- 后端使用 Bun 内置测试（待完善）
- 前端使用 ESLint 进行代码检查
- Lint 命令：`cd client && bun run lint`

## 核心流程

1. **初始化**：`onboard` 命令创建配置和工作空间模板
2. **消息处理**：用户输入 → Channel → Bus → AgentLoop → Provider → 工具调用 → 响应
3. **工具执行**：AI 决定调用工具 → ToolRegistry.execute → 执行结果返回给 AI
4. **会话保存**：每次对话后自动保存到 JSON 文件
