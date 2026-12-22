#!/usr/bin/env bash
set -euo pipefail

ssh_host="${1:-wxflow-windows}"
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
project_root="$(cd "$script_dir/../.." && pwd)"

ssh "$ssh_host" 'powershell.exe -NoLogo -NoProfile -Command "New-Item -ItemType Directory -Force D:\wxflow | Out-Null; New-Item -ItemType Directory -Force D:\wxflow-target | Out-Null"'

COPYFILE_DISABLE=1 tar \
    --exclude='./.git' \
    --exclude='./.taste-skill' \
    --exclude='./dist' \
    --exclude='./node_modules' \
    --exclude='./target' \
    --exclude='./tsconfig.tsbuildinfo' \
    -czf - \
    -C "$project_root" . |
    ssh "$ssh_host" 'tar.exe -xzf - -C D:\wxflow'

ssh "$ssh_host" 'powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File D:\wxflow\scripts\windows\build.ps1'
