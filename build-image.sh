#!/usr/bin/env bash
set -euo pipefail

# 构建网站管理镜像；Nginx 使用官方镜像，.vsp 安装包由 veydeck-suites 仓库维护。
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ $# -ne 0 ]]; then
    echo "用法：$0（版本由根目录 Cargo.toml 决定）" >&2
    exit 1
fi
VERSION="$("$REPO_ROOT/set-version.sh" --print)"
IMAGE_REPOSITORY="${IMAGE_REPOSITORY:-veydeck/website-manager}"
IMAGE_NAME="$IMAGE_REPOSITORY:$VERSION"
BUILD_ARGS=()
if [[ -n "${CARGO_REGISTRY_MIRROR:-}" ]]; then
    BUILD_ARGS+=(--build-arg "CARGO_REGISTRY_MIRROR=$CARGO_REGISTRY_MIRROR")
fi

# Dockerfile 完成前端及 Rust 的多阶段构建，宿主机使用 Python 读取版本。
echo "构建镜像：$IMAGE_NAME"
docker build "${BUILD_ARGS[@]}" --file "$REPO_ROOT/Dockerfile" --tag "$IMAGE_NAME" "$REPO_ROOT"
echo "镜像构建完成：$IMAGE_NAME"
