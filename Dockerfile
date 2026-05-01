# 构建阶段
FROM oven/bun:1 AS builder

WORKDIR /app

# 复制所有 package 文件
COPY backend/package.json backend/bun.lock ./backend/
COPY client/package.json client/bun.lock ./client/

# 安装所有依赖
RUN cd backend && bun install --frozen-lockfile && cd ..
RUN cd client && bun install --frozen-lockfile && cd ..

# 复制源码
COPY backend/ ./backend/
COPY client/ ./client/

# 构建前端和后端
RUN bun build ./backend/index.ts ./backend/templates/index.ts  ./backend/subAgent.ts \
    --splitting \
    --outdir ./backend/bin \
    --target bun \
    --loader ".md:text"
RUN cd client && bun run build && cd ..

# 生产阶段
FROM oven/bun:1-slim

WORKDIR /app

# 从构建阶段复制必要的文件
COPY --from=builder /app/backend/bin ./
COPY --from=builder /app/client/dist ./dist

# 初始化
RUN bun index.js onboard

EXPOSE 3000

CMD ["bun", "index.js", "dingding" , "--client-id" , "dinglpi9ublzrr92mzcz","--client-secret","M50VbTa568BPzlLH9at2j2UPcSQn0UC8DQi_Kz27abRcEVd1Pm-BG6zNj89t7t8N"]