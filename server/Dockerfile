# build
FROM rust:1-slim-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

# only the binary goes in the final image
FROM debian:trixie-slim
COPY --from=build /app/target/release/server /usr/local/bin/server
ENV BIND_ADDR=0.0.0.0 PORT=8080
EXPOSE 8080
USER nobody
CMD ["server"]
