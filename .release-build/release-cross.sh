#!/bin/sh
# Runs inside the Windows build image (release-cross.sh's partner release-cross.Dockerfile: ubuntu:24.04 with mingw-w64 GCC 13, wine, both Qts,
# the cross qmake and Rust) with its own copy of the exported public tree at /src, and builds ONE Windows archive, named by PACKAGE_TARGET:
# x86_64-pc-windows-gnu (64-bit, with the desktop app and its Qt) or i686-pc-windows-gnu (32-bit, command line only: Qt 6 has no 32-bit
# Windows build). release.py starts one container per target, in parallel, and sets HOST_UID, HOST_GID and PACKAGE_TARGET.
#
# The Qt build of the app (cxx-qt) asks `qmake` where Qt is. For a Windows target that is the image's cross qmake (/opt/cross/qmake-win).
set -e
trap 'find /src \( -path /src/hondascan/target -o -path /src/hondascan-gui/target -o -path /src/hondascan-gui/package/target \) -prune -o -exec chown -h "$HOST_UID:$HOST_GID" {} +' EXIT
rustc --version
x86_64-w64-mingw32-g++ --version | head -1
echo "Qt $QT_VERSION (Windows, MinGW)"; /opt/cross/qmake-win -query QT_INSTALL_LIBS
wine --version
cd /src/hondascan-gui/package
# hondascan-gui/package/src/bin/package.rs, PACKAGE_TARGET: it bundles the Windows Qt beside the .exe and starts the packaged app
# under wine (on xvfb) until it has drawn its window, and runs the packaged CLI's selfcheck under wine
export QMAKE=/opt/cross/qmake-win
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CARGO_TARGET_I686_PC_WINDOWS_GNU_LINKER=i686-w64-mingw32-gcc
cargo run --release --bin package
