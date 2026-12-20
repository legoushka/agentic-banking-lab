#!/usr/bin/env bash
# Build the isolated streaming profile once, leaving existing CLI images intact.
set -euo pipefail
cd "$(dirname "$0")/../.."
docker build -f lite/Dockerfile --target base -t local/banking-studio:base .
if [[ "${1:-}" == "--openappa" ]]; then
    if ! compgen -G 'lite/vendor/appa_agent_python-0.46.1-*.whl' >/dev/null; then
        docker build --output type=local,dest=lite/vendor - < lite/OpenAPPA.Dockerfile
    fi
    docker build -f lite/Dockerfile --target openappa -t local/banking-studio:openappa .
fi
