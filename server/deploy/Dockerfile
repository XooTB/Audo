# Built from the top folder: docker build -f server/deploy/Dockerfile -t audo-server .
# Needs AUDO_DB, the address of a Postgres database. It keeps nothing itself.
FROM rust:1.99-slim-bookworm AS build
WORKDIR /src
COPY . .
# Only the server: the app needs GTK, which isn't here.
RUN cargo build --release --locked -p audo-server

FROM debian:bookworm-slim
COPY --from=build /src/target/release/audo-server /usr/local/bin/
ENV AUDO_LISTEN=0.0.0.0:8080
USER nobody
EXPOSE 8080
CMD ["audo-server"]
