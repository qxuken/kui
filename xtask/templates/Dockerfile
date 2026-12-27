FROM rust:1-bookworm
ARG RUST_VERSION
ARG CARGO_ZIGBUILD_VERSION
ARG ZIGLANG_VERSION
ARG CARGO_XWIN_VERSION
RUN dpkg --add-architecture amd64 && dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends python3-pip pkg-config clang lld llvm \
      libasound2-dev:amd64 libasound2-dev:arm64 libhunspell-dev:amd64 libhunspell-dev:arm64 \
      libfontconfig-dev:amd64 libfontconfig-dev:arm64 libfreetype-dev:amd64 libfreetype-dev:arm64 \
 && rm -rf /var/lib/apt/lists/*
RUN rustup toolchain install ${RUST_VERSION} --profile minimal && rustup default ${RUST_VERSION}
RUN pip3 install --break-system-packages cargo-zigbuild==${CARGO_ZIGBUILD_VERSION} ziglang==${ZIGLANG_VERSION}
RUN rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc
RUN cargo install cargo-xwin --locked --version ${CARGO_XWIN_VERSION}
