# vlkr: binario + VLKR Studio + Tesseract (español e inglés) + Poppler. Sin Python.
#
#   docker build -t ghcr.io/vlkr-ocr/vlkr .
#   docker run -p 8015:8015 -e VLKR_API_KEYS=… ghcr.io/vlkr-ocr/vlkr

FROM rust:1-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY crates ./crates
RUN cargo build --release --locked -p vlkr || cargo build --release -p vlkr

FROM node:22-bookworm-slim AS studio
WORKDIR /studio
COPY studio/package.json studio/package-lock.json ./
RUN npm ci --ignore-scripts
COPY studio ./
RUN npm run build

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-spa tesseract-ocr-eng poppler-utils ca-certificates libssl3 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home /data vlkr \
 && mkdir -p /data && chown vlkr /data
COPY --from=build /src/target/release/vlkr /usr/local/bin/vlkr
COPY examples /etc/vlkr/examples
COPY --from=studio /studio/build /usr/share/vlkr/studio
USER vlkr
ENV VLKR_LISTEN=0.0.0.0:8015 \
    VLKR_DATA_DIR=/data \
    VLKR_STUDIO_DIR=/usr/share/vlkr/studio \
    VLKR_LOG_JSON=true
VOLUME /data
EXPOSE 8015
HEALTHCHECK --interval=30s --timeout=5s CMD ["vlkr", "--version"]
ENTRYPOINT ["vlkr"]
CMD ["serve"]
