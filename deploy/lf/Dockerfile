# The Rust listen-fire as one container image: `listen-fire serve` (the webhook and callback
# doors) and `listen-fire drain` (workers) are the same image with a different command.
#
# Build context is the repository root:
#   docker build -f deploy/lf/Dockerfile -t lf .

FROM rust:1.99-slim-bookworm AS lf-build
# The pinned toolchain file also asks for the wasm target, which this binary
# does not need; naming the toolchain here skips that download.
ENV RUSTUP_TOOLCHAIN=1.99.0
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
COPY examples/rust-embed examples/rust-embed
COPY examples/rust-module examples/rust-module
# The binary embeds the model price list at compile time, from @lf/anthropic.
COPY modules/anthropic/prices.json modules/anthropic/prices.json
RUN cargo build --release --locked -p listen-fire \
  && cp target/release/listen-fire /listen-fire

# The built-in modules run under node (serve-module): install only the module
# kit's, dealroom's, web's, pdf's, s3-files's, models's, document-ai's and
# wake-cloud-tasks's closure of the workspace (web brings file-text; document-ai the platform's
# Document AI reader).
FROM node:24.23.0-slim AS modules-build
ENV PNPM_HOME=/pnpm PATH=/pnpm:$PATH
RUN corepack enable && corepack prepare pnpm@9.5.0 --activate
WORKDIR /srv/lf
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY packages packages
COPY modules modules
RUN pnpm install --frozen-lockfile --filter "@listen-fire/dealroom..." --filter "@listen-fire/web..." --filter "@listen-fire/pdf..." --filter "@listen-fire/module-kit..." --filter "@listen-fire/s3-files..." --filter "@listen-fire/models..." --filter "@listen-fire/document-ai..." --filter "@listen-fire/wake-cloud-tasks..."

FROM node:24.23.0-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
  && rm -rf /var/lib/apt/lists/*
WORKDIR /srv/lf
COPY --from=modules-build /srv/lf /srv/lf
COPY --from=lf-build /listen-fire /usr/local/bin/listen-fire
COPY deploy/lf/project /srv/lf/project

ENV LF_BIND=0.0.0.0 PORT=8080
EXPOSE 8080
WORKDIR /srv/lf/project
# The Postgres limiter module is fetched into the project at build time: the container keeps nothing, so
# an add at run time would be lost. It is used only when lf.yaml names it under core:.
RUN listen-fire add limiter=@lf/postgres --yes
# Run state is in Postgres (the store=@builtin/postgres module), so the container keeps nothing: it
# can be stopped and replaced at any time.
CMD ["sh", "-c", "exec listen-fire serve --port ${PORT}"]
