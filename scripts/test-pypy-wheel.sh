#!/usr/bin/env bash
# Run the built wheel on the matching distro interpreter.
set -euo pipefail

case "$WHEEL_ABI" in
  pypy311-pp80) python=3.11; release=8.0.1 ;;
  pypy312-pp81) python=3.12; release=8.1.1 ;;
  *) echo "Unexpected PyPy wheel ABI: $WHEEL_ABI" >&2; exit 1 ;;
esac
export PYPY_SUFFIX=".$WHEEL_ABI-$EXTENSION_PLATFORM.so"
export WHEEL="/wheel/${WHEEL##*/}"

if [[ -n "$GENTOO_ARCH" ]]; then
  runtime=$(mktemp -d)
  trap 'rm -rf "$runtime"' EXIT
  package="pypy3-exe-$python.$release-1"
  gpkg="$package.$GENTOO_ARCH-musl.gpkg.tar"
  source="pypy$python-v$release-src.tar.gz"
  curl -fsSL --retry 3 "https://distfiles-cdn.gentoo.org/pub/proj/python/binpkg/$GENTOO_ARCH-musl/pypy3-exe/$gpkg" -o "$runtime/$gpkg"
  curl -fsSL --retry 3 "https://downloads.python.org/pypy/$source" -o "$runtime/$source"
  (
    cd "$runtime"
    awk -v package="$gpkg" -v source="$source" '
      $2 == package || $2 == source { print $7, $2; matches++ }
      END { if (matches != 2) exit 1 }
    ' "$GITHUB_WORKSPACE/scripts/pypy-runtime-checksums" > SHA512SUMS
    sha512sum -c SHA512SUMS
    tar -xf "$source" --strip-components=1
    tar -xOf "$gpkg" "$package/image.tar.xz" |
      tar -xJO "image/usr/bin/pypy$python-c-$release" > pypy-target
    chmod +x pypy-target
  )
  python -m pip download --only-binary=:all: --no-deps pip==25.3 -d "$runtime"
  image=alpine:3.23
  mounts=(-v "$runtime:/runtime:ro")
else
  image=debian:trixie-slim
  mounts=()
fi

docker run --rm -i --platform "$PLATFORM" "${mounts[@]}" \
  -v "$PWD/dist:/wheel:ro" -e WHEEL -e PYPY_SUFFIX -e DEBIAN_SNAPSHOT \
  "$image" sh -eu <<'TARGET'
if [ -n "$DEBIAN_SNAPSHOT" ]; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get -o Acquire::Retries=3 update -qq
  apt-get install -y --no-install-recommends ca-certificates
  rm /etc/apt/sources.list.d/debian.sources
  echo "deb [check-valid-until=no] https://snapshot.debian.org/archive/debian/$DEBIAN_SNAPSHOT/ sid main" > /etc/apt/sources.list
  apt-get -o Acquire::Retries=3 update -qq
  apt-get install -y --no-install-recommends pypy3 pypy3-venv
  pypy3 -m venv /tmp/pypy
  interpreter=/tmp/pypy/bin/python
else
  apk add --no-cache libbz2 libffi libgcc ncurses-libs libintl libexpat zlib unzip
  if [ ! -e /usr/lib/libtinfow.so.6 ]; then
    ln -s libncursesw.so.6 /usr/lib/libtinfow.so.6
  fi
  cp -R /runtime /tmp/pypy-runtime
  cd /tmp/pypy-runtime
  interpreter=/tmp/pypy-runtime/pypy-target
  "$interpreter" -m sysconfig --generate-posix-vars
  cp "$(cat pybuilddir.txt)"/_sysconfigdata_*.py lib-python/3/
  set -- /runtime/pip-*.whl
  export PYTHONPATH="$1"
fi

"$interpreter" -c 'import _imp, os; suffixes = _imp.extension_suffixes(); assert os.environ["PYPY_SUFFIX"] in suffixes, suffixes'
"$interpreter" -m pip --isolated install --disable-pip-version-check --no-index --no-deps --target /tmp/wheel-install "$WHEEL"
cd /tmp
PYTHONPATH=/tmp/wheel-install "$interpreter" - <<'PYTHON'
import resvg_py

svg = '<svg xmlns="http://www.w3.org/2000/svg" width="2" height="3"><rect width="2" height="3" fill="red"/></svg>'
png = bytes(resvg_py.svg_to_bytes(svg_string=svg))
assert png.startswith(b"\x89PNG\r\n\x1a\n")
assert png[16:24] == bytes.fromhex("0000000200000003")
print("Installed and rendered with", resvg_py.__file__)
PYTHON
TARGET
