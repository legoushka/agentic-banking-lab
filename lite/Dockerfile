# The database listens only on this worker's loopback interface.
FROM mongo:8.0@sha256:a41c17abd625b1417858c7c316906cf295f219a8d2fa19340b96be04b3233908 AS mongo
RUN mkdir /mongo-libs && ldd /usr/bin/mongod \
    | awk '$2 == "=>" && $3 ~ /^\// && $1 !~ /^(libc|libm|libresolv|libpthread|libdl|librt)\./ {print $3}' \
    | xargs cp -Lt /mongo-libs

FROM python:3.12-slim@sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016 AS base
WORKDIR /app
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
COPY lite/requirements.txt ./
RUN pip install --no-cache-dir --disable-pip-version-check --only-binary=:all: --require-hashes -r requirements.txt
COPY --from=mongo /usr/bin/mongod /opt/mongo/mongod
COPY --from=mongo /mongo-libs /opt/mongo/lib
RUN LD_LIBRARY_PATH=/opt/mongo/lib /opt/mongo/mongod --version
COPY services/common/ services/common/
COPY services/banking_agent/ services/banking_agent/
COPY services/memory_service/ services/memory_service/
COPY services/lite/ services/lite/
USER 10001:10001
ENTRYPOINT ["python", "-m", "services.lite"]
CMD ["demo"]

FROM base AS openappa
USER root
RUN --mount=type=bind,source=lite/vendor,target=/wheels \
    pip install --no-index --no-cache-dir --no-deps /wheels/appa_agent_python-0.46.1-*.whl \
    && python -c "from appa_agent_python import Session"
ENV TOKIO_WORKER_THREADS=1
USER 10001:10001

FROM base AS default
