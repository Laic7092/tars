#!/bin/bash

# Remove TARS config directory
rm -rf ~/.tars

# Onboard
bun backend/index.ts onboard

# Check if arguments are provided
if [ $# -eq 0 ]; then
    echo "No arguments provided. Running onboard..."
else
    case "$1" in
        cli)
            bun backend/index.ts cli --logs
            ;;
        web)
            cd client && bun run dev &
            bun backend/index.ts serve
            ;;
        dingding)
            bun backend/index.ts dingding \
                --client-id dinglpi9ublzrr92mzcz \
                --client-secret M50VbTa568BPzlLH9at2j2UPcSQn0UC8DQi_Kz27abRcEVd1Pm-BG6zNj89t7t8N
            ;;
        *)
            echo "Unknown argument: $1"
            ;;
    esac
fi