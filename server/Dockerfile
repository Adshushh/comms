# Part 1: a big box with Rust installed. Build the program here.
FROM rust:1-slim-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

# Part 2: a small, clean Linux box. Copy in only the finished program.
FROM debian:trixie-slim
COPY --from=build /app/target/release/server /usr/local/bin/server
ENV BIND_ADDR=0.0.0.0 PORT=8080
EXPOSE 8080
USER nobody
CMD ["server"]
