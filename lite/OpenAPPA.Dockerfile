# Build once. This stage never runs in the banking container.
FROM rust:1.96.0-bookworm AS build
RUN apt-get update -qq && apt-get install -y --no-install-recommends python3-venv \
    && python3 -m venv /opt/build && /opt/build/bin/pip install --no-cache-dir maturin==1.16.0
WORKDIR /src
RUN git init -q && git fetch -q --depth=1 https://github.com/archestra-ai/OpenAPPA.git \
    ada9b33e227537c092f973c89ab42151a3d9f2c3 && git checkout --detach -q FETCH_HEAD \
    && test "$(git rev-parse HEAD^{tree})" = ac0bdf6bbdfdb900fddc34e659c22ea23eff7851
ENV CARGO_BUILD_JOBS=2 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
WORKDIR /src/appa-agent-python
RUN /opt/build/bin/maturin build --locked --interpreter /opt/build/bin/python --out /wheels
FROM scratch
COPY --from=build /wheels/ /
