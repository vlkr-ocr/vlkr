# vlkr: binario + VLKR Studio + PP-OCRv6 (oar-ocr) + Tesseract (español e inglés) + Poppler. Sin Python.
#
#   docker build -t ghcr.io/vlkr-ocr/vlkr .
#   docker run -p 8015:8015 -e VLKR_API_KEYS=… ghcr.io/vlkr-ocr/vlkr                  # perfil light
#   docker run … -e VLKR_PROFILE=heavy -e VLKR_GPU_MODELS=… ghcr.io/vlkr-ocr/vlkr     # perfil heavy
#
# VLKR_FEATURES elige qué trae el binario: "oar" (por defecto), "" (solo Tesseract, el más
# pequeño) u "oar-cuda" (worker con GPU NVIDIA; necesita una imagen base con CUDA).

# trixie, no bookworm: el ONNX Runtime que descarga `ort` (feature `oar`) está compilado
# contra glibc 2.38+ y GCC 13+; bookworm trae glibc 2.36 y GCC 12 y no enlaza.
FROM rust:1-slim-trixie AS build
ARG VLKR_FEATURES=oar
# g++ trae libstdc++, que pide ONNX Runtime al enlazar.
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev g++ && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY crates ./crates
RUN cargo build --release --locked -p vlkr --features "$VLKR_FEATURES"

FROM node:22-bookworm-slim AS studio
WORKDIR /studio
COPY studio/package.json studio/package-lock.json ./
RUN npm ci --ignore-scripts
COPY studio ./
RUN npm run build

FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-spa tesseract-ocr-eng poppler-utils ca-certificates libssl3t64 libstdc++6 \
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
    VLKR_PROFILE=light \
    OAR_HOME=/data/oar \
    VLKR_LOG_JSON=true
VOLUME /data
EXPOSE 8015
HEALTHCHECK --interval=30s --timeout=5s CMD ["vlkr", "--version"]
ENTRYPOINT ["vlkr"]
CMD ["serve"]
