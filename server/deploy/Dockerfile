# Built from the top folder: docker build -f server/deploy/Dockerfile -t audo-server .
# With LITESTREAM_* and BACKUP_* set (see litestream.yml) it also keeps a running backup.
FROM rust:1.99-slim-bookworm AS build
WORKDIR /src
COPY . .
# Only the server: the app needs GTK, which isn't here.
RUN cargo build --release --locked -p audo-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 audo && install -d -o audo /data
COPY --from=litestream/litestream:0.5 /usr/local/bin/litestream /usr/local/bin/
COPY --from=build /src/target/release/audo-server /usr/local/bin/
COPY server/deploy/litestream.yml /etc/litestream.yml
COPY server/deploy/start.sh /usr/local/bin/start.sh
ENV AUDO_DB=/data/audo.db AUDO_LISTEN=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
CMD ["sh", "/usr/local/bin/start.sh"]
