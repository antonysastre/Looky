#!/bin/sh
set -eu

BASE=https://ffmpeg.martin-riedl.de/download/macos
ARM64_BUILD=arm64/1789931890_9.0.2
AMD64_BUILD=amd64/1789931006_9.0.2

root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/src-tauri/binaries"
target=${1:-${TAURI_ENV_TARGET_TRIPLE:-$(rustc -vV | sed -n 's/^host: //p')}}

checksum() {
  case "$1/$2" in
    arm64/ffmpeg) echo c8ed4c4e6978a03c485edbfe4e0a5dc2380f8a30bba5150531b31b094492d924 ;;
    arm64/ffprobe) echo fcbe839537485eaee7a7a8bc5cbc0f90d53617e80943e8a5b2e31cb851197ea6 ;;
    amd64/ffmpeg) echo 7c6b4125b191cbf773832dc51f424cf2b6bb7da43007d1e066f95909e47cacd4 ;;
    amd64/ffprobe) echo 2322438ed2f6319a691291b247d09c69dcaa3a982460d1f269a7e1af335cfdfd ;;
  esac
}

fetch() {
  arch=$1 tool=$2 dest=$3
  [ -x "$dest" ] && return
  case $arch in
    arm64) build=$ARM64_BUILD ;;
    amd64) build=$AMD64_BUILD ;;
  esac
  work=$(mktemp -d)
  echo "Fetching $tool ($arch)"
  curl -fsSL "$BASE/$build/$tool.zip" -o "$work/$tool.zip"
  echo "$(checksum "$arch" "$tool")  $work/$tool.zip" | shasum -a 256 -c - >/dev/null
  unzip -oq "$work/$tool.zip" "$tool" -d "$work"
  mkdir -p "$(dirname "$dest")"
  mv "$work/$tool" "$dest"
  chmod +x "$dest"
  rm -rf "$work"
}

for tool in ffmpeg ffprobe; do
  case $target in
    aarch64-apple-darwin) fetch arm64 "$tool" "$out/$tool-$target" ;;
    x86_64-apple-darwin) fetch amd64 "$tool" "$out/$tool-$target" ;;
    universal-apple-darwin)
      fetch arm64 "$tool" "$out/$tool-aarch64-apple-darwin"
      fetch amd64 "$tool" "$out/$tool-x86_64-apple-darwin"
      [ -x "$out/$tool-$target" ] || lipo -create -output "$out/$tool-$target" \
        "$out/$tool-aarch64-apple-darwin" "$out/$tool-x86_64-apple-darwin"
      ;;
    *)
      echo "No bundled ffmpeg for $target" >&2
      exit 1
      ;;
  esac
done
