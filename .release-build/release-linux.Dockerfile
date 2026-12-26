# The Linux archive's build image: ubuntu:22.04 (glibc 2.35, so the archive runs on anything newer) with the packages, the Qt of the
# official installer (Ubuntu 22.04 ships Qt 6.2 and the app needs 6.6+: the curve renderer, 6.7 corner radii) and Rust of
# rust-toolchain.toml, installed once. release.py builds it when its tag (this file + the two versions) is missing and runs
# release-container.sh in it. Nothing from the source tree is in the image.
FROM ubuntu:22.04
ARG RUST_VERSION
ARG QT_VERSION
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -qq && apt-get install -y -qq curl ca-certificates build-essential pkg-config zip python3 python3-pip libgl1-mesa-dev libfontconfig1 libglib2.0-0 libdbus-1-3 \
    libxkbcommon-x11-0 libxcb-cursor0 libxcb-icccm4 libxcb-image0 libxcb-keysyms1 libxcb-randr0 libxcb-render-util0 libxcb-shape0 libxcb-xfixes0 \
    libxcb-xinerama0 libxcb-xkb1 libxcb-glx0 libxcb-sync1 libxcb-util1 libxcb-shm0 libxcb-render0 libwayland-client0 libwayland-cursor0 libwayland-egl1 \
    && rm -rf /var/lib/apt/lists/*
RUN pip3 install -q aqtinstall && aqt install-qt linux desktop "$QT_VERSION" linux_gcc_64 -O /opt/Qt
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION"
ENV PATH=/root/.cargo/bin:$PATH QT_VERSION=$QT_VERSION QMAKE=/opt/Qt/$QT_VERSION/gcc_64/bin/qmake6 LD_LIBRARY_PATH=/opt/Qt/$QT_VERSION/gcc_64/lib
