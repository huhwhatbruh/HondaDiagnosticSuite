# The Windows archives' build image: ubuntu:24.04, not 22.04: its mingw-w64 is GCC 13, the series Qt 6.8's MinGW build is made with
# (22.04 has GCC 10, older than Qt supports). Holds mingw-w64 (POSIX thread model: Qt needs std::thread and std::mutex), wine (32-bit too,
# so the packaged 32-bit CLI's selfcheck runs) with xvfb, the Linux Qt (its moc, rcc and qmlcachegen run on the host side of the cross
# build) and the Windows Qt, the cross qmake that names the Windows Qt as the target (rcc runs with --no-zstd: the Windows Qt has no
# zstd, so a zstd-compressed resource would not link) and Rust with both Windows targets. Built once by release.py (tag: this file +
# the two versions); release-cross.sh runs the build in it, one container per archive.
FROM ubuntu:24.04
ARG RUST_VERSION
ARG QT_VERSION
ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8
RUN dpkg --add-architecture i386 && apt-get update -qq && apt-get install -y -qq curl ca-certificates build-essential pkg-config zip python3 python3-pip mingw-w64 wine64 wine32:i386 xvfb xauth \
    libgl1-mesa-dev libfontconfig1 libglib2.0-0 libdbus-1-3 libxkbcommon0 && rm -rf /var/lib/apt/lists/*
RUN for t in x86_64 i686; do \
      update-alternatives --set $t-w64-mingw32-gcc /usr/bin/$t-w64-mingw32-gcc-posix; \
      update-alternatives --set $t-w64-mingw32-g++ /usr/bin/$t-w64-mingw32-g++-posix; \
    done
RUN pip3 install -q --break-system-packages aqtinstall \
    && aqt install-qt linux desktop "$QT_VERSION" linux_gcc_64 -O /opt/Qt \
    && aqt install-qt windows desktop "$QT_VERSION" win64_mingw -O /opt/Qt
RUN HOST=/opt/Qt/$QT_VERSION/gcc_64 && mkdir -p /opt/cross/hostlibexec \
    && for tool in moc qmlcachegen qmltyperegistrar qmlimportscanner uic; do ln -sf "$HOST/libexec/$tool" /opt/cross/hostlibexec/$tool; done \
    && printf '#!/bin/sh\nexec %s/libexec/rcc --no-zstd "$@"\n' "$HOST" > /opt/cross/hostlibexec/rcc \
    && printf '[Paths]\nPrefix=/opt/Qt/%s/mingw_64\nHostPrefix=%s\nHostBinaries=bin\nHostLibraryExecutables=/opt/cross/hostlibexec\nHostData=.\nTargetSpec=win32-g++\nHostSpec=linux-g++\n' "$QT_VERSION" "$HOST" > /opt/cross/qt-win.conf \
    && printf '#!/bin/sh\nexec %s/bin/qmake6 -qtconf /opt/cross/qt-win.conf "$@"\n' "$HOST" > /opt/cross/qmake-win \
    && chmod +x /opt/cross/qmake-win /opt/cross/hostlibexec/rcc
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION" -t x86_64-pc-windows-gnu -t i686-pc-windows-gnu
ENV PATH=/root/.cargo/bin:$PATH QT_VERSION=$QT_VERSION LD_LIBRARY_PATH=/opt/Qt/$QT_VERSION/gcc_64/lib
