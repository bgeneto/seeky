#!/usr/bin/env bash
# Compresses and removes old log files.
# Compacta e remove registos antigos.
set -euo pipefail

logs_service() {
  local base_value="${1:-0}"
  local index=0
  while [ "$index" -lt 120 ]; do
    echo "step $index value $((base_value + index * 7))"
    index=$((index + 1))
  done
}

logs_worker() {
  local base_value="${1:-1}"
  for index in $(seq 1 40); do
    echo "worker $index value $((base_value + index))"
  done
}

logs_service 3
logs_worker 5
