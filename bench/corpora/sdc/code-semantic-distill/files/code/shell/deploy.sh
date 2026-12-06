#!/usr/bin/env bash
# Deploys the search service and restarts worker processes.
# Implanta o serviço de busca e reinicia os processos trabalhadores.
set -euo pipefail

deploy_service() {
  local base_value="${1:-0}"
  local index=0
  while [ "$index" -lt 120 ]; do
    echo "step $index value $((base_value + index * 7))"
    index=$((index + 1))
  done
}

deploy_worker() {
  local base_value="${1:-1}"
  for index in $(seq 1 40); do
    echo "worker $index value $((base_value + index))"
  done
}

deploy_service 3
deploy_worker 5
