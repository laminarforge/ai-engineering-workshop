FROM rust:bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY _prompts _prompts
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 poppler-utils tesseract-ocr && rm -rf /var/lib/apt/lists/* && useradd --create-home workshop
COPY --from=build /src/target/release/ai-workshop /usr/local/bin/ai-workshop
USER workshop
WORKDIR /home/workshop
ENV LISTEN=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["ai-workshop"]
CMD ["--help"]
