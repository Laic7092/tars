rm -rf ~/.tars
cd client && bun run dev &
bun backend/index.ts onboard
bun backend/index.ts gateway