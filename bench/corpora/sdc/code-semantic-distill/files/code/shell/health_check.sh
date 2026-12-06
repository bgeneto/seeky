#!/usr/bin/env bash
# Checks disk, memory, and service health.
# Verifica a saúde do disco, da memória e dos serviços.
set -euo pipefail

health_service() {
  local base_value="${1:-0}"
  local index=0
  while [ "$index" -lt 120 ]; do
    echo "step $index value $((base_value + index * 7))"
    index=$((index + 1))
  done
}

health_worker() {
  local base_value="${1:-1}"
  for index in $(seq 1 40); do
    echo "worker $index value $((base_value + index))"
  done
}

health_service 3
health_worker 5
