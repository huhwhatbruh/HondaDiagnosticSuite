#!/bin/sh
# Runs inside the Linux build image (release-linux.Dockerfile: ubuntu:22.04, glibc 2.35, Qt, Rust) with its own copy of the exported public
# tree at /src, and builds the Linux archive (with its Qt). The Windows archives are release-cross.sh's. Started by public-export/release.py,
# which sets HOST_UID and HOST_GID and mounts the cargo registry and the three `target` folders as cache volumes.
set -e
# the files this writes in /src are root's: hand them back to the caller even when the build fails, or the next run cannot delete them
# (the cache volumes are skipped: they are not the caller's and large)
trap 'find /src \( -path /src/hondascan/target -o -path /src/hondascan-gui/target -o -path /src/hondascan-gui/package/target \) -prune -o -exec chown -h "$HOST_UID:$HOST_GID" {} +' EXIT
rustc --version
ldd --version | head -1
echo "Qt $QT_VERSION"; "$QMAKE" -query QT_VERSION
cd /src/hondascan-gui/package
cargo run --release --bin package
