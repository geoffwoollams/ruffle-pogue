# Build environment for ruffle-pogue. Ubuntu 22.04, so the program runs on glibc 2.35 and later (2022 on).
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates cmake curl git ninja-build pkg-config python3 xz-utils \
    libasound2-dev libpulse-dev libpipewire-0.3-dev libudev-dev libdbus-1-dev \
    libdrm-dev libegl1-mesa-dev libgbm-dev libgl1-mesa-dev \
    libwayland-dev wayland-protocols libdecor-0-dev libxkbcommon-dev \
    libx11-dev libxcursor-dev libxext-dev libxfixes-dev libxi-dev libxrandr-dev libxss-dev libxtst-dev \
 && rm -rf /var/lib/apt/lists/*

ARG RUST=1.100.0
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain $RUST && chmod -R a+rX /opt

# The compiler for the ActionScript parts of ruffle/core, under the Apache License 2.0, from the same commit as upstream.txt's
RUN apt-get update && apt-get install -y --no-install-recommends openjdk-17-jre-headless && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL -o /opt/asc.jar https://raw.githubusercontent.com/ruffle-rs/ruffle/a2040c9aea45a91f73cfef708bf5f8a9b74446a4/tools/asc/asc.jar \
 && echo '4dc2aef13198cfa0692b2f2dda3cce10890277066d7c5aa2ac3e9c9f9a2c462e  /opt/asc.jar' | sha256sum -c && chmod a+r /opt/asc.jar
