#!/usr/bin/env bash
set -euo pipefail

echo "==> Installing Vulkan build dependencies for llama.cpp..."
sudo apt update
sudo apt install -y cmake glslc libvulkan-dev

BUILD_DIR="${HOME}/.cache/llama.cpp-build"
if [ ! -d "$BUILD_DIR/.git" ]; then
  git clone --depth 1 https://github.com/ggml-org/llama.cpp "$BUILD_DIR"
else
  git -C "$BUILD_DIR" pull --ff-only
fi

cmake -S "$BUILD_DIR" -B "$BUILD_DIR/build" \
  -DGGML_VULKAN=ON \
  -DCMAKE_BUILD_TYPE=Release
cmake --build "$BUILD_DIR/build" --target llama-server -j6

mkdir -p "$HOME/.local/bin"
cp "$BUILD_DIR/build/bin/llama-server" "$HOME/.local/bin/llama-server"
echo "==> Installed llama-server to $HOME/.local/bin/llama-server"
