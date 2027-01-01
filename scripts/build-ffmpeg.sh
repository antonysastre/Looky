#!/bin/sh
set -eu

FFMPEG=9.0.2
LIBVPX=1.17.0
OPUS=1.6
DAV1D=1.6.0
MACOS=14.0

root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/src-tauri/binaries"
target=aarch64-apple-darwin

wanted=${1:-${TAURI_ENV_TARGET_TRIPLE:-$(rustc -vV | sed -n 's/^host: //p')}}
if [ "$wanted" != "$target" ]; then
  echo "No bundled ffmpeg for $wanted" >&2
  exit 1
fi

stamp=$(shasum -a 256 "$0" | cut -d ' ' -f 1)
[ "$(cat "$out/.built" 2>/dev/null)" = "$stamp" ] && exit 0

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/source" "$work/licenses"

fetch() {
  name=$1 file=$2 url=$3 sum=$4
  curl -fsSL "$url" -o "$work/source/$file"
  echo "$sum  $work/source/$file" | shasum -a 256 -c - >/dev/null
  mkdir "$work/$name"
  tar -xf "$work/source/$file" -C "$work/$name" --strip-components 1
}

echo "Fetching ffmpeg $FFMPEG"
fetch ffmpeg "ffmpeg-$FFMPEG.tar.xz" \
  "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz" \
  8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e
fetch libvpx "libvpx-$LIBVPX.tar.gz" \
  "https://github.com/webmproject/libvpx/archive/refs/tags/v$LIBVPX.tar.gz" \
  1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a
fetch opus "opus-$OPUS.tar.gz" \
  "https://downloads.xiph.org/releases/opus/opus-$OPUS.tar.gz" \
  b7637334527201fdfd6dd6a02e67aceffb0e5e60155bbd89175647a80301c92c
fetch dav1d "dav1d-$DAV1D.tar.xz" \
  "https://downloads.videolan.org/pub/videolan/dav1d/$DAV1D/dav1d-$DAV1D.tar.xz" \
  bf6e056c1260cd0de03bacc41a49c738809750c7c3544ec2629070dc512562b7

cat > "$work/tools.txt" <<'TOOLS'
meson==1.11.2 --hash=sha256:7e4f6e83fec83e3eaac928e058b073c7557b282c35b6a2024cea143a39926a39
ninja==1.13.2 --hash=sha256:fd82e26c0706ad4ab88e5fdd26f3fab0a987a90f810160f6c322e752c6af298b
pkgconf==2.4.3.post2 --hash=sha256:e9adb489a4a52dad6f6029d5dffd2d4e4262b5b9387ae34869ef5576ce7834e9
importlib_metadata==8.7.1 --hash=sha256:5a1f80bf1daa489495071efbb095d75a634cf28a8bc299581244063b53176151
zipp==3.23.1 --hash=sha256:0b3596c50a5c700c9cb40ba8d86d9f2cc4807e9bedb06bcdf7fac85633e444dc
TOOLS
/usr/bin/python3 -m venv "$work/tools"
"$work/tools/bin/pip" -q --disable-pip-version-check install --only-binary :all: --require-hashes -r "$work/tools.txt"

prefix="$work/prefix"
export PATH="$work/tools/bin:/usr/bin:/bin:/usr/sbin:/sbin"
export MACOSX_DEPLOYMENT_TARGET=$MACOS
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
jobs=$(sysctl -n hw.ncpu)

build_libvpx() {
  mkdir "$work/libvpx-build"
  cd "$work/libvpx-build"
  "$work/libvpx/configure" --target=arm64-darwin25-gcc --prefix="$prefix" \
    --enable-static --disable-shared --enable-pic \
    --disable-examples --disable-tools --disable-docs --disable-unit-tests
  make -j"$jobs" install
}

build_opus() {
  cd "$work/opus"
  ./configure --prefix="$prefix" --enable-static --disable-shared \
    --disable-doc --disable-extra-programs
  make -j"$jobs" install
}

build_dav1d() {
  cd "$work/dav1d"
  meson setup build --prefix="$prefix" --libdir=lib --default-library=static \
    --buildtype=release -Denable_tools=false -Denable_tests=false
  ninja -C build install
}

build_ffmpeg() {
  mkdir "$work/ffmpeg-build"
  cd "$work/ffmpeg-build"
  "$work/ffmpeg/configure" --prefix="$prefix" --cc=clang --arch=arm64 \
    --pkg-config-flags=--static \
    --extra-cflags="-I$prefix/include" --extra-ldflags="-L$prefix/lib" \
    --disable-autodetect --disable-doc --disable-ffplay --disable-debug \
    --enable-videotoolbox --enable-zlib \
    --enable-libvpx --enable-libopus --enable-libdav1d
  make -j"$jobs" ffmpeg ffprobe
}

for name in libvpx opus dav1d ffmpeg; do
  echo "Building $name"
  (set -e; "build_$name") >"$work/$name.log" 2>&1 || {
    tail -n 30 "$work/$name.log" >&2
    exit 1
  }
done

"$work/ffmpeg-build/ffmpeg" -hide_banner -L | grep -q "Lesser General Public" || {
  echo "ffmpeg is not an LGPL build" >&2
  exit 1
}

cp "$work/ffmpeg/COPYING.LGPLv2.1" "$work/licenses/ffmpeg.txt"
cat "$work/libvpx/LICENSE" "$work/libvpx/PATENTS" > "$work/licenses/libvpx.txt"
cp "$work/opus/COPYING" "$work/licenses/opus.txt"
cp "$work/dav1d/COPYING" "$work/licenses/dav1d.txt"
cp "$0" "$work/source/build-ffmpeg.sh"

rm -rf "$out"
mkdir -p "$out"
mv "$work/ffmpeg-build/ffmpeg" "$out/ffmpeg-$target"
mv "$work/ffmpeg-build/ffprobe" "$out/ffprobe-$target"
mv "$work/licenses" "$out/licenses"
tar -cf "$out/ffmpeg-$FFMPEG-source.tar" --uid 0 --gid 0 --numeric-owner -C "$work/source" .
echo "$stamp" > "$out/.built"
