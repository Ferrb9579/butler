# Butler's server, as a container image and as a download. SERVER.md says how to
# use both.
#
#   docker build -t butler-server .
#   docker build --target download --output dist .

# Linked against musl, the program brings all it needs and runs on any Linux.
FROM rust:1.100-slim-trixie AS build
RUN apt-get update && \
    apt-get install -y --no-install-recommends musl-tools && \
    rm -rf /var/lib/apt/lists/* && \
    rustup target add "$(uname -m)-unknown-linux-musl"
WORKDIR /butler
COPY Cargo.toml Cargo.lock ./
COPY crates crates
# The desktop app is part of the workspace, but not of the server.
RUN mkdir src && echo 'fn main() {}' > src/main.rs
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/butler/target \
    cargo build --locked --profile dist -p butler-server \
        --target "$(uname -m)-unknown-linux-musl" && \
    install -D "target/$(uname -m)-unknown-linux-musl/dist/butler-server" /out/butler-server

FROM build AS pack
COPY docs/butler-server.service /out/
RUN mkdir /download && \
    tar -C /out -czf "/download/butler-server-linux-$(uname -m).tar.gz" \
        --owner 0 --group 0 butler-server butler-server.service

FROM scratch AS download
COPY --from=pack /download /

FROM ubuntu:26.04
# Git, gh and ssh are for the projects, curl for installing agents, and tini
# clears away what agents leave running.
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        ca-certificates curl gh git less openssh-client procps ripgrep tini && \
    rm -rf /var/lib/apt/lists/* && \
    userdel --remove ubuntu && \
    useradd --create-home --uid 1000 --shell /bin/bash butler
COPY --from=build /out/butler-server /usr/local/bin/
USER butler
# Everything that has to last is in here: the server's records, the agents, their
# sign-ins, and projects. Keep it on a volume.
WORKDIR /home/butler
ENV PATH=/home/butler/.local/bin:/usr/local/bin:/usr/bin:/bin \
    SHELL=/bin/bash \
    LANG=C.UTF-8
EXPOSE 4100
HEALTHCHECK --interval=30s --start-period=5s --start-interval=1s \
    CMD ["curl", "-fsS", "http://127.0.0.1:4100/health"]
ENTRYPOINT ["tini", "--"]
# Any address inside the container. Who can reach it from outside is decided by
# the address that port 4100 is published on.
CMD ["butler-server", "serve", "--address", "0.0.0.0", "--allow-any-address"]
